//! People: what their rows show, their menus, groups and stats.

use super::*;

/// Someone away has a moon on their row, with what they left to say.
#[test]
fn someone_away_is_marked_on_their_row_and_in_their_stats() {
    let mut rt = runtime(channel_tree_away, (900.0, 790.0));
    settle(&mut rt);
    assert_eq!(
        label_in(&rt, "away-3", &["8"]).as_deref(),
        Some("Away: back at 8")
    );
    assert_eq!(label_in(&rt, "away-4", &["Away"]).as_deref(), Some("Away"));
    assert!(rt.find("away-1").is_some(), "you, too");
    assert!(rt.find("away-2").is_none());
    let tip = tooltip(&mut rt, "member-3");
    assert!(tip.starts_with("Theo\nAway: back at 8\n"), "{tip}");
    // It goes as they come back.
    rt.state.server_mut().state.channels[0].members[2].away = None;
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("away-3").is_none());

    let mut rt = runtime(member_stats_away, (900.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("fact-Away").is_some());
    assert!(says(&rt, "Dinner, then the gym"));
    let mut rt = runtime(member_stats, (900.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("fact-Away").is_none());
}

/// Your own menu has you go away and come back, and nobody else's does.
#[test]
fn your_own_menu_sets_you_away_and_brings_you_back() {
    let mut rt = runtime(member_menu_self, (900.0, 790.0));
    let mut commands = commands(&mut rt);
    settle(&mut rt);
    assert!(says(&rt, "Away…") && !says(&rt, "I'm Back"));
    click(&mut rt, "member-menu-away");
    assert!(rt.state.ui.member_menu.is_none());
    assert!(rt.state.ui.away_message.focused, "ready to be typed in");
    typed(&mut rt, "back at 8");
    assert!(says(&rt, "9 / 80"));
    key(&mut rt, rune::Key::Enter, false);
    settle(&mut rt);
    assert!(rt.find("set-away").is_none(), "the dialog is closed");
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Away(Some(message))) if message == "back at 8"
    ));

    rt.state.ui.member_menu = Some((1, rune::PointerPress { x: 150.0, y: 90.0 }));
    rt.invalidate();
    settle(&mut rt);
    assert!(says(&rt, "I'm Back") && !says(&rt, "Away…"));
    click(&mut rt, "member-menu-away");
    assert!(rt.state.ui.member_menu.is_none() && rt.state.server().away_draft.is_none());
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Away(None))
    ));

    let mut rt = runtime(member_menu, (900.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("member-menu-away").is_none());
}

/// Your own menu leads to the field your name is in, ready to type another: the one all
/// servers share, or this server's where it has one of its own.
#[test]
fn your_own_menu_leads_to_your_nickname() {
    let mut rt = runtime(member_menu_self, (900.0, 790.0));
    settle(&mut rt);
    click(&mut rt, "member-menu-nickname");
    settle(&mut rt);
    assert!(rt.state.ui.member_menu.is_none());
    assert_eq!(rt.state.settings_page, Some(SettingsPage::Profile));
    typed(&mut rt, "Robin Hood");
    assert_eq!(rt.state.nickname, "Robin Hood");

    let mut rt = runtime(member_menu_self, (900.0, 790.0));
    let address = rt.state.server().address.trim().to_owned();
    let mut servers = rt.state.servers.iter_mut();
    let server = servers.find(|server| server.address.trim() == address);
    server.expect("it is saved").nickname = "Captain".into();
    rt.invalidate();
    settle(&mut rt);
    click(&mut rt, "member-menu-nickname");
    settle(&mut rt);
    assert_eq!(rt.state.settings_page, None);
    typed(&mut rt, "Major");
    assert_eq!(rt.state.server_editor.as_ref().unwrap().nickname, "Major");
}

/// Who someone is stands on their row there as pictures, and in words when pointed at.
#[test]
fn a_persons_roles_are_on_their_row() {
    let mut rt = runtime(lyl::lyl, (900.0, 2300.0));
    settle(&mut rt);
    let ida = rt.state.server().state.channels.iter();
    let ida = ida.flat_map(|channel| &channel.members);
    let ida = ida
        .clone()
        .find(|member| member.name.starts_with("Ida"))
        .unwrap()
        .id;
    let row = format!("member-{ida}");
    let (x, _) = rt.find(&row).expect("the row");
    let (roles, _) = rt.find(&format!("{row}/roles")).expect("the pictures");
    assert!(roles > x, "at its end");
    let mika = rt.state.server().state.current_members()[1].id;
    assert!(
        rt.find(&format!("member-{mika}/roles")).is_none(),
        "no rank"
    );
}

/// Roles the server has no picture of stand there by name, but never in place of the
/// person's own. Pointing at somebody tells all they are in.
#[test]
fn roles_without_a_picture_are_named() {
    let mut rt = runtime(lyl::lyl_names, (1100.0, 2600.0));
    settle(&mut rt);
    let members = rt.state.server().state.current_members().to_vec();
    let id = |name: &str| members.iter().find(|m| m.name == name).expect(name).id;
    let said = |rt: &Runtime<App>, name: &str| -> Vec<String> {
        let row = format!("member-{}/roles", id(name));
        let ([x, y, w, h], _) = rt.presented(&row).expect("their roles");
        let inside = |one: &[f32; 4]| {
            one[0] >= x - 0.5
                && one[0] + one[2] <= x + w + 0.5
                && one[1] >= y - 0.5
                && one[1] + one[3] <= y + h + 0.5
        };
        let marks = rt.elements().into_iter().filter(|one| inside(&one.rect));
        marks.filter_map(|one| one.help).collect()
    };
    assert_eq!(said(&rt, "Ole").last().map(String::as_str), Some("BKA"));
    assert!(said(&rt, "Greta").contains(&"Teamleitung".to_owned()));
    let greta = id("Greta");
    let wide = |rt: &Runtime<App>| {
        let roles = format!("member-{greta}/roles");
        rt.presented(&roles).expect("their roles").0[2]
    };
    let whole = wide(&rt);
    for channel in &mut rt.state.server_mut().state.channels {
        let mut people = channel.members.iter_mut();
        if let Some(member) = people.find(|member| member.id == greta) {
            member.name.push_str(" Sommerfeld-Brandt");
        }
    }
    rt.invalidate();
    settle(&mut rt);
    let short = wide(&rt);
    assert!(short < whole - 20.0, "{short} of {whole}, for a long name");

    let row = format!("member-{}", id("Finn"));
    hover(&mut rt, &row);
    rt.step_headless(rt.help_delay + 0.2);
    let tip = rt
        .help_tooltip()
        .map(|(tip, _)| tip.to_owned())
        .expect("a tooltip");
    for group in ["Silber", "FSK 18", "Besonderes Verdienstabzeichen"] {
        assert!(tip.contains(group), "{tip}");
    }
    assert_eq!(tip.matches("SEK").count(), 1, "said once: {tip}");
}

/// The Stats page has every group somebody is in, but no heading, and says a name once.
#[test]
fn stats_list_every_group() {
    for scene in [lyl::lyl_stats, lyl::lyl_stats_many] {
        let mut rt = runtime(scene, (760.0, 560.0));
        settle(&mut rt);
        let state = &rt.state.server().state;
        let mut members = state.current_members().iter();
        let finn = members.find(|member| member.name == "Finn").expect("Finn");
        let mut held: Vec<String> = Vec::new();
        for group in &state.server_groups {
            let name = crate::lyl::plain(&group.name);
            if finn.server_groups.contains(&group.id)
                && crate::lyl::title(&group.name).is_none()
                && !held.contains(&name)
            {
                held.push(name);
            }
        }
        assert!(held.len() >= 7);
        let shown = |words: &str| {
            let mut all = rt.elements().into_iter();
            all.any(|one| one.text.as_deref() == Some(words))
        };
        assert!(shown(&held.join(", ")), "{held:?}");
        assert!(shown("Ausbilder"), "their group in the channel");
    }
}

/// Ticking groups keeps the dialog open, so several can be picked in a row, and no row moves
/// from under the pointer.
#[test]
fn group_ticks_leave_the_dialog_open() {
    let open = |s: &mut App| groups(s, &[2]);
    let mut rt = runtime(open, (900.0, 790.0));
    settle(&mut rt);
    let row = rt.presented("group-9").expect("a row").0;
    for group in ["group-6", "group-9"] {
        click(&mut rt, group);
        settle(&mut rt);
    }
    let draft = rt.state.server().group_edit.as_ref().expect("still open");
    assert_eq!(draft.wanted, [(6, true), (9, true)].into());
    assert_eq!(rt.presented("group-9").expect("a row").0, row);
    click(&mut rt, "group-12");
    settle(&mut rt);
    let draft = rt.state.server().group_edit.as_ref().unwrap();
    assert_eq!(draft.wanted.len(), 2, "everybody has the default group");
    click(&mut rt, "groups-done");
    settle(&mut rt);
    assert!(rt.state.server().group_edit.is_none());
}

/// Escape closes a dialog about several people before it lets go of them.
#[test]
fn escape_closes_a_dialog_before_the_selection() {
    type Open = fn(&App) -> bool;
    let dialogs: [(crate::Message, Open); 2] = [
        (crate::Message::OpenGroups(vec![2, 4]), |s| {
            s.server().group_edit.is_some()
        }),
        (crate::Message::PokePeople(vec![2, 4]), |s| {
            s.server().poke.is_some()
        }),
    ];
    for (message, open) in dialogs {
        let mut rt = runtime(connected, (900.0, 790.0));
        rt.state.server_mut().selected_members = [2, 4].into();
        let _ = rt.state.update(message);
        rt.state.sync_fields();
        rt.invalidate();
        settle(&mut rt);
        assert!(open(&rt.state));
        key(&mut rt, rune::Key::Escape, false);
        assert!(!open(&rt.state));
        assert_eq!(rt.state.server().selected_members.len(), 2);
        key(&mut rt, rune::Key::Escape, false);
        assert!(rt.state.server().selected_members.is_empty());
    }
}

/// With as many groups as LiveYourLife has: you type, Enter gives the one that is left, and
/// the headings the server files them by are no groups to give.
#[test]
fn a_group_among_two_hundred_is_found_by_typing() {
    let mut rt = runtime(lyl::lyl, (1100.0, 720.0));
    settle(&mut rt);
    let id = rt.state.server().state.current_members()[1].id;
    rt.state.ui.member_menu = Some((id, rune::PointerPress { x: 150.0, y: 250.0 }));
    rt.state.ui.manage_menu = true;
    rt.invalidate();
    settle(&mut rt);
    click(&mut rt, "member-menu-groups");
    settle(&mut rt);
    assert!(rt.state.ui.member_menu.is_none(), "the dialog takes over");
    let ([_, top, _, tall], _) = rt.presented("groups-list").expect("the list");
    assert!(rt.presented("groups-done").expect("the button").0[1] >= top + tall);
    assert!(rt.state.ui.group_search.focused, "ready to type");
    typed(&mut rt, "bka");
    settle(&mut rt);
    let rows: Vec<_> = (rt.elements().iter())
        .filter_map(|one| {
            one.key
                .as_ref()?
                .strip_prefix("group-")?
                .parse::<u64>()
                .ok()
        })
        .collect();
    let state = &rt.state.server().state;
    let named = |id: &u64| state.server_groups.iter().find(|group| group.id == *id);
    let names: Vec<_> = (rows.iter().filter_map(named))
        .map(|group| group.name.as_str())
        .collect();
    assert_eq!(names, ["BKA Veteran", "BKA"]);
    let bka = rows[1];
    key(&mut rt, rune::Key::Enter, false);
    settle(&mut rt);
    let draft = rt.state.server().group_edit.as_ref().expect("still open");
    assert_eq!(draft.wanted, [(bka, true)].into());
}

/// Kicking is two presses from the menu, and one that opened shuts the others.
#[test]
fn a_kick_is_reached_through_manage() {
    let mut rt = runtime(member_menu, (900.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("member-menu-kick-channel").is_none());
    click(&mut rt, "member-menu-move");
    settle(&mut rt);
    assert!(rt.state.ui.move_menu);
    click(&mut rt, "member-menu-manage");
    settle(&mut rt);
    assert!(rt.state.ui.manage_menu && !rt.state.ui.move_menu);
    click(&mut rt, "member-menu-kick-channel");
    settle(&mut rt);
    let draft = rt.state.server().moderation.as_ref().expect("the dialog");
    assert!(matches!(&draft.people[..], [mara] if mara.id == 2));
    let ui = &rt.state.ui;
    assert!(ui.member_menu.is_none() && !ui.manage_menu);
}

/// The name stays where it is between the menu and its Stats page, and Back leads back.
#[test]
fn stats_open_in_the_menus_place() {
    let mut rt = runtime(member_menu, (900.0, 790.0));
    settle(&mut rt);
    let (_, title) = rt.find("member-menu-title").expect("the name");
    click(&mut rt, "member-menu-stats");
    settle(&mut rt);
    assert!(rt.state.ui.member_stats && rt.find("member-menu-mute").is_none());
    let (_, back) = rt.find("member-menu-back").expect("the name, with Back");
    assert_eq!(title, back);
    click(&mut rt, "member-menu-back");
    settle(&mut rt);
    assert!(!rt.state.ui.member_stats && rt.find("member-menu-mute").is_some());
}

/// Also at the window's edges, and where the window has got smaller since.
#[test]
fn a_menu_at_the_pointer_moves_until_all_of_it_shows() {
    type Scene = fn(&mut App);
    let (wide, tall) = crate::MIN_SIZE;
    let scenes: [(Scene, &str); 6] = [
        (member_menu_friend, "member-menu"),
        (member_menu_blocked, "member-menu"),
        (member_menu_elsewhere_denied, "member-menu"),
        (channel_menu, "channel-menu"),
        (servers_rail_menu, "rail-menu"),
        (chat_line_menu, "chat-line-menu"),
    ];
    for (scene, menu) in scenes {
        for (x, y) in [
            (4.0, 4.0),
            (wide - 4.0, 4.0),
            (4.0, tall - 4.0),
            (wide - 4.0, tall - 4.0),
            (wide / 2.0, tall / 2.0),
            (wide + 200.0, tall + 200.0),
        ] {
            let mut rt = runtime(scene, crate::MIN_SIZE);
            let point = rune::PointerPress { x, y };
            let ui = &mut rt.state.ui;
            let member = ui.member_menu.as_mut().map(|(_, at)| at);
            let channel = ui.channel_menu.as_mut().map(|(_, at)| at);
            let server = ui.rail_menu.as_mut().map(|(_, at)| at);
            let line = ui.chat_line_menu.as_mut().map(|(_, at)| at);
            let opened = member.or(channel).or(server).or(line);
            *opened.expect("a menu") = point;
            rt.invalidate();
            settle(&mut rt);
            let within = |[x, y, w, h]: [f32; 4], [left, top, width, height]: [f32; 4]| {
                x >= left - 0.5
                    && y >= top - 0.5
                    && x + w <= left + width + 0.5
                    && y + h <= top + height + 0.5
            };
            let surface = rect(&rt, &format!("{menu}-menu"));
            let window = [0.0, 0.0, wide, tall];
            assert!(within(surface, window), "{menu} at {x}, {y}: {surface:?}");
            let own = ["menu", "trigger", "scrim"].map(|part| format!("{menu}-{part}"));
            let entries: Vec<_> = (rt.elements().into_iter())
                .filter(|e| {
                    let key = e.key.as_deref().unwrap_or_default();
                    key.starts_with(&format!("{menu}-")) && !own.iter().any(|own| own == key)
                })
                .map(|e| (e.key, e.target))
                .collect();
            assert!(entries.len() > 1, "{menu}: {entries:?}");
            for (key, entry) in entries {
                assert!(within(entry, surface), "{key:?} at {x}, {y}: {entry:?}");
            }
        }
    }
}

#[test]
fn the_menu_on_several_people_is_about_all_of_them() {
    let picked = |entry: &str| {
        let mut rt = runtime(member_menu_several, (900.0, 790.0));
        settle(&mut rt);
        click(&mut rt, entry);
        settle(&mut rt);
        assert!(rt.state.ui.member_menu.is_none(), "{entry}");
        rt
    };
    let rt = picked("member-menu-mute");
    for uid in ["uid-2", "uid-4"] {
        assert!(rt.state.user_audio(uid).muted, "{uid}");
    }
    let mut rt = picked("member-menu-poke");
    let draft = rt.state.server().poke.as_ref().expect("the dialog");
    assert_eq!(draft.names(), "Mara and Ines");
    // Escape closes that first, and only then lets go of them.
    key(&mut rt, rune::Key::Escape, false);
    assert!(rt.state.server().poke.is_none());
    assert_eq!(rt.state.server().selected_members.len(), 2);
    key(&mut rt, rune::Key::Escape, false);
    assert!(rt.state.server().selected_members.is_empty());
}

#[test]
fn bringing_somebody_over_is_one_press_unless_you_may_not() {
    for (scene, may) in [
        (member_menu_elsewhere as fn(&mut App), true),
        (member_menu_elsewhere_denied, false),
    ] {
        let mut rt = runtime(scene, (900.0, 790.0));
        settle(&mut rt);
        click(&mut rt, "member-menu-bring");
        settle(&mut rt);
        assert_eq!(rt.state.ui.member_menu.is_none(), may);
    }
    // Nobody has to be brought to where they are.
    let mut rt = runtime(member_menu, (900.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("member-menu-bring").is_none());
}

/// Puts the focus on somebody's row.
fn focus(rt: &mut Runtime<App>, id: u16) {
    let name = rt.state.find_member(id).expect("a person").name.clone();
    rt.focus_by_role_in("channels", "button", &name);
    settle(rt);
}

/// What has the focus, by its key.
fn focused(rt: &Runtime<App>) -> String {
    let key = rt.presented_focus_key();
    key.unwrap_or_default().to_owned()
}

#[test]
fn the_keyboard_picks_people_and_opens_their_chat() {
    let mut rt = runtime(connected, (900.0, 790.0));
    settle(&mut rt);
    let picked = |rt: &Runtime<App>| rt.state.server().selected_members.clone();
    let space = || rune::Key::Text(" ".into());
    focus(&mut rt, 2);
    key(&mut rt, space(), false);
    assert_eq!(picked(&rt), [2].into());
    key(&mut rt, rune::Key::Down, false);
    assert_eq!(focused(&rt), "member-3");
    key(&mut rt, space(), true);
    assert_eq!(picked(&rt), [2, 3].into(), "Ctrl adds to them");
    assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
    key(&mut rt, rune::Key::Enter, false);
    let theo = chat::Scope::Private("uid-3".into());
    assert_eq!(rt.state.server().chat.target, theo);
    assert!(rt.state.ui.chat_input.focused, "ready to type");
}

/// Tab goes past the channels and people in one step, the arrow keys through them.
#[test]
fn the_channel_tree_is_one_stop_for_tab() {
    for scene in [connected as fn(&mut App), lyl::lyl] {
        let mut rt = runtime(scene, (1100.0, 720.0));
        settle(&mut rt);
        let in_tree = |rt: &Runtime<App>| {
            let elements = rt.elements();
            let one = elements.iter().find(|e| e.focused && !e.exiting);
            one.is_some_and(|one| one.path.split('/').any(|part| part == "channels"))
        };
        // From whatever Tab reaches first, round the window once.
        let mut stops = Vec::new();
        for _ in 0..60 {
            key(&mut rt, rune::Key::Tab, false);
            stops.push(in_tree(&rt));
        }
        let mut visits = stops.split(|inside| !inside).filter(|run| !run.is_empty());
        assert!(visits.clone().next().is_some(), "Tab reaches it");
        assert!(visits.all(|run| run.len() == 1), "{stops:?}");
    }
    // Up at the first row it stays there, and End brings the last one into view.
    let row = |rt: &Runtime<App>| {
        let mut elements = rt.elements().into_iter();
        elements.find(|e| e.focused && !e.exiting).expect("a row")
    };
    let mut rt = runtime(lyl::lyl, (1100.0, 720.0));
    settle(&mut rt);
    let you = rt.state.server().own_place().expect("a channel").1;
    focus(&mut rt, you);
    key(&mut rt, rune::Key::Home, false);
    let first = row(&rt).path;
    key(&mut rt, rune::Key::Up, false);
    assert_eq!(row(&rt).path, first);
    key(&mut rt, rune::Key::End, false);
    settle(&mut rt);
    let last = row(&rt);
    assert_ne!(last.path, first);
    let [_, y, _, tall] = last.rect;
    let ([_, top, _, height], _) = rt.presented("channel-scroll").expect("the list");
    assert!(y >= top && y + tall <= top + height, "in view");
}

#[test]
fn manage_is_there_only_where_it_holds_more_than_groups() {
    for scene in [member_menu_self as fn(&mut App), member_menu_restricted] {
        let mut rt = runtime(scene, (900.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("member-menu-manage").is_none());
        click(&mut rt, "member-menu-groups");
        assert!(rt.state.server().group_edit.is_some());
    }
    // Yourself among those picked, the others can still be kicked.
    let mut rt = runtime(connected, (900.0, 790.0));
    rt.state.server_mut().selected_members = [1, 2].into();
    rt.state.ui.member_menu = Some((2, rune::PointerPress { x: 150.0, y: 240.0 }));
    rt.state.ui.manage_menu = true;
    rt.invalidate();
    settle(&mut rt);
    click(&mut rt, "member-menu-kick-channel");
    let draft = rt.state.server().moderation.as_ref().expect("the dialog");
    assert!(matches!(&draft.people[..], [mara] if mara.id == 2));
}

/// An older server has no streams, so nothing offers to watch or look for them there.
#[test]
fn a_server_without_streams_offers_none() {
    let shows = |scene: fn(&mut App), change: fn(&mut App), key: &str| {
        let mut rt = runtime(scene, (900.0, 790.0));
        change(&mut rt.state);
        rt.invalidate();
        settle(&mut rt);
        rt.find(key).is_some()
    };
    let old = |s: &mut App| s.server_mut().state.server_version = "3.13.7".into();
    assert!(shows(member_menu, |_| {}, "member-menu-always"));
    assert!(!shows(member_menu, old, "member-menu-always"));
    let watched = |s: &mut App| {
        s.server_mut().state.server_version = "3.13.7".into();
        s.auto_watch.insert("uid-2".into());
    };
    assert!(
        shows(member_menu, watched, "member-menu-always"),
        "to turn off"
    );
    let own = |s: &mut App| {
        connected(s);
        let (channel, _) = s.server().own_place().expect("a channel");
        s.ui.channel_menu = Some((channel, rune::PointerPress { x: 150.0, y: 170.0 }));
    };
    assert!(shows(own, |_| {}, "channel-streams"));
    assert!(!shows(own, old, "channel-streams"));
}

#[test]
fn stats_without_an_answer_dont_blame_the_server() {
    let refused = "The server doesn't show their stats";
    let failed = "Their stats couldn't be loaded";
    for (scene, says_it, not) in [
        (member_stats_refused as fn(&mut App), refused, failed),
        (member_stats_failed, failed, refused),
    ] {
        let mut rt = runtime(scene, (900.0, 790.0));
        settle(&mut rt);
        assert!(says(&rt, says_it) && !says(&rt, not));
    }
}

#[test]
fn return_closes_the_groups_dialog() {
    let open = |s: &mut App| groups(s, &[2]);
    let mut rt = runtime(open, (900.0, 790.0));
    settle(&mut rt);
    key(&mut rt, rune::Key::Enter, false);
    assert!(rt.state.server().group_edit.is_none());
}

/// What is under a dialog doesn't take the keys meant for the dialog.
#[test]
fn keys_do_nothing_behind_a_dialog() {
    let full = |rt: &mut Runtime<App>| {
        key(rt, rune::Key::Text("f".into()), false);
        rt.state.ui.fullscreen.is_some()
    };
    let mut rt = runtime(watching_five_below, (1400.0, 900.0));
    settle(&mut rt);
    let _ = (rt.state).update(crate::Message::OpenUserVolume(2));
    assert!(rt.state.ui.user_volume.is_some());
    rt.invalidate();
    settle(&mut rt);
    assert!(!full(&mut rt));
    key(&mut rt, rune::Key::Escape, false);
    assert!(rt.state.ui.user_volume.is_none());
    assert!(full(&mut rt));
}

#[test]
fn a_reply_begun_stays_when_they_leave() {
    let mut rt = runtime(poked_left, (900.0, 790.0));
    settle(&mut rt);
    assert!(!says(&rt, "They have left"), "nothing was begun");
    let mut rt = runtime(poked_left_writing, (900.0, 790.0));
    settle(&mut rt);
    assert!(says(&rt, "They have left"));
    let mut rt = runtime(poked_reply, (900.0, 790.0));
    settle(&mut rt);
    assert!(!says(&rt, "They have left"));
}
