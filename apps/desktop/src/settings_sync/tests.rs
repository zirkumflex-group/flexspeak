use super::*;
use crate::settings::Settings;

fn problem(error: &str) -> Problem {
    Problem {
        error: error.into(),
        message: format!("{error} happened"),
        tries_left: None,
    }
}

fn ctx(local: &Settings) -> Context<'_> {
    Context {
        signed_in: true,
        onboarding: false,
        local: Some(local),
    }
}

fn copy(version: i64, settings: &Settings) -> SyncedSettings {
    SyncedSettings {
        version,
        updated_at: 1_700_000_000,
        data: serde_json::to_value(Synced::from_settings(settings)).unwrap(),
    }
}

fn renamed(nickname: &str) -> Settings {
    Settings {
        nickname: nickname.into(),
        ..Settings::default()
    }
}

/// Signed in, and the first check sent.
fn started(seen: i64, now: Instant, local: &Settings) -> SettingsSync {
    let mut sync = SettingsSync::new(seen);
    assert_eq!(sync.signed_in(now, ctx(local)), [Effect::Fetch]);
    sync
}

fn fetched(
    sync: &mut SettingsSync,
    now: Instant,
    copy: Option<SyncedSettings>,
    local: &Settings,
) -> Vec<Effect> {
    let generation = sync.generation();
    sync.answer(now, Answer::Fetched(generation, Ok(copy)), ctx(local))
}

fn saved(sync: &mut SettingsSync, now: Instant, version: i64, local: &Settings) -> Vec<Effect> {
    let generation = sync.generation();
    let answer = Answer::Saved(
        generation,
        Ok(SettingsSaved {
            version,
            updated_at: 1_700_000_000,
        }),
    );
    sync.answer(now, answer, ctx(local))
}

fn save_base(effects: &[Effect]) -> Option<i64> {
    match effects {
        [Effect::Save { base, .. }] => Some(*base),
        _ => None,
    }
}

/// Up to date at version 3, as after a first fetch.
fn in_step(now: Instant, local: &Settings) -> SettingsSync {
    let mut sync = started(3, now, local);
    assert!(fetched(&mut sync, now, Some(copy(3, local)), local).is_empty());
    assert_eq!(sync.status(true), Status::UpToDate(Some(now)));
    sync
}

#[test]
fn first_contact_with_no_copy_uploads_this_computers() {
    let now = Instant::now();
    let local = renamed("Sam");
    let mut sync = started(0, now, &local);
    let effects = fetched(&mut sync, now, None, &local);
    let [Effect::Save { base: 0, data }] = &effects[..] else {
        panic!("{effects:?}")
    };
    assert_eq!(Synced::read(data), Synced::from_settings(&local));
    assert_eq!(sync.status(true), Status::Syncing);
    assert_eq!(saved(&mut sync, now, 1, &local), [Effect::Remember(1)]);
    assert_eq!(sync.seen, 1);
    assert_eq!(sync.status(true), Status::UpToDate(Some(now)));
}

#[test]
fn first_contact_with_the_same_copy_just_remembers_its_version() {
    let now = Instant::now();
    let local = renamed("Sam");
    let mut sync = started(0, now, &local);
    assert_eq!(
        fetched(&mut sync, now, Some(copy(4, &local)), &local),
        [Effect::Remember(4)]
    );
    assert_eq!(sync.seen, 4);
    assert_eq!(sync.choice, None);
}

/// Builds that asked before closing saved that to the account for everyone.
#[test]
fn the_old_default_for_closing_is_no_difference_to_ask_about() {
    let now = Instant::now();
    let local = renamed("Mara");
    let mut old = copy(4, &local);
    let data = old.data.as_object_mut().unwrap();
    data.insert("close_button".into(), "ask".into());
    data.remove("close_button_chosen");
    // Neither at the first sign-in here, nor after an update.
    for seen in [0, 4] {
        let mut sync = started(seen, now, &local);
        let effects = fetched(&mut sync, now, Some(old.clone()), &local);
        assert!(sync.choice.is_none());
        assert!(!effects.iter().any(|e| matches!(e, Effect::Save { .. })));
    }
}

/// Another computer of the account may still have a build that asks unless told otherwise. It
/// puts what it has over the account's copy, and leaves what it doesn't know as it is.
#[test]
fn a_choice_about_closing_survives_a_computer_with_an_older_build() {
    use crate::settings::CloseButton::{Ask, HideToTray, Quit};
    let now = Instant::now();
    for (here, there) in [
        (Ask, "ask"),
        (Quit, "ask"),
        (Ask, "quit"),
        (HideToTray, "quit"),
    ] {
        let mut local = renamed("Sam");
        local.close_button = here;
        let mut sync = in_step(now, &local);
        let mut theirs = copy(4, &local);
        theirs.data["nickname"] = "Robin".into();
        theirs.data["close_button"] = there.into();
        let effects = fetched(&mut sync, now, Some(theirs), &local);
        let [Effect::Apply(synced), Effect::Remember(4)] = &effects[..] else {
            panic!("{effects:?}")
        };
        synced.as_ref().clone().apply(&mut local);
        assert_eq!(local.nickname, "Robin");
        let wanted = if there == "ask" { Ask } else { Quit };
        assert_eq!(local.close_button, wanted, "{here:?} here, {there} there");
    }
}

#[test]
fn first_contact_with_a_differing_copy_waits_and_uses_the_accounts_when_chosen() {
    let now = Instant::now();
    let local = renamed("Sam");
    let theirs = renamed("Robin");
    let mut sync = started(0, now, &local);
    assert!(fetched(&mut sync, now, Some(copy(6, &theirs)), &local).is_empty());
    assert_eq!(sync.status(true), Status::Choose);
    // Nothing changes in either place until the choice, whatever happens meanwhile.
    let later = now + FETCH_EVERY / 2;
    let changed = renamed("Sam B");
    assert!(sync.tick(later, ctx(&changed)).is_empty());
    assert!(sync.tick(later + SAVE_DELAY, ctx(&changed)).is_empty());
    assert_eq!(sync.seen, 0);

    let effects = sync.choose(Choice::Account, later, ctx(&changed));
    let [Effect::Apply(synced), Effect::Remember(6)] = &effects[..] else {
        panic!("{effects:?}")
    };
    assert_eq!(synced.nickname.as_deref(), Some("Robin"));
    assert_eq!(sync.seen, 6);
    assert_eq!(sync.status(true), Status::UpToDate(Some(later)));
}

#[test]
fn keeping_this_computers_replaces_the_accounts_copy() {
    let now = Instant::now();
    let local = renamed("Sam");
    let mut sync = started(0, now, &local);
    fetched(&mut sync, now, Some(copy(6, &renamed("Robin"))), &local);
    let effects = sync.choose(Choice::ThisComputer, now, ctx(&local));
    let [Effect::Save { base: 6, data }] = &effects[..] else {
        panic!("{effects:?}")
    };
    assert_eq!(Synced::read(data).nickname.as_deref(), Some("Sam"));
    assert_eq!(saved(&mut sync, now, 7, &local), [Effect::Remember(7)]);
    assert_eq!(sync.choice, None);
}

#[test]
fn a_newer_version_is_applied_and_applying_it_sends_nothing_back() {
    let now = Instant::now();
    let local = renamed("Sam");
    let mut sync = in_step(now, &local);
    let later = now + FETCH_EVERY;
    assert_eq!(sync.tick(later, ctx(&local)), [Effect::Fetch]);
    let effects = fetched(&mut sync, later, Some(copy(5, &renamed("Robin"))), &local);
    let [Effect::Apply(synced), Effect::Remember(5)] = &effects[..] else {
        panic!("{effects:?}")
    };
    // `app` takes it, which changes what travels here.
    let mut taken = local.clone();
    synced.as_ref().clone().apply(&mut taken);
    assert_eq!(taken.nickname, "Robin");
    for second in 1..10 {
        let at = later + Duration::from_secs(second);
        assert!(sync.tick(at, ctx(&taken)).is_empty(), "no save back");
    }
    assert_eq!(sync.seen, 5);
}

#[test]
fn a_change_is_saved_after_the_delay_and_a_burst_goes_as_one() {
    let now = Instant::now();
    let local = renamed("Sam");
    let mut sync = in_step(now, &local);
    let one = renamed("Sa");
    let two = renamed("Sam B");
    let second = Duration::from_secs(1);
    assert!(sync.tick(now + second, ctx(&one)).is_empty());
    assert!(sync.tick(now + 2 * second, ctx(&two)).is_empty());
    assert!(
        sync.tick(now + 3 * second, ctx(&two)).is_empty(),
        "too soon"
    );
    let effects = sync.tick(now + 4 * second, ctx(&two));
    let [Effect::Save { base: 3, data }] = &effects[..] else {
        panic!("{effects:?}")
    };
    assert_eq!(Synced::read(data).nickname.as_deref(), Some("Sam B"));
    assert!(
        sync.tick(now + 5 * second, ctx(&two)).is_empty(),
        "one at a time"
    );
    assert_eq!(
        saved(&mut sync, now + 5 * second, 4, &two),
        [Effect::Remember(4)]
    );
    assert!(sync.tick(now + 9 * second, ctx(&two)).is_empty());
}

#[test]
fn a_local_only_change_is_not_sent() {
    let now = Instant::now();
    let local = renamed("Sam");
    let mut sync = in_step(now, &local);
    let moved = Settings {
        playback_volume_percent: 40,
        input_device_id: Some("input-id".into()),
        sidebar_width: Some(300),
        ..local.clone()
    };
    for second in 1..10 {
        let at = now + Duration::from_secs(second);
        assert!(sync.tick(at, ctx(&moved)).is_empty());
    }
}

#[test]
fn a_save_another_computer_beat_takes_its_copy() {
    let now = Instant::now();
    let local = renamed("Sam");
    let mut sync = in_step(now, &local);
    let mine = renamed("Sam B");
    sync.tick(now, ctx(&mine));
    assert_eq!(save_base(&sync.tick(now + SAVE_DELAY, ctx(&mine))), Some(3));
    let generation = sync.generation();
    assert_eq!(
        sync.answer(
            now,
            Answer::Saved(generation, Err(problem(problem::CONFLICT))),
            ctx(&mine)
        ),
        [Effect::Fetch]
    );
    let effects = fetched(&mut sync, now, Some(copy(4, &renamed("Robin"))), &mine);
    assert!(matches!(
        &effects[..],
        [Effect::Apply(synced), Effect::Remember(4)] if synced.nickname.as_deref() == Some("Robin")
    ));
}

/// What `app` has after running these, and what it was asked to send.
fn done(effects: &[Effect], local: &Settings) -> (Settings, Option<(i64, Synced)>) {
    let mut next = local.clone();
    let mut sent = None;
    for effect in effects {
        match effect {
            Effect::Apply(synced) => synced.as_ref().clone().apply(&mut next),
            Effect::Save { base, data } => sent = Some((*base, Synced::read(data))),
            _ => {}
        }
    }
    (next, sent)
}

/// In step at version 3 with `was`, then this computer has `here` when another one's
/// `there` comes as version 4. What both make of it is here, and is sent if it is news to
/// the account.
fn joined(was: &Settings, here: &Settings, there: &Settings) -> Settings {
    let now = Instant::now();
    let mut sync = in_step(now, was);
    sync.tick(now, ctx(here));
    let later = now + SAVE_DELAY / 2;
    let effects = fetched(&mut sync, later, Some(copy(4, there)), here);
    let (next, sent) = done(&effects, here);
    assert!(effects.contains(&Effect::Remember(4)));
    let all = Synced::from_settings(&next);
    match sent {
        Some((base, data)) => {
            assert_eq!((base, &data), (4, &all));
            assert_ne!(all, Synced::from_settings(there), "nothing new to send");
            assert_eq!(saved(&mut sync, later, 5, &next), [Effect::Remember(5)]);
        }
        None => assert_eq!(all, Synced::from_settings(there)),
    }
    // That was all of it.
    for second in 0..5 {
        let at = later + Duration::from_secs(second);
        assert!(sync.tick(at, ctx(&next)).is_empty());
    }
    next
}

#[test]
fn a_change_here_and_another_there_both_stay() {
    let was = renamed("Sam");
    let mut here = was.clone();
    here.sound_cues = false;
    here.chat.popups = false;
    let mut there = renamed("Robin");
    there.chat.popups_private_only = true;
    there.even_out_voices = true;
    let next = joined(&was, &here, &there);
    assert_eq!(next.nickname, "Robin");
    assert!(next.even_out_voices && !next.sound_cues);
    assert!(!next.chat.popups, "a switch of the same group");
    assert!(next.chat.popups_private_only);
    // What both changed is as the first to save it left it, and the rest still stays.
    here.nickname = "Kim".into();
    let next = joined(&was, &here, &there);
    assert_eq!(next.nickname, "Robin");
    assert!(!next.sound_cues);
    // Only one of them changed anything.
    assert_eq!(joined(&was, &was, &there).nickname, "Robin");
    assert_eq!(joined(&was, &here, &was).nickname, "Kim");
}

#[test]
fn a_save_another_computer_beat_goes_out_again_with_both_changes() {
    let now = Instant::now();
    let was = renamed("Sam");
    let mut sync = in_step(now, &was);
    let mut here = was.clone();
    here.sound_cues = false;
    sync.tick(now, ctx(&here));
    assert_eq!(save_base(&sync.tick(now + SAVE_DELAY, ctx(&here))), Some(3));
    // Beaten twice in a row, by a nickname and then by a switch.
    let mut there = renamed("Robin");
    for version in [4, 5] {
        let conflict = Answer::Saved(sync.generation(), Err(problem(problem::CONFLICT)));
        assert_eq!(sync.answer(now, conflict, ctx(&here)), [Effect::Fetch]);
        let effects = fetched(&mut sync, now, Some(copy(version, &there)), &here);
        let (next, sent) = done(&effects, &here);
        let (base, data) = sent.expect("the change goes out again");
        assert_eq!(base, version);
        assert_eq!(data.nickname.as_deref(), Some("Robin"));
        assert_eq!(data.sound_cues, Some(false));
        assert_eq!(data.even_out_voices, Some(version == 5));
        assert_eq!(Synced::from_settings(&next), data);
        here = next;
        there.even_out_voices = true;
    }
    assert_eq!(saved(&mut sync, now, 6, &here), [Effect::Remember(6)]);
    assert!(sync.tick(now + SAVE_DELAY, ctx(&here)).is_empty());
}

#[test]
fn servers_changed_on_two_computers_are_joined_one_by_one() {
    let servers = |all: &[(&str, &str)]| Settings {
        servers: all
            .iter()
            .map(|(address, name)| settings::Server {
                name: (*name).into(),
                ..settings::Server::new(*address)
            })
            .collect(),
        ..Settings::default()
    };
    let listed = |settings: &Settings| -> Vec<(String, String)> {
        let servers = settings.servers.iter();
        servers
            .map(|server| (server.address.clone(), server.name.clone()))
            .collect()
    };
    let was = servers(&[("a.example", "A"), ("b.example", "B"), ("c.example", "C")]);
    // Here one was renamed, one removed and one added.
    let here = servers(&[("b.example", "Bee"), ("c.example", "C"), ("d.example", "D")]);
    // There the order changed, one was removed and another added.
    let there = servers(&[("e.example", "E"), ("b.example", "B"), ("a.example", "A")]);
    let next = joined(&was, &here, &there);
    assert_eq!(
        listed(&next),
        listed(&servers(&[
            ("e.example", "E"),
            ("b.example", "Bee"),
            ("d.example", "D"),
        ]))
    );
    // Added in both places it is there once, as the other computer has it.
    let here = servers(&[("a.example", "A"), ("NEW.example", "Mine")]);
    let there = servers(&[("a.example", "A"), ("new.example", "Theirs")]);
    let was = servers(&[("a.example", "A")]);
    assert_eq!(listed(&joined(&was, &here, &there)), listed(&there));
    // Removed here and renamed there: it stays, since someone still cares about it.
    let here = servers(&[("a.example", "A")]);
    let was = servers(&[("a.example", "A"), ("b.example", "B")]);
    let there = servers(&[("a.example", "A"), ("b.example", "Bee")]);
    assert_eq!(listed(&joined(&was, &here, &there)), listed(&there));
    // Twice the same address: its entries can't be told apart, so the list is taken whole.
    let twice = servers(&[("a.example", "A"), ("a.example", "Again")]);
    let here = servers(&[("a.example", "A"), ("b.example", "B")]);
    let was = servers(&[("a.example", "A")]);
    assert_eq!(listed(&joined(&was, &here, &twice)), listed(&twice));
}

#[test]
fn a_server_added_there_leaves_the_password_kept_here() {
    let here = Settings {
        servers: vec![settings::Server {
            password: "sealed".into(),
            ..settings::Server::new("a.example")
        }],
        ..Settings::default()
    };
    let mut changed = here.clone();
    changed.servers[0].name = "Mine".into();
    let mut there = here.clone();
    there.servers.push(settings::Server::new("b.example"));
    let next = joined(&here, &changed, &there);
    assert_eq!(next.servers.len(), 2);
    assert_eq!(next.servers[0].name, "Mine");
    assert_eq!(next.servers[0].password, "sealed");
}

#[test]
fn what_is_set_for_people_is_joined_person_by_person() {
    let audio = |volume_percent| settings::UserAudio {
        volume_percent,
        ..settings::UserAudio::default()
    };
    let mut was = Settings::default();
    was.user_audio.insert("mara".into(), audio(80));
    was.user_audio.insert("theo".into(), audio(80));
    was.stream_muted.insert("mara".into());
    let mut here = was.clone();
    here.user_audio.insert("mara".into(), audio(120));
    here.user_audio.remove("theo");
    here.stream_muted.clear();
    here.stream_muted.insert("kai".into());
    let mut there = was.clone();
    there.user_audio.insert("kai".into(), audio(50));
    there.stream_muted.insert("noor".into());
    let next = joined(&was, &here, &there);
    assert_eq!(
        next.user_audio,
        [("mara".into(), audio(120)), ("kai".into(), audio(50))].into()
    );
    assert_eq!(next.stream_muted, ["kai".into(), "noor".into()].into());
}

#[test]
fn a_stream_quality_is_never_mixed() {
    let was = Settings::default();
    let mut here = was.clone();
    here.share.quality.frame_rate = 15;
    let mut there = was.clone();
    there.share.quality.video_kbps += 1000;
    assert_eq!(joined(&was, &here, &there).share, there.share);
}

#[test]
fn a_change_made_before_the_account_answered_stays() {
    let now = Instant::now();
    let was = renamed("Sam");
    let mut sync = started(3, now, &was);
    let mut here = was.clone();
    here.sound_cues = false;
    sync.tick(now, ctx(&here));
    let effects = fetched(&mut sync, now, Some(copy(4, &renamed("Robin"))), &here);
    let (next, sent) = done(&effects, &here);
    assert_eq!(next.nickname, "Robin");
    assert!(!next.sound_cues);
    assert_eq!(sent.map(|(base, _)| base), Some(4));
    // Of one from before the app was last closed nothing is known any more: with a newer
    // copy there is no telling who changed what, and the account's is taken whole.
    let mut sync = started(3, now, &here);
    let effects = fetched(&mut sync, now, Some(copy(4, &renamed("Robin"))), &here);
    let (next, sent) = done(&effects, &here);
    assert!(next.sound_cues);
    assert_eq!(sent, None);
}

#[test]
fn a_setting_the_newer_copy_lacks_or_garbles_stays_as_it_is_here() {
    let now = Instant::now();
    let was = renamed("Sam");
    let mut sync = in_step(now, &was);
    let mut here = was.clone();
    here.sound_cues = false;
    sync.tick(now, ctx(&here));
    let mut newer = copy(4, &renamed("Robin"));
    let data = newer.data.as_object_mut().unwrap();
    data.remove("sound_cues");
    data.insert("mic_start".into(), "shouting".into());
    data.insert("laser_mode".into(), true.into());
    let effects = fetched(&mut sync, now, Some(newer), &here);
    let (next, _) = done(&effects, &here);
    assert_eq!(next.nickname, "Robin");
    assert!(!next.sound_cues);
    assert_eq!(next.mic_start, was.mic_start);
    let Some(Effect::Save { data, .. }) = effects.last() else {
        panic!("{effects:?}")
    };
    assert_eq!(data["laser_mode"], true, "another version's, untouched");
    assert_eq!(data["sound_cues"], false);
}

#[test]
fn a_save_whose_answer_got_lost_is_known_when_it_comes_back() {
    let now = Instant::now();
    let was = renamed("Sam");
    let mut sync = in_step(now, &was);
    let sent = renamed("Sam B");
    sync.tick(now, ctx(&sent));
    assert_eq!(save_base(&sync.tick(now + SAVE_DELAY, ctx(&sent))), Some(3));
    // The server saved it as version 4, but its answer never came. Then the name changes
    // again: that is one change more, not one against it.
    let lost = Answer::Saved(sync.generation(), Err(problem(OFFLINE)));
    assert!(sync.answer(now, lost, ctx(&sent)).is_empty());
    let here = renamed("Sam C");
    let later = now + SAVE_DELAY + RETRY;
    sync.tick(later, ctx(&here));
    let again = sync.tick(later + SAVE_DELAY, ctx(&here));
    assert_eq!(save_base(&again), Some(3), "{again:?}");
    let conflict = Answer::Saved(sync.generation(), Err(problem(problem::CONFLICT)));
    assert_eq!(sync.answer(later, conflict, ctx(&here)), [Effect::Fetch]);
    let effects = fetched(&mut sync, later, Some(copy(4, &sent)), &here);
    let [Effect::Remember(4), Effect::Save { base: 4, data }] = &effects[..] else {
        panic!("{effects:?}")
    };
    assert_eq!(Synced::read(data).nickname.as_deref(), Some("Sam C"));

    // The very first save of an account works the same: that copy is no one else's, so
    // there is nothing to choose.
    let mut sync = started(0, now, &sent);
    assert_eq!(save_base(&fetched(&mut sync, now, None, &sent)), Some(0));
    let lost = Answer::Saved(sync.generation(), Err(problem(OFFLINE)));
    sync.answer(now, lost, ctx(&sent));
    sync.tick(now, ctx(&here));
    let effects = sync.tick(now + RETRY, ctx(&here));
    assert_eq!(save_base(&effects), Some(0), "{effects:?}");
    let conflict = Answer::Saved(sync.generation(), Err(problem(problem::CONFLICT)));
    sync.answer(now, conflict, ctx(&here));
    let effects = fetched(&mut sync, now, Some(copy(1, &sent)), &here);
    assert!(matches!(
        &effects[..],
        [Effect::Remember(1), Effect::Save { base: 1, .. }]
    ));
    assert_eq!(sync.choice, None);
}

/// The server took the first of two saves without an answer, and was gone for the second.
#[test]
fn the_first_of_several_lost_saves_is_known_when_it_comes_back() {
    let now = Instant::now();
    let was = renamed("Sam");
    let mut sync = in_step(now, &was);
    let mut at = now;
    for name in ["Sam B", "Sam C"] {
        let here = renamed(name);
        sync.tick(at, ctx(&here));
        at += SAVE_DELAY + RETRY;
        assert_eq!(save_base(&sync.tick(at, ctx(&here))), Some(3), "{name}");
        let lost = Answer::Saved(sync.generation(), Err(problem(OFFLINE)));
        assert!(sync.answer(at, lost, ctx(&here)).is_empty());
    }
    let here = renamed("Sam D");
    sync.tick(at, ctx(&here));
    at += SAVE_DELAY + RETRY * 2;
    assert_eq!(save_base(&sync.tick(at, ctx(&here))), Some(3));
    let conflict = Answer::Saved(sync.generation(), Err(problem(problem::CONFLICT)));
    assert_eq!(sync.answer(at, conflict, ctx(&here)), [Effect::Fetch]);
    let arrived = copy(4, &renamed("Sam B"));
    let effects = fetched(&mut sync, at, Some(arrived), &here);
    let [Effect::Remember(4), Effect::Save { base: 4, data }] = &effects[..] else {
        panic!("{effects:?}")
    };
    assert_eq!(Synced::read(data).nickname.as_deref(), Some("Sam D"));
}

#[test]
fn opening_the_chat_sends_nothing() {
    let now = Instant::now();
    let local = renamed("Sam");
    let mut sync = in_step(now, &local);
    let mut open = local.clone();
    open.chat.hidden = !local.chat.hidden;
    sync.tick(now, ctx(&open));
    assert!(sync.tick(now + SAVE_DELAY, ctx(&open)).is_empty());
}

#[test]
fn an_answer_that_comes_during_setup_holds_nothing_up_after_it() {
    let now = Instant::now();
    let local = renamed("Sam");
    let setup = Context {
        onboarding: true,
        ..ctx(&local)
    };
    // A check: it is asked again once setup is over.
    let mut sync = in_step(now, &local);
    assert_eq!(sync.tick(now + FETCH_EVERY, ctx(&local)), [Effect::Fetch]);
    let theirs = Some(copy(4, &renamed("Robin")));
    let answer = Answer::Fetched(sync.generation(), Ok(theirs));
    assert!(sync.answer(now, answer, setup).is_empty());
    assert!(sync.tick(now, setup).is_empty());
    assert_eq!(sync.tick(now, ctx(&local)), [Effect::Fetch]);

    // A save the server took is one, whatever is on the screen here.
    let mut sync = in_step(now, &local);
    let mine = renamed("Sam B");
    sync.tick(now, ctx(&mine));
    assert_eq!(save_base(&sync.tick(now + SAVE_DELAY, ctx(&mine))), Some(3));
    let setup = Context {
        onboarding: true,
        ..ctx(&mine)
    };
    let answer = SettingsSaved {
        version: 4,
        updated_at: 1_700_000_000,
    };
    let answer = Answer::Saved(sync.generation(), Ok(answer));
    assert_eq!(sync.answer(now, answer, setup), [Effect::Remember(4)]);
    assert!(sync.tick(now + SAVE_DELAY, ctx(&mine)).is_empty());

    // One that failed goes out after it.
    let newer = renamed("Sam C");
    sync.tick(now, ctx(&newer));
    assert_eq!(
        save_base(&sync.tick(now + SAVE_DELAY, ctx(&newer))),
        Some(4)
    );
    let setup = Context {
        onboarding: true,
        ..ctx(&newer)
    };
    let answer = Answer::Saved(sync.generation(), Err(problem(OFFLINE)));
    assert!(sync.answer(now, answer, setup).is_empty());
    assert_eq!(sync.tick(now, ctx(&newer)), [Effect::Fetch]);
    let effects = fetched(&mut sync, now, Some(copy(4, &mine)), &newer);
    assert_eq!(save_base(&effects), Some(4));
}

#[test]
fn a_choice_counts_while_a_check_is_out_and_is_asked_once() {
    let now = Instant::now();
    let local = renamed("Sam");
    let theirs = renamed("Robin");
    let choosing = || {
        let mut sync = started(0, now, &local);
        fetched(&mut sync, now, Some(copy(6, &theirs)), &local);
        let later = now + FETCH_EVERY;
        assert_eq!(sync.tick(later, ctx(&local)), [Effect::Fetch]);
        let answer = Answer::Fetched(sync.generation(), Ok(Some(copy(6, &theirs))));
        (sync, answer)
    };
    let (mut sync, late) = choosing();
    let effects = sync.choose(Choice::Account, now, ctx(&local));
    assert!(matches!(
        &effects[..],
        [Effect::Apply(_), Effect::Remember(6)]
    ));
    assert!(sync.answer(now, late, ctx(&theirs)).is_empty());
    assert_eq!(sync.choice, None);
    assert_eq!(sync.tick(now, ctx(&theirs)), [Effect::Fetch], "made anew");

    // This computer's, with the server gone just then: it goes out when that is back.
    let (mut sync, late) = choosing();
    let effects = sync.choose(Choice::ThisComputer, now, ctx(&local));
    assert_eq!(save_base(&effects), Some(6));
    assert!(sync.answer(now, late, ctx(&local)).is_empty());
    let failed = Answer::Saved(sync.generation(), Err(problem(OFFLINE)));
    assert!(sync.answer(now, failed, ctx(&local)).is_empty());
    assert_eq!(sync.status(true), Status::Offline);
    assert_eq!(save_base(&sync.tick(now + RETRY, ctx(&local))), Some(6));
    // Another computer saves in between: what was chosen here still stands.
    let conflict = Answer::Saved(sync.generation(), Err(problem(problem::CONFLICT)));
    assert_eq!(sync.answer(now, conflict, ctx(&local)), [Effect::Fetch]);
    let mut newer = theirs.clone();
    newer.even_out_voices = true;
    let effects = fetched(&mut sync, now, Some(copy(7, &newer)), &local);
    let (next, sent) = done(&effects, &local);
    assert_eq!(next.nickname, "Sam");
    assert!(next.even_out_voices);
    assert_eq!(sent.map(|(base, _)| base), Some(7));
}

#[test]
fn a_signed_out_answer_stops_and_forgets_the_version() {
    let now = Instant::now();
    let local = renamed("Sam");
    let mut sync = started(3, now, &local);
    let generation = sync.generation();
    assert_eq!(
        sync.answer(
            now,
            Answer::Fetched(generation, Err(problem(problem::SIGNED_OUT))),
            ctx(&local)
        ),
        [Effect::Remember(0), Effect::SessionEnded]
    );
    assert_eq!(sync.seen, 0);
    // The app has no session now, so nothing more is asked.
    let gone = Context {
        signed_in: false,
        ..ctx(&local)
    };
    assert!(sync.tick(now + FETCH_EVERY, gone).is_empty());
    assert_eq!(sync.status(false), Status::SignedOut);
}

#[test]
fn a_change_that_never_went_out_is_sent_at_the_next_look() {
    let now = Instant::now();
    let before = Settings::default();
    let after = renamed("Kim");
    // The server still has version 4, from before the nickname changed here.
    let mut sync = started(4, now, &after);
    let effects = fetched(&mut sync, now, Some(copy(4, &before)), &after);
    assert_eq!(save_base(&effects), Some(4));
    assert!(!effects.iter().any(|e| matches!(e, Effect::Apply(_))));
}

#[test]
fn offline_leaves_everything_alone_and_tries_again_soon() {
    let now = Instant::now();
    let local = renamed("Sam");
    let mut sync = in_step(now, &local);
    let mine = renamed("Sam B");
    sync.tick(now, ctx(&mine));
    assert!(save_base(&sync.tick(now + SAVE_DELAY, ctx(&mine))).is_some());
    let generation = sync.generation();
    assert!(
        sync.answer(
            now + SAVE_DELAY,
            Answer::Saved(generation, Err(problem(OFFLINE))),
            ctx(&mine)
        )
        .is_empty(),
        "nothing applied, nothing forgotten"
    );
    assert_eq!(sync.seen, 3);
    assert_eq!(sync.status(true), Status::Offline);
    assert!(
        sync.tick(now + SAVE_DELAY + RETRY / 2, ctx(&mine))
            .is_empty()
    );
    let effects = sync.tick(now + SAVE_DELAY + RETRY, ctx(&mine));
    assert_eq!(save_base(&effects), Some(3), "{effects:?}");
    assert_eq!(saved(&mut sync, now, 4, &mine), [Effect::Remember(4)]);
    assert_eq!(sync.status(true), Status::UpToDate(Some(now)));

    // A check that fails is tried again too, and changes nothing.
    let mut sync = started(3, now, &local);
    let generation = sync.generation();
    assert!(
        sync.answer(
            now,
            Answer::Fetched(generation, Err(problem(problem::SERVER))),
            ctx(&local)
        )
        .is_empty()
    );
    assert_eq!(sync.status(true), Status::Offline);
    assert_eq!(sync.tick(now + RETRY, ctx(&local)), [Effect::Fetch]);
}

#[test]
fn a_server_that_stays_away_is_asked_less_and_less_often() {
    let local = renamed("Sam");
    let mut now = Instant::now();
    let mut sync = started(3, now, &local);
    let fail = |sync: &mut SettingsSync, now| {
        let generation = sync.generation();
        sync.answer(
            now,
            Answer::Fetched(generation, Err(problem(problem::SERVER))),
            ctx(&local),
        );
    };
    for wait in [30, 60, 120, 240, 300, 300] {
        fail(&mut sync, now);
        let wait = Duration::from_secs(wait);
        let early = now + wait - Duration::from_secs(1);
        assert_eq!(sync.tick(early, ctx(&local)), []);
        now += wait;
        assert_eq!(sync.tick(now, ctx(&local)), [Effect::Fetch], "{wait:?}");
    }
    // Once it answers, the next failure is tried again soon.
    fetched(&mut sync, now, Some(copy(3, &local)), &local);
    assert_eq!(sync.status(true), Status::UpToDate(Some(now)));
    now += FETCH_EVERY;
    assert_eq!(sync.tick(now, ctx(&local)), [Effect::Fetch]);
    fail(&mut sync, now);
    assert_eq!(sync.tick(now + RETRY, ctx(&local)), [Effect::Fetch]);
}

#[test]
fn nothing_is_sent_or_checked_before_the_first_answer() {
    let now = Instant::now();
    let local = renamed("Sam");
    let mut sync = started(3, now, &local);
    let mine = renamed("Sam B");
    sync.tick(now, ctx(&mine));
    assert!(sync.tick(now + SAVE_DELAY, ctx(&mine)).is_empty());
    // The change waits for the check, then goes based on what it found, and only once.
    let effects = fetched(&mut sync, now, Some(copy(3, &local)), &mine);
    assert_eq!(save_base(&effects), Some(3));
    assert!(sync.tick(now + SAVE_DELAY, ctx(&mine)).is_empty());
}

#[test]
fn not_during_first_run_setup() {
    let now = Instant::now();
    let local = renamed("Sam");
    let mut sync = SettingsSync::new(3);
    let setup = Context {
        onboarding: true,
        ..ctx(&local)
    };
    assert!(sync.signed_in(now, setup).is_empty());
    assert!(sync.tick(now + FETCH_EVERY, setup).is_empty());
    let unsaved = Context {
        local: None,
        ..ctx(&local)
    };
    assert!(sync.tick(now + FETCH_EVERY, unsaved).is_empty());
    assert_eq!(sync.tick(now + FETCH_EVERY, ctx(&local)), [Effect::Fetch]);
}

#[test]
fn signing_out_forgets_the_version_and_drops_answers_on_their_way() {
    let now = Instant::now();
    let local = renamed("Sam");
    let mut sync = started(3, now, &local);
    let generation = sync.generation();
    assert_eq!(sync.signed_out(), [Effect::Remember(0)]);
    assert!(sync.signed_out().is_empty(), "once");
    assert_eq!(sync.seen, 0);
    // Signed in again straight away, the old answer doesn't count for the new session.
    assert_eq!(sync.signed_in(now, ctx(&local)), [Effect::Fetch]);
    let late = Answer::Fetched(generation, Ok(Some(copy(9, &renamed("Robin")))));
    assert!(sync.answer(now, late, ctx(&local)).is_empty());
    assert_eq!(sync.status(true), Status::Syncing);
}

#[test]
fn checks_every_five_minutes() {
    let now = Instant::now();
    let local = renamed("Sam");
    let mut sync = in_step(now, &local);
    assert!(sync.tick(now + FETCH_EVERY / 2, ctx(&local)).is_empty());
    assert_eq!(sync.tick(now + FETCH_EVERY, ctx(&local)), [Effect::Fetch]);
}

#[test]
fn a_save_keeps_fields_only_a_newer_version_knows() {
    let now = Instant::now();
    let local = renamed("Sam");
    let mut sync = started(3, now, &local);
    let mut newer = copy(3, &local);
    newer.data["laser_mode"] = serde_json::json!(true);
    fetched(&mut sync, now, Some(newer), &local);
    let mine = renamed("Sam B");
    sync.tick(now, ctx(&mine));
    let effects = sync.tick(now + SAVE_DELAY, ctx(&mine));
    let [Effect::Save { data, .. }] = &effects[..] else {
        panic!("{effects:?}")
    };
    assert_eq!(data["laser_mode"], true);
    assert_eq!(data["nickname"], "Sam B");
}

#[test]
fn a_server_that_lost_its_copy_is_given_this_computers_again() {
    let now = Instant::now();
    let local = renamed("Sam");
    let mut sync = started(3, now, &local);
    assert_eq!(save_base(&fetched(&mut sync, now, None, &local)), Some(0));
}

#[test]
fn the_status_line_says_how_long_ago_in_words() {
    assert_eq!(ago(Duration::from_secs(20)), "just now");
    assert_eq!(ago(Duration::from_secs(60)), "1 minute ago");
    assert_eq!(ago(Duration::from_secs(150)), "2 minutes ago");
    assert_eq!(ago(Duration::from_secs(3_700)), "1 hour ago");
    assert_eq!(ago(Duration::from_secs(3 * 3_600)), "3 hours ago");
}

/// Picking Private is its own setting beside `share`: a build that doesn't know it can still read
/// `share`, and leaves the choice in the account as it is.
#[test]
fn a_private_choice_survives_older_builds_and_other_share_changes() {
    let now = Instant::now();
    let was = Settings::default();
    let mut private = was.clone();
    private.share_private = Some(true);
    let data = copy(4, &private).data;
    assert_eq!(data["share_private"], true);
    let known = ["quality", "access", "audio", "camera", "game"];
    let share = data["share"].as_object().unwrap();
    assert!(share.keys().all(|key| known.contains(&key.as_str())));
    // Nobody picked anything here, so nothing is said of it.
    assert!(copy(4, &was).data.get("share_private").is_none());

    // Each computer changed another part of sharing.
    let mut other = was.clone();
    other.share.audio = false;
    for (here, there) in [(&private, &other), (&other, &private)] {
        let both = joined(&was, here, there);
        assert_eq!((both.share_private, both.share.audio), (Some(true), false));
    }

    // Picked just before the app closed, it never went out.
    let mut sync = started(3, now, &private);
    let effects = fetched(&mut sync, now, Some(copy(3, &was)), &private);
    let [Effect::Save { data, .. }] = &effects[..] else {
        panic!("{effects:?}")
    };
    assert_eq!(data["share_private"], true);
    // An account from before it is no difference to ask about.
    let mut sync = started(0, now, &private);
    fetched(&mut sync, now, Some(copy(3, &was)), &private);
    assert!(sync.choice.is_none());
}
