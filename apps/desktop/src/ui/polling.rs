//! What arrives from outside the window, read once a frame: the backends, shortcuts and timers.

use std::time::{Duration, Instant};

use rune::{Drag, Phase, Tx, Waker};
use tokio::sync::mpsc;

use super::dispatch::{dispatch, sync_fullscreen};
use super::launch::{headless, snapping};
use super::state::MIC_NOTICE;
use super::streams::{self};
use super::style::style;
use super::tasks::execute;
use super::{connection, home, settings};
use crate::streaming::draw::Next;
use crate::{App, Message, Tab, shortcuts, usage};

/// What an update asks the window or a worker thread to do after it returns.
/// How often the one-click share suggestions look for a game again.
const QUICK_SOURCE_REFRESH: Duration = Duration::from_secs(15);

/// How often the devices are read while a page lists them.
pub const DEVICE_REFRESH: Duration = Duration::from_secs(2);

/// How often your voice moves in the voice threshold's slider, as often as the meters do.
const VOICE_REFRESH: Duration = Duration::from_millis(100);

/// Where the pointer is during a drag, in window points. Measured from the press, because the
/// row under it can change or move, and moving over another row updates `row_origin`.
pub(crate) fn drag_point(s: &mut App, d: &Drag) -> (f32, f32) {
    if d.phase == Phase::Down {
        s.ui.press_point = (s.ui.row_origin.0 + d.x, s.ui.row_origin.1 + d.y);
    }
    (s.ui.press_point.0 + d.dx, s.ui.press_point.1 + d.dy)
}

/// Delivers global shortcut presses to the UI thread.
pub fn forward_shortcuts(
    handle: Option<rune::AppHandle<App>>,
    mut events: mpsc::UnboundedReceiver<shortcuts::Action>,
) {
    let Some(handle) = handle else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("flexspeak-shortcuts".into())
        .spawn(move || {
            while let Some(action) = events.blocking_recv() {
                handle.update(move |s, tx| dispatch(s, tx, Message::Shortcut(action)));
            }
        });
}

/// Delivers what the settings writer has to say to the UI thread.
pub fn forward_settings_reports(
    handle: Option<rune::AppHandle<App>>,
    mut reports: mpsc::UnboundedReceiver<crate::settings_writer::Report>,
) {
    let Some(handle) = handle else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("flexspeak-settings".into())
        .spawn(move || {
            while let Some(report) = reports.blocking_recv() {
                handle.update(move |s, tx| dispatch(s, tx, Message::SettingsWritten(report)));
            }
        });
}

pub(super) fn setup(s: &mut App, waker: Waker) {
    s.server().streaming.surfaces.set_waker(waker);
}

/// Sampling timers and video frame bookkeeping. True only when something visible changed.
pub(super) fn poll(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    crate::window_icon::apply();
    crate::window_place::apply();
    let mut changed = false;
    let now = Instant::now();
    // In the tray or minimized, nothing below can show: timers still run, so histories have no
    // gaps, but they redraw nothing. Asked of the window once a tick, and every frame while it
    // is away, so its return shows at once.
    let unseen = (s.ui.unseen || now >= s.next_usage_tick) && crate::window_place::unseen();
    let appeared = std::mem::replace(&mut s.ui.unseen, unseen) && !unseen;
    if appeared {
        // The quick-share buttons are checked again at once; they weren't while it was away.
        s.ui.next_quick_check = now;
        // What you were looking at is where you left it, whoever came and went meanwhile.
        if let Some(watched) = home::Watched::now(s, tx) {
            watched.hold(s, tx);
        }
        home::Sight::closes_up(tx);
        // These say so for as long as if you had been there.
        if let Some(open) = &mut s.ui.mic_open {
            open.until = now + MIC_NOTICE;
        }
        s.alerts.seen_again(now);
        // Minimized with nothing to take over, it kept the focus, so none comes back with it.
        if s.window_focused {
            dispatch(s, tx, Message::WindowFocus(true));
        }
    }
    if unseen {
        s.server().streaming.surfaces.set_unseen();
        s.end_recording();
    }
    if now >= s.next_usage_tick {
        let connection = s.connection_status();
        let old_style = style(s);
        // Histories and time-dependent member health remain visible on these pages, and so does
        // the countdown to a server's next try, on whichever of them it is.
        let waits = |session: &crate::ServerSession| session.outage.is_some() && !session.connected;
        let ticking_view = s.tab == Tab::Statistics
            || s.server().connected
            || connection::open(s)
            || (matches!(s.tab, Tab::Home | Tab::Monster) && s.sessions.iter().any(waits))
            || s.onboarding.is_some()
            || s.settings_page.is_some()
            || s.recording.is_some();
        dispatch(s, tx, Message::UsageTick);
        // Following the system's appearance costs one cheap query per tick.
        if s.appearance.scheme == crate::settings::ColorScheme::System
            && let Some(dark) = crate::system_appearance::is_dark()
        {
            s.system_dark = dark;
        }
        // Kept through the moment a theme switch has the folder swapped out.
        if let Some(current) = crate::omarchy::poll(&s.theme_library)
            && s.omarchy.as_ref() != Some(&current)
        {
            s.omarchy = Some(current);
        }
        s.next_usage_tick = now + usage::REFRESH_INTERVAL;
        // The caffeine chart moves on a minute at a time, and only while its page shows; so
        // do the levels beside names, while a server's tree is there to show them.
        let minute = crate::clock::timestamp() / 60;
        let caffeine_shows = s.monster_on()
            && (s.tab == Tab::Monster || (s.caffeine.beside_names && s.server().connected));
        changed |= std::mem::replace(&mut s.ui.monster_minute, minute) != minute && caffeine_shows;
        for message in s.caffeine_tick(now) {
            dispatch(s, tx, message);
            changed = true;
        }
        changed |= s.watch_muted_talk(now, crate::window_place::behind_full_screen());
        changed |= ticking_view
            || connection != s.connection_status()
            || !std::rc::Rc::ptr_eq(&old_style, &style(s));
    }
    if s.resume.is_some() && !s.resume_started {
        s.resume_started = true;
        dispatch(s, tx, Message::Resume);
        changed = true;
    }
    home::Sight::poll(s, clock, tx);
    // The next beat of a can being opened. Nobody pressed anything for it, so its motion has to
    // be asked for: without that Rune would put every change in place at once.
    if s.monster.reveal_due(clock).is_some_and(|due| clock >= due) {
        dispatch(s, tx, Message::MonsterRevealTick);
        // Until its card shows the page stays as it is, and only `opening` draws something new:
        // building the page again would cost a frame in the middle of it.
        let hidden = |reveal: &crate::monster::Reveal| !reveal.beat.face_up();
        if !s.monster.reveal.as_ref().is_some_and(hidden) {
            tx.animated();
            changed = true;
        }
    }
    // A preview keeps the cans its scene gave it.
    if !std::mem::replace(&mut s.monster_warmed, true) && !snapping() {
        dispatch(s, tx, Message::MonsterWarm);
    }
    // Once, at launch. A restart for an update already returns to where you were, and a run that
    // only draws into files has no business on a server.
    if !std::mem::replace(&mut s.auto_connect_checked, true)
        && !headless()
        && !s.resume_started
        && s.onboarding.is_none()
    {
        dispatch(s, tx, Message::AutoConnect);
        changed = true;
    }
    if s.updater.next_check.is_some_and(|at| now >= at) {
        dispatch(s, tx, Message::Updater(crate::updater::Event::Check));
        changed = true;
    }
    if s.updater.next_listen.is_some_and(|at| now >= at) {
        dispatch(s, tx, Message::Updater(crate::updater::Event::Listen));
    }
    if now >= s.ui.next_quick_check && s.live() && !unseen {
        s.ui.next_quick_check = now + QUICK_SOURCE_REFRESH;
        dispatch(s, tx, Message::RefreshQuickSources);
    }
    // A run that only draws shows the devices its scene gave it.
    if now >= s.ui.next_device_read && s.devices_listed() && !unseen && !headless() {
        s.ui.next_device_read = now + DEVICE_REFRESH;
        dispatch(s, tx, Message::ReadDevices);
    }
    // TeamSpeak's sound packs are looked for at launch, and again as the page opens that lists
    // them, by when there may be another.
    let listed = s.settings_page == Some(crate::SettingsPage::Notifications);
    let before = s.ui.sounds_listed.replace(listed);
    if before.is_none_or(|before| listed && !before) && !headless() && !cfg!(test) {
        dispatch(s, tx, Message::FindSounds);
    }
    // One-off failures fade on their own, once somebody could have read them.
    if !unseen {
        changed |= s.alerts.expire(now);
    }
    // Previews of files sent in chat wait while Files is busy, or its claims are spent.
    let jobs = s.previews.due(now);
    if !jobs.is_empty() {
        let task = s.chat_preview_jobs(jobs);
        execute(s, tx, task);
    }
    // The full-size picture's zoom glides between steps.
    if s.previews.viewer.is_some() && s.previews.zoom.gliding() {
        changed |= s.previews.zoom.poll(clock, tx);
    }
    // So does a chat pop-up, unless the pointer is holding it.
    if !s.ui.chat_toast_hover
        && s.ui
            .chat_toast
            .as_ref()
            .is_some_and(|toast| now >= toast.until)
    {
        s.ui.chat_toast = None;
        changed = true;
    }
    if !unseen {
        if s.ui.mic_open.take_if(|open| now >= open.until).is_some() {
            s.settle_notices();
            changed = true;
        }
        changed |= s.ui.muted_talk.take_if(|until| now >= *until).is_some();
    }
    for list in &mut s.ui.chat_lists {
        changed |= list.expired(now);
    }
    changed |= s.ui.connection_card.expired(now);
    // Your voice moves in the threshold's slider while you are muted as well, when no server has
    // anything to say of it.
    let voice = settings::follow_voice(s).then(|| now + VOICE_REFRESH);
    let (stepped_aside, overlays_until) = streams::tick(s, now);
    changed |= stepped_aside;
    sync_fullscreen(s, tx);
    let taskbar_look = crate::window_place::keep_taskbar_away(s.ui.window_fullscreen);
    let toast_expiry =
        s.ui.chat_toast
            .as_ref()
            .filter(|_| !s.ui.chat_toast_hover)
            .map(|toast| toast.until);
    let wake = [
        s.updater.next_check,
        s.updater.next_listen,
        s.alerts.next_expiry().filter(|_| !unseen),
        toast_expiry,
        overlays_until,
        taskbar_look,
        voice,
    ]
    .into_iter()
    .flatten()
    .fold(s.next_usage_tick, Instant::min);
    tx.wake_after(wake.saturating_duration_since(now));
    if let Some(due) = s.monster.reveal_due(clock) {
        tx.wake_at(due);
    }
    let synced = s.server_mut().streaming.sync_frame();
    // Under Statistics streams keep running unseen; their frames don't redraw the window.
    if synced.reshaped && s.tab == Tab::Home {
        changed = true;
    }
    // A new picture of the same shape changes no view. Rune skips painting a wake whose poll
    // asks for nothing, so ask for the next frame: it uploads the picture without a rebuild.
    if synced.fresh && !unseen {
        tx.wake_after(Duration::ZERO);
    }
    // And for what is drawn on it, which the same painter puts there.
    if !unseen {
        match s.server_mut().streaming.sync_marks(now) {
            Next::Now => {
                for (slot, surface) in s.server().streaming.surfaces.all().iter().enumerate() {
                    s.ui.tags.follow(slot, surface.sheet(), now);
                }
                tx.wake_after(Duration::ZERO);
            }
            Next::At(at) => tx.wake_after(at.saturating_duration_since(now)),
            Next::Never => {}
        }
    }
    // Back on screen, one frame shows everything that changed meanwhile.
    (changed && !unseen) || appeared
}

/// Alt+F4 and the taskbar's Close do what the title bar's X does. Rune is told to leave the
/// window alone: it would take it off the screen first, with the question it may have.
pub(super) fn on_close_request(s: &mut App, tx: &mut Tx) -> rune::CloseResponse {
    dispatch(s, tx, Message::Close);
    rune::CloseResponse::Defer
}

/// The app is about to end. Quitting has saved everything by now; Windows signing out or shutting
/// down hasn't asked before.
pub(super) fn on_quit(s: &mut App, _: &mut Tx) {
    s.save_rest();
    s.previews.give_up();
}
