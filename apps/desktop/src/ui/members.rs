//! What you can do with the people in the channel tree: pick them (as files in a
//! list, `Pick`), open their context menu to poke, move, kick, ban or regroup them, and drag them
//! onto a channel. The menu greys out poking and moving, and leaves out kicking and banning,
//! when the server's permission hints rule them out; the server has the last word.

use std::time::Duration;

use rune::{Drag, El, Phase, PointerPress, Tx, col, el, icon, row, text};
use rune_kit::{Kit, MenuEntry, MenuItem};

use super::dispatch::{dispatch, send};
use super::icons;
use super::menus::{self, INSET, glyph, heading};
use super::monster::words::{local_date, moment, short_date};
use super::places::{self, Row};
use super::sections::Shown;
use super::state::MemberDrag;
use super::theme::{Theme, radius, size, ty};
use crate::contacts::Standing;
use crate::contacts_app::Msg;
use crate::monster::facts::thousands;
use crate::whisper::{Entry, Whom};
use crate::whisper_app::{Msg as Whisper, person};
use crate::{App, Message, Pick, client, keyboard, lyl};

/// How far the pointer travels before a press on a member becomes a drag.
const DRAG_START: f32 = 4.0;
/// Why an entry is greyed out, where the server says so beforehand.
pub(super) const DENIED: &str = "You don't have permission";

/// The member row with selection, its context menu and dragging.
pub fn interactive(s: &App, t: &Theme, member: &client::Member, row: El) -> El {
    let id = member.id;
    let selected = s.server().selected_members.contains(&id);
    let dragged =
        s.ui.drag
            .as_ref()
            .is_some_and(|drag| drag.ids.contains(&id));
    let live = s.server().connected && !s.loopback && !s.server().stopping;
    let mut row = row
        .role("button")
        .label(match s.contacts.standing(&member.uid) {
            // The colour of the name says it to everyone else.
            Some(standing) => format!("{}, {}", member.name, standing.title().to_lowercase()),
            None => member.name.clone(),
        })
        .checked(selected)
        .help(help(s, member));
    // Selection is outlined, so it never reads as the current channel's tint.
    row = if selected {
        row.fill(t.wash(0.07)).border(1.0, t.accent.alpha(0.55))
    } else {
        row.hover(t.wash(0.05))
    };
    if dragged {
        row = row.opacity(0.45);
    }
    if !live {
        return row;
    }
    // A double-click opens the private chat with them; on yourself, the field for another name.
    let open = if member.is_self {
        Message::OpenPassingName
    } else {
        Message::Chat(crate::chat::Action::Message(id))
    };
    let opened = open.clone();
    row.focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_pointer_move_local(|s: &mut App, p, tx: &mut Tx| {
            s.ui.row_origin = (p.window_x - p.x, p.window_y - p.y);
            tx.live_only();
        })
        .on_secondary_press(move |s: &mut App, point: PointerPress, _tx: &mut Tx| {
            if !s.server().selected_members.contains(&id) {
                s.server_mut().selected_members.clear();
            }
            close(s);
            s.ui.channel_menu = None;
            s.ui.member_menu = Some((id, point));
        })
        .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
            let at = super::polling::drag_point(s, d);
            match d.phase {
                Phase::Down => {
                    s.ui.drag = None;
                    tx.set_cursor(None);
                }
                Phase::Move => {
                    let travelled = d.dx.hypot(d.dy) >= DRAG_START;
                    if s.ui.drag.is_none() && travelled {
                        let ids = dragged_ids(s, id);
                        if s.can_move(&ids) {
                            s.ui.drag = Some(MemberDrag {
                                ids,
                                at,
                                target: None,
                            });
                        } else {
                            tx.set_cursor(Some(rune::Cursor::NotAllowed));
                        }
                    }
                    if let Some(drag) = &mut s.ui.drag {
                        drag.at = at;
                        tx.element_at(at.0, at.1, |s: &mut App, picked, _tx: &mut Tx| {
                            let under = picked.and_then(|p| channel_in_path(p.path()));
                            let target = under.filter(|id| {
                                let drag = s.ui.drag.as_ref();
                                drag.is_some_and(|drag| takes(s, *id, &drag.ids))
                            });
                            if let Some(drag) = &mut s.ui.drag {
                                drag.target = target;
                            }
                        });
                    }
                }
                Phase::Up => {
                    let drag = s.ui.drag.take();
                    tx.set_cursor(None);
                    if d.cancelled() {
                        return;
                    }
                    match drag {
                        Some(MemberDrag {
                            ids,
                            target: Some(channel),
                            ..
                        }) => dispatch(s, tx, Message::MoveMembers(ids, channel)),
                        Some(_) => {}
                        None => {
                            let pick = Pick::with(tx.mods());
                            dispatch(s, tx, Message::SelectMember(id, pick));
                        }
                    }
                }
            }
        })
        // With the focus on them, Space picks them as a click does, and Return is a double-click.
        .on_key(move |s: &mut App, key: &rune::KeyEvent, tx: &mut Tx| {
            let message = match &key.key {
                rune::Key::Enter => opened.clone(),
                rune::Key::Text(typed) if typed == " " => {
                    Message::SelectMember(id, Pick::with(key.mods))
                }
                rune::Key::Command(' ') if key.mods.shift => {
                    Message::SelectMember(id, Pick::AddRange)
                }
                rune::Key::Command(' ') => Message::SelectMember(id, Pick::Toggle),
                _ => return false,
            };
            // Held down, it is still one press.
            if !tx.key_repeat() {
                dispatch(s, tx, message);
            }
            true
        })
        // The first click has selected them.
        .on_double_press(send(open))
}

/// That someone is away, with what they left to say: "Away", or "Away: back at 8".
pub(super) fn away(member: &client::Member) -> Option<String> {
    let message = member.away.as_deref()?;
    Some(if message.is_empty() {
        "Away".to_owned()
    } else {
        format!("Away: {message}")
    })
}

/// A member row's tooltip: the full name, which a long one loses on the row, whether they are
/// away, their volume when you changed it, then what the row does.
fn help(s: &App, member: &client::Member) -> String {
    let mut help = member.name.clone();
    if member.is_self {
        help.push_str(" (you)");
    }
    if let Some(away) = away(member) {
        help.push_str(&format!("\n{away}"));
    }
    let roles = s.server().role_icons.of(member);
    if !roles.is_empty() {
        let names: Vec<_> = roles.iter().map(|role| role.name.as_str()).collect();
        help.push_str(&format!("\n{}", names.join(" · ")));
    }
    // The rest of what they are in, which the row has no room for.
    let (mut groups, here) = groups_of(s, member, false);
    let told = |name: &String| roles.iter().any(|role| role.name == *name);
    groups.retain(|name| !told(name));
    if !groups.is_empty() {
        help.push_str(&format!("\nGroups: {}", groups.join(", ")));
    }
    if let Some(here) = here.filter(|name| !told(name)) {
        help.push_str(&format!("\nChannel group: {here}"));
    }
    if member.is_self {
        help.push_str("\nDouble-click for another name for now · right-click for options");
        return help;
    }
    match s.contacts.standing(&member.uid) {
        Some(Standing::Friend) => help.push_str("\nFriend"),
        Some(Standing::Blocked) => help.push_str("\nBlocked by you"),
        None => {}
    }
    let audio = s.user_audio(&member.uid);
    if audio.muted {
        help.push_str("\nMuted by you");
    } else if !member.uid.is_empty() && audio.volume_percent != 100 {
        help.push_str(&format!("\nVolume {}%", audio.volume_percent));
    }
    help.push_str("\nDouble-click to message · right-click for options");
    help
}

/// The selection when the pressed member is part of it, else just that member.
fn dragged_ids(s: &App, id: u16) -> Vec<u16> {
    if s.server().selected_members.contains(&id) && s.server().selected_members.len() > 1 {
        s.server().selected_members.iter().copied().collect()
    } else {
        vec![id]
    }
}

/// Whether these people can be dropped on a channel. A spacer is a label, not somewhere to go,
/// and yourself you can only drop where you may join.
fn takes(s: &App, channel: u64, ids: &[u16]) -> bool {
    if ids.iter().all(|id| s.own_id() == Some(*id)) {
        return s.can_request_join(channel);
    }
    let mut channels = s.server().state.channels.iter();
    channels.any(|one| one.id == channel && one.spacer().is_none())
}

/// The channel whose node holds an element, from its key path (`channel-42`).
pub fn channel_in_path(path: &str) -> Option<u64> {
    path.rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter_map(|part| part.strip_prefix("channel-"))
        .find_map(|id| id.parse().ok())
}

fn close(s: &mut App) {
    s.ui.close_member_menu();
}

/// The names of the groups somebody is in, in the server's order, and of their group in the
/// channel. The defaults say nothing about anybody, so they are left out unless `all` are asked
/// for.
fn groups_of(s: &App, member: &client::Member, all: bool) -> (Vec<String>, Option<String>) {
    let state = &s.server().state;
    let filed = lyl::is(state);
    let named = |group: &client::Group| {
        // A heading is no group, though people are put in it.
        let told = (all || !group.default) && !(filed && lyl::title(&group.name).is_some());
        told.then(|| {
            if filed {
                lyl::plain(&group.name)
            } else {
                group.name.trim().to_owned()
            }
        })
    };
    let mut server: Vec<String> = Vec::new();
    for group in &state.server_groups {
        if member.server_groups.contains(&group.id)
            && let Some(name) = named(group)
            // A role there can have a twin whose name doesn't stand before its holder's.
            && !(filed && server.contains(&name))
        {
            server.push(name);
        }
    }
    let mut channel = state.channel_groups.iter();
    let channel = channel.find(|group| group.id == member.channel_group);
    (server, channel.and_then(named))
}

/// The groups you are in on the server on screen, but for those everybody is in.
pub(super) fn own_groups(s: &App) -> Vec<String> {
    let state = &s.server().state;
    let mut members = state.channels.iter().flat_map(|channel| &channel.members);
    let Some(me) = members.find(|member| member.is_self) else {
        return Vec::new();
    };
    let (mut groups, channel) = groups_of(s, me, false);
    groups.extend(channel);
    groups
}

/// The member context menu, about one person or everyone picked. What you do every day stands in
/// it by what it is for: talking to them, how you hear and see them, what they are to you while
/// Settings has friends and blocked people marked, then who and where they are. Their groups,
/// kicking and banning wait in Manage, so the menu itself is short and has no red in it. For
/// several people it has only what makes sense to do with all of them at once.
pub fn menu(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some((id, point)) = s.ui.member_menu else {
        return;
    };
    let Some(member) = s.find_member(id) else {
        return;
    };
    let ids = dragged_ids(s, id);
    let title = if ids.len() > 1 {
        format!("{} people", ids.len())
    } else if member.is_self {
        format!("{} (you)", member.name)
    } else {
        member.name.clone()
    };
    let k = &menus::kit(t, k);
    if s.ui.member_stats && ids.len() == 1 {
        stats(s, t, k, layer, member, title, point);
        return;
    }
    let mut menu = menus::at_pointer(s, "member-menu", point, layer)
        .label(title.clone())
        .min_width(200.0)
        .on_close(close)
        .custom(heading(t, "member-menu-title", title))
        .separator();
    // An entry that is done once it is picked.
    let pick = |item: MenuItem, message: Message| {
        item.on_select_tx(move |s: &mut App, tx: &mut Tx| {
            close(s);
            dispatch(s, tx, message.clone());
        })
    };
    if ids.len() == 1 && member.is_self {
        let (label, message) = if s.server().away.is_some() {
            ("I'm Back", Message::ComeBack)
        } else {
            ("Away…", Message::OpenAway)
        };
        menu = menu
            .item(pick(
                MenuItem::new(label)
                    .key("member-menu-away")
                    .lead(glyph(t, &icons::MOON)),
                message,
            ))
            .item(
                MenuItem::new("Change Nickname…")
                    .key("member-menu-nickname")
                    .lead(glyph(t, &icons::PENCIL))
                    .on_select_tx(|s: &mut App, tx: &mut Tx| {
                        close(s);
                        super::settings::change_nickname(s, tx);
                    }),
            );
        // Who the server knows you as, for a saved one.
        if let Some(index) = s.saved_index(&s.server().address) {
            menu = menu.item(pick(
                MenuItem::new("Change Identity…")
                    .key("member-menu-identity")
                    .lead(glyph(t, &icons::KEY_ROUND)),
                Message::EditIdentity(index),
            ));
        }
        menu = menu.separator();
    }
    let others: Vec<&client::Member> = (ids.iter())
        .filter_map(|id| s.find_member(*id))
        .filter(|member| !member.is_self)
        .collect();
    let mut poke = MenuItem::new("Poke…")
        .key("member-menu-poke")
        .lead(glyph(t, &icons::POKE));
    if others.iter().any(|member| member.can_poke == Some(false)) {
        poke = poke.disabled(true).description(DENIED);
    }
    // Without their identity there is nothing to find them by.
    let who: Vec<Entry> = others.iter().filter_map(|one| person(one)).collect();
    let whisper = (!who.is_empty() && s.extra_on(crate::extras::Extra::Whisper)).then(|| {
        let now = Whisper::To(others.iter().map(|one| one.id).collect());
        whisper_item(s, t, "member-menu-whisper", who, now, None)
    });
    let mute = |muted| {
        MenuItem::new(if muted { "Unmute" } else { "Mute" })
            .key("member-menu-mute")
            // One glyph for both, so it never looks like Volume's below it.
            .lead(glyph(t, &icons::SPEAKER_X))
    };
    if ids.len() > 1 {
        menu = menu.item(pick(poke, Message::PokePeople(ids.clone())));
        if let Some(whisper) = whisper {
            menu = menu.item(whisper);
        }
        // Without their identity there is nothing to remember it by.
        let mut known = others.iter().filter(|member| !member.uid.is_empty());
        if known.clone().next().is_some() {
            let muted = known.all(|member| s.user_audio(&member.uid).muted);
            menu = menu.item(pick(mute(muted), Message::MutePeople(ids.clone(), !muted)));
        }
        menu = menu.separator();
    } else if !member.is_self {
        menu = menu
            .item(pick(
                MenuItem::new("Message")
                    .key("member-menu-message")
                    .lead(glyph(t, &icons::MESSAGE)),
                Message::Chat(crate::chat::Action::Message(id)),
            ))
            .item(pick(poke, Message::OpenPoke(id)));
        if !member.uid.is_empty() {
            let audio = s.user_audio(&member.uid);
            let mut volume = MenuItem::new("Volume…")
                .key("member-menu-volume")
                .lead(glyph(t, &icons::SPEAKER_ON));
            if audio.volume_percent != 100 {
                volume = volume.shortcut(format!("{}%", audio.volume_percent));
            }
            if let Some(whisper) = whisper {
                menu = menu.item(whisper);
            }
            menu = menu
                .separator()
                .item(pick(mute(audio.muted), Message::ToggleUserMute(id)))
                .item(pick(volume, Message::OpenUserVolume(id)));
            // Where there are no streams it is only there to be turned off.
            let always = s.auto_watch.contains(&member.uid);
            if always || !super::streams::too_old(s) {
                menu = menu.item(pick(
                    MenuItem::new("Always Watch")
                        .key("member-menu-always")
                        .lead(glyph(t, &icons::EYE))
                        .checked(always),
                    Message::ToggleAutoWatch(id),
                ));
            }
            if s.contacts.on {
                let standing = s.contacts.standing(&member.uid);
                let mark = |to: Standing| {
                    let next = (standing != Some(to)).then_some(to);
                    Message::Contacts(Msg::Mark(id, next))
                };
                let (friend, add) = match standing {
                    Some(Standing::Friend) => ("Remove Friend", &icons::FRIEND_REMOVE),
                    _ => ("Add Friend", &icons::FRIEND_ADD),
                };
                menu = menu
                    .separator()
                    .item(pick(
                        MenuItem::new(friend)
                            .key("member-menu-friend")
                            .lead(glyph(t, add)),
                        mark(Standing::Friend),
                    ))
                    .item(pick(
                        MenuItem::new(if standing == Some(Standing::Blocked) {
                            "Unblock"
                        } else {
                            "Block"
                        })
                        .key("member-menu-block")
                        .lead(glyph(t, &icons::BAN)),
                        mark(Standing::Blocked),
                    ));
            }
        }
        menu = menu.separator();
    }
    if ids.len() == 1 {
        menu = menu.item(
            MenuItem::new("Stats")
                .key("member-menu-stats")
                .lead(glyph(t, &icons::BARS))
                .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                    dispatch(s, tx, Message::MemberStats(id));
                }),
        );
    }
    if let Some((item, bring)) = bring_item(s, t, &ids) {
        menu = menu.item(pick(item, bring));
    }
    menu = menu
        .item(move_item(s, t, member, &ids))
        .item(manage_item(s, t, &ids));
    if ids.len() > 1 {
        menu = menu.separator().item(pick(
            MenuItem::new("Clear Selection")
                .key("member-menu-clear")
                .lead(glyph(t, &icons::X)),
            Message::ClearSelection,
        ));
    }
    // A context menu anchors at its point; the trigger only receives focus back.
    let _ = menu.build(k, layer);
}

/// Bringing whoever isn't in your channel there, without a search for it among all of them.
fn bring_item(s: &App, t: &Theme, ids: &[u16]) -> Option<(MenuItem, Message)> {
    let yours = s.server().state.current.as_ref()?.id;
    let ids: Vec<u16> = (ids.iter().copied())
        .filter(|id| s.own_id() != Some(*id) && s.member_channel(*id) != Some(yours))
        .collect();
    if ids.is_empty() {
        return None;
    }
    let mut item = MenuItem::new("Move to Your Channel")
        .key("member-menu-bring")
        .lead(glyph(t, &icons::LOCATE));
    if !s.can_move(&ids) {
        // Move to Channel right under it is off as well, and says why in the menu itself.
        item = item.aria_disabled(true).help(DENIED);
    }
    Some((item, Message::MoveMembers(ids, yours)))
}

/// Moving everyone picked to a channel, or joining one yourself.
fn move_item(s: &App, t: &Theme, member: &client::Member, ids: &[u16]) -> MenuItem {
    let yourself = member.is_self && ids.len() == 1;
    let server = s.server();
    let list = &server.state.channels;
    // The channel all of them are in already.
    let here = (ids.first().and_then(|id| s.member_channel(*id)))
        .filter(|here| ids.iter().all(|id| s.member_channel(*id) == Some(*here)));
    let entry = |row| match row {
        Row::Label(name) => MenuEntry::Label(name),
        Row::Line => MenuEntry::Separator,
        Row::Channel { place, name, step } => {
            let channel = &list[place];
            let kind = if channel.has_password {
                &icons::LOCK
            } else {
                &icons::VOLUME
            };
            let (people, target) = (ids.to_vec(), channel.id);
            let mut item = MenuItem::new(name)
                .lead(glyph(t, kind).ml(super::home::indent(step)))
                .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                    close(s);
                    dispatch(s, tx, Message::MoveMembers(people.clone(), target));
                });
            if here == Some(target) {
                item = item.aria_disabled(true).help(match (yourself, ids) {
                    (true, _) => "You're in this channel".to_owned(),
                    (false, [_]) => format!("{} is in this channel", member.name),
                    _ => "They're all in this channel".to_owned(),
                });
            } else if let Some(refusal) = channel.join_access.refusal().filter(|_| yourself) {
                item = item.aria_disabled(true).help(refusal);
            }
            MenuEntry::item(item)
        }
    };
    let channels: Vec<MenuEntry> = places::rows(list, &server.whole_tree(), here)
        .into_iter()
        .map(entry)
        .collect();
    let allowed = s.can_move(ids);
    let movable = allowed && !channels.is_empty();
    let item = MenuItem::new(if yourself {
        "Join Channel"
    } else {
        "Move to Channel"
    })
    .key("member-menu-move")
    .lead(glyph(t, &icons::MOVE_IN))
    .disabled(!movable);
    if movable {
        item.submenu(channels, s.ui.move_menu)
            .on_submenu(|s: &mut App, open| s.ui.move_menu = open)
    } else if !allowed {
        item.description(DENIED)
    } else {
        item
    }
}

/// What the people who run a server do with someone: their groups (`ui::groups`), kicking and
/// banning. Their groups alone, where there is nobody you may kick or ban.
fn manage_item(s: &App, t: &Theme, ids: &[u16]) -> MenuItem {
    let people = ids.to_vec();
    let groups = MenuItem::new("Groups…")
        .key("member-menu-groups")
        .lead(glyph(t, &icons::USERS))
        .on_select_tx(move |s: &mut App, tx: &mut Tx| {
            close(s);
            dispatch(s, tx, Message::OpenGroups(people.clone()));
        });
    // Permission hints are per target, so everyone picked has to allow it, but for yourself,
    // whom it leaves out.
    let others = |id: &&u16| s.own_id() != Some(**id);
    let allowed = |hint: fn(&client::Member) -> Option<bool>| {
        ids.iter().any(|id| others(&id))
            && ids.iter().filter(others).all(|id| {
                s.find_member(*id)
                    .is_some_and(|member| hint(member) != Some(false))
            })
    };
    let actions = [
        (
            "Kick From Channel…",
            "member-menu-kick-channel",
            &icons::MOVE_OUT,
            client::Moderation::KickChannel,
            allowed(|member| member.can_kick_channel),
        ),
        (
            "Kick From Server…",
            "member-menu-kick-server",
            &icons::USER_X,
            client::Moderation::KickServer,
            allowed(|member| member.can_kick_server),
        ),
        (
            "Ban…",
            "member-menu-ban",
            &icons::BAN,
            client::Moderation::Ban(Some(super::modals::DEFAULT_BAN_SECONDS)),
            allowed(|member| member.can_ban),
        ),
    ];
    if !actions.iter().any(|action| action.4) {
        return groups;
    }
    let mut entries = vec![MenuEntry::item(groups), MenuEntry::Separator];
    for (label, key, of, action, _) in actions.into_iter().filter(|action| action.4) {
        let ids = ids.to_vec();
        entries.push(MenuEntry::item(
            MenuItem::new(label)
                .key(key)
                .lead(menus::danger_glyph(t, of))
                .danger(true)
                .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                    close(s);
                    dispatch(s, tx, Message::OpenModeration(ids.clone(), action));
                }),
        ));
    }
    MenuItem::new("Manage")
        .key("member-menu-manage")
        .lead(glyph(t, &icons::SHIELD))
        .submenu(entries, s.ui.manage_menu)
        .on_submenu(|s: &mut App, open| s.ui.manage_menu = open)
}

/// The member menu's Stats page, in place of the actions until Back: what the server says about
/// them, as a table to read. Nothing in it but Back can be pressed or lights up.
fn stats(
    s: &App,
    t: &Theme,
    k: &Kit,
    layer: &mut Vec<El>,
    member: &client::Member,
    title: String,
    point: PointerPress,
) {
    // Back is the page's only entry, and carries the name the menu is headed by.
    let mut k = k.clone();
    k.ty.ui_compact = ty::BODY_STRONG;
    let menu = menus::at_pointer(s, "member-menu", point, layer)
        .label(format!("Stats of {title}"))
        .min_width(300.0)
        .on_close(close)
        .item(
            MenuItem::new(title)
                .key("member-menu-back")
                .a11y_label("Back")
                .lead(icon(&icons::ARROW_LEFT, 14.0).color(t.muted))
                .on_select(|s: &mut App| s.ui.member_stats = false),
        )
        .separator();
    let waiting = client::MemberStats::default();
    // What counts up was true when the server answered and has kept counting since.
    let (since, stats) = s
        .server()
        .member_stats
        .get(&member.id)
        .map_or((Duration::ZERO, &waiting), |(at, stats)| {
            (at.elapsed(), stats)
        });
    let mut table = col()
        .key("member-stats")
        .role("description-list")
        .items_stretch()
        .py(4.0);
    let mut empty = true;
    if let Some(message) = &member.away {
        let message = if message.is_empty() { "Yes" } else { message };
        table = table.child(fact_words(t, "Away", message));
        empty = false;
    }
    let (groups, here) = groups_of(s, member, true);
    let groups = groups.join(", ");
    if !groups.is_empty() {
        table = table.child(fact_words(t, "Groups", &groups));
    }
    if let Some(here) = &here {
        table = table.child(fact_words(t, "In channel", here));
    }
    let after_groups = here.is_some() || !groups.is_empty();
    for (index, facts) in facts(stats, since, chrono::Local::now())
        .into_iter()
        .filter(|facts| !facts.is_empty())
        .enumerate()
    {
        empty = false;
        let mut block = col().key(format!("block-{index}")).role("none");
        if index > 0 || after_groups {
            block = block.pt(size::GAP);
        }
        for (label, value) in facts {
            block = block.child(fact_row(t, label, value));
        }
        table = table.child(block);
    }
    if empty {
        table = table.child(
            row().h(FACT_ROW).px(INSET).center_y().child(
                text(if stats.unanswered {
                    "Their stats couldn't be loaded"
                } else {
                    "The server doesn't show their stats"
                })
                .font(ty::BODY)
                .color(t.muted),
            ),
        );
    }
    let _ = menu.custom(table).build(&k, layer);
}

/// A line of the Stats page, lower than a menu's, as nothing presses it.
pub(super) const FACT_ROW: f32 = 24.0;
/// The column its labels stand in, so that the values start on one line close beside them.
const FACT_LABEL: f32 = 72.0;
/// How far words somebody typed run beside a label before they go on below.
const FACT_WORDS: f32 = 222.0;

/// One line of the Stats page: what it is, and what the server said or `None` until it has.
type Fact = (&'static str, Option<String>);

pub(super) fn fact_row(t: &Theme, label: &'static str, value: Option<String>) -> El {
    let value = match value {
        Some(value) => text(value).color(t.text),
        None => text("–").color(t.faint).a11y_hidden(),
    };
    row()
        .key(format!("fact-{label}"))
        .role("none")
        .h(FACT_ROW)
        .px(INSET)
        .gap(INSET)
        .center_y()
        .child(
            el().role("term")
                .w(FACT_LABEL)
                .shrink_by(0.0)
                .child(text(label).font(ty::BODY).color(t.muted)),
        )
        .child(el().role("definition").child(value.font(ty::BODY)))
}

/// The same with words somebody typed, which can take several lines: the label stands beside the
/// first.
pub(super) fn fact_words(t: &Theme, label: &'static str, words: &str) -> El {
    row()
        .key(format!("fact-{label}"))
        .role("none")
        .min_h(FACT_ROW)
        .px(INSET)
        .py(4.0)
        .gap(INSET)
        .items_start()
        .child(
            el().role("term")
                .w(FACT_LABEL)
                .shrink_by(0.0)
                .child(text(label).font(ty::BODY).color(t.muted)),
        )
        .child(
            col().role("definition").w(FACT_WORDS).child(
                text(words.to_owned())
                    .font(ty::BODY)
                    .color(t.text)
                    .w_full()
                    .wrap()
                    .wrap_anywhere(),
            ),
        )
}

/// What the Stats page says: about them, then about the client they use. The lines nearly
/// everybody has are there while the answers come in, so none of them moves as it is read.
fn facts(
    stats: &client::MemberStats,
    since: Duration,
    now: chrono::DateTime<chrono::Local>,
) -> [Vec<Fact>; 2] {
    let mut them: Vec<Fact> = Vec::new();
    let mut client: Vec<Fact> = Vec::new();
    let known = |facts: &mut Vec<Fact>, label, value: Option<String>| {
        if value.is_some() || !stats.complete {
            facts.push((label, value));
        }
    };
    let online = stats.online.map(|online| online + since);
    known(&mut them, "Online", online.map(span));
    known(
        &mut them,
        "Last active",
        stats.idle.map(|idle| match idle + since {
            idle if idle < ACTIVE => "Now".into(),
            idle => format!("{} ago", span(idle)),
        }),
    );
    known(
        &mut them,
        "Visits",
        stats.connections.map(|count| {
            let count = thousands(count);
            match stats.first_seen.and_then(local_date) {
                Some(first) => format!("{count} since {}", short_date(first, now.date_naive())),
                None => count,
            }
        }),
    );
    // Servers count this visit as the last one, which only says again how long they are online.
    // Until that is in, there is no telling which visit it is.
    let this_visit = |at: i64| match online {
        Some(online) => (now.timestamp() - at).abs_diff(online.as_secs() as i64) < SAME_VISIT,
        None => !stats.complete,
    };
    if let Some(at) = stats.last_connected.filter(|at| !this_visit(*at)) {
        them.push(("Last visit", Some(moment(at))));
    }
    // TeamSpeak's own client gives a bare number; "3.?.?" is somebody else's.
    let version = stats.version.as_deref().map(|version| {
        if version.starts_with(|c: char| c.is_ascii_digit()) && !version.contains('?') {
            format!("TeamSpeak {version}")
        } else {
            version.to_owned()
        }
    });
    let app = [version.as_deref(), stats.platform.as_deref()]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    known(&mut client, "App", Some(app).filter(|app| !app.is_empty()));
    known(
        &mut client,
        "Country",
        stats
            .country
            .as_deref()
            .filter(|code| !code.is_empty())
            .map(str::to_uppercase),
    );
    if let (Some(down), Some(up)) = (stats.month_down, stats.month_up)
        && down + up > 0
    {
        client.push((
            "This month",
            Some(format!(
                "↓ {}  ↑ {}",
                crate::usage::format_bytes(down as f64),
                crate::usage::format_bytes(up as f64)
            )),
        ));
    }
    [them, client]
}

/// Inactive for less than this reads as active: the server counts from their last sound or
/// click.
const ACTIVE: Duration = Duration::from_secs(60);

/// How many seconds apart the start of this visit and the last one's may be and still be the same:
/// one comes from this computer's clock, the other from the server's.
const SAME_VISIT: u64 = 900;

/// A length of time in its two largest units: "3 d 4 h", "2 h 14 min", "45 min".
fn span(time: Duration) -> String {
    let minutes = time.as_secs() / 60;
    let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    match (days, hours) {
        (0, 0) if minutes == 0 => "under a minute".into(),
        (0, 0) => format!("{minutes} min"),
        (0, _) if minutes == 0 => format!("{hours} h"),
        (0, _) => format!("{hours} h {minutes} min"),
        (_, 0) => format!("{days} d"),
        _ => format!("{days} d {hours} h"),
    }
}

/// Whispering to `who`, people or a channel: right away with `now`, until it is stopped, or with
/// the saved lists. A tick puts them on one or takes them off, and the menu stays for the next.
/// `heard` says why it can't be right away: they hear you as it is.
pub(super) fn whisper_item(
    s: &App,
    t: &Theme,
    key: &str,
    who: Vec<Entry>,
    now: Whisper,
    heard: Option<&str>,
) -> MenuItem {
    // It is in the menu of a person and in that of a channel.
    let pick = |item: MenuItem, message: Whisper| {
        item.on_select_tx(move |s: &mut App, tx: &mut Tx| {
            s.ui.close_member_menu();
            s.ui.close_channel_menu();
            dispatch(s, tx, Message::Whisper(message.clone()));
        })
    };
    let mut entries = vec![MenuEntry::item(pick(
        MenuItem::new("Whisper Now")
            .key("whisper-now")
            .lead(glyph(t, &icons::EAR))
            .description(heard.unwrap_or("Until you press Stop"))
            .disabled(heard.is_some()),
        now,
    ))];
    let address = &s.server().address;
    let lists = s.whisper.lists.iter().enumerate();
    let lists: Vec<_> = lists
        .filter(|(_, list)| matches!(list.to, Whom::Listed(_)) && list.for_server(address))
        .collect();
    if !who.is_empty() {
        if !lists.is_empty() {
            entries.push(MenuEntry::Separator);
            entries.push(MenuEntry::Label("Whisper Lists".into()));
        }
        for (index, list) in lists {
            let known = |one: &Entry| list.to.entries().iter().any(|known| known.same(one));
            let on = who.iter().all(known);
            let mut item = MenuItem::new(list.name.clone())
                .key(format!("whisper-put-{index}"))
                .checked(on);
            if !list.key.trim().is_empty() {
                item = item.shortcut(keyboard::label(&list.key));
            }
            let who = who.clone();
            entries.push(MenuEntry::item(item.on_select_tx(
                move |s: &mut App, tx: &mut Tx| {
                    let (list, who) = (index, who.clone());
                    dispatch(s, tx, Message::Whisper(Whisper::Put { list, who, on: !on }));
                },
            )));
        }
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::item(pick(
            MenuItem::new("New List…")
                .key("whisper-new")
                .lead(glyph(t, &icons::PLUS)),
            Whisper::NewWith(who),
        )));
    }
    MenuItem::new("Whisper")
        .key(key)
        .lead(glyph(t, &icons::EAR))
        .disabled(!s.live())
        .submenu(entries, s.ui.whisper_menu)
        .on_submenu(|s: &mut App, open| s.ui.whisper_menu = open)
}

/// The label that follows the pointer while members are dragged.
pub fn ghost(s: &App, t: &Theme, layer: &mut Vec<El>) {
    let Some(drag) = &s.ui.drag else {
        return;
    };
    let who = match drag.ids.as_slice() {
        [one] => s
            .find_member(*one)
            .map_or_else(|| "1 person".to_owned(), |member| member.name.clone()),
        many => format!("{} people", many.len()),
    };
    let target = drag.target.and_then(|id| {
        let mut channels = s.server().state.channels.iter();
        let channel = channels.find(|channel| channel.id == id)?;
        let shown = s.server().whole_tree().names.remove(&id);
        Some(shown.map_or_else(|| channel.name.clone(), Shown::in_full))
    });
    let label = match target {
        Some(channel) => format!("{who} → {channel}"),
        None => who,
    };
    // Offset from the pointer, so picking the channel underneath never finds the label.
    layer.push(
        row()
            .key("member-drag")
            .absolute(drag.at.0 + 14.0, drag.at.1 + 12.0)
            .gap(6.0)
            .px(10.0)
            .py(5.0)
            .center_y()
            .radius(radius::PILL)
            .fill(t.raised)
            .border(1.0, t.accent.alpha(0.5))
            .box_shadow(super::theme::shadow(
                0.0,
                4.0,
                12.0,
                rune::Color::BLACK.alpha(0.3),
            ))
            .a11y_hidden()
            .child(icon(&icons::MOVE, 13.0).color(t.accent))
            .child(text(label).font(ty::SMALL).color(t.text)),
    );
}

#[cfg(test)]
mod tests {
    use super::{channel_in_path, facts, span};
    use crate::client::MemberStats;
    use std::time::Duration;

    /// The page says each thing once, and only what there is to say.
    #[test]
    fn stats_leave_out_what_says_nothing() {
        let now = chrono::Local::now();
        let at = now.timestamp();
        let said = |stats: &MemberStats| {
            facts(stats, Duration::ZERO, now)
                .into_iter()
                .flatten()
                .map(|(label, value)| (label, value.unwrap_or_default()))
                .collect::<Vec<_>>()
        };
        // Before an answer, the lines everybody has are there without a value.
        let waiting = said(&MemberStats::default());
        assert_eq!(
            waiting.iter().map(|fact| fact.0).collect::<Vec<_>>(),
            ["Online", "Last active", "Visits", "App", "Country"]
        );
        assert!(waiting.iter().all(|fact| fact.1.is_empty()));
        // The history alone: when they connected would go again once their time online is in.
        let mut stats = MemberStats {
            last_connected: Some(at - 90),
            connections: Some(1284),
            version: Some("3.6.2".into()),
            platform: Some("Linux".into()),
            month_down: Some(0),
            month_up: Some(0),
            ..Default::default()
        };
        assert_eq!(said(&stats).len(), 5);
        stats.online = Some(Duration::from_secs(60));
        stats.idle = Some(Duration::from_secs(5));
        stats.complete = true;
        assert_eq!(
            said(&stats),
            [
                ("Online", "1 min".to_owned()),
                ("Last active", "Now".to_owned()),
                ("Visits", "1,284".to_owned()),
                ("App", "TeamSpeak 3.6.2 · Linux".to_owned()),
            ]
        );
        // A server that means the visit before this one, and one that keeps the time online to
        // itself, are both worth the line.
        let last_visit =
            |stats: &MemberStats| said(stats).iter().any(|fact| fact.0 == "Last visit");
        stats.last_connected = Some(at - 86_400);
        assert!(last_visit(&stats));
        stats.last_connected = Some(at - 90);
        assert!(!last_visit(&stats));
        stats.online = None;
        assert!(last_visit(&stats));
        assert!(!said(&stats).iter().any(|fact| fact.0 == "Online"));
        // What a client that doesn't say its version sends isn't TeamSpeak's.
        stats.version = Some("3.?.?".into());
        assert!(said(&stats).contains(&("App", "3.?.? · Linux".to_owned())));
        // Refused both.
        let refused = MemberStats {
            complete: true,
            ..Default::default()
        };
        assert!(said(&refused).is_empty());
    }

    #[test]
    fn stats_read_in_words_people_use() {
        assert_eq!(span(Duration::from_secs(30)), "under a minute");
        assert_eq!(span(Duration::from_secs(45 * 60)), "45 min");
        assert_eq!(span(Duration::from_secs(2 * 3600)), "2 h");
        assert_eq!(span(Duration::from_secs(2 * 3600 + 14 * 60)), "2 h 14 min");
        assert_eq!(
            span(Duration::from_secs(3 * 86400 + 4 * 3600 + 59)),
            "3 d 4 h"
        );
        assert_eq!(span(Duration::from_secs(86400 + 30 * 60)), "1 d");
    }

    #[test]
    fn a_drop_finds_the_innermost_channel_in_a_key_path() {
        assert_eq!(
            channel_in_path("window/content/sidebar/channel-scroll/channels/channel-7/name"),
            Some(7)
        );
        assert_eq!(
            channel_in_path("channels/channel-7/members/channel-9/member-3"),
            Some(9)
        );
        assert_eq!(channel_in_path("channels/channel-scroll/footer"), None);
    }
}
