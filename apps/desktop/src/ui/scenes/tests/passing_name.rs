//! Another name until you leave, typed on your own row.

use super::*;

fn double_click(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.step_headless(1.0 / 60.0);
    }
    settle(rt);
}

fn field(rt: &Runtime<App>) -> bool {
    rt.find("passing-name").is_some()
}

#[test]
fn a_double_click_on_yourself_changes_your_name_for_now() {
    let mut rt = runtime(channel_tree, (900.0, 790.0));
    let mut commands = commands(&mut rt);
    settle(&mut rt);
    let (saved, servers) = (rt.state.nickname.clone(), rt.state.servers.clone());
    double_click(&mut rt, "member-1");
    assert!(field(&rt) && rt.state.ui.passing_name.focused);
    assert!(rt.state.server().selected_members.is_empty());
    // The old name is selected: what is typed takes its place, letter by letter on screen.
    typed(&mut rt, "Jam session");
    assert!(says(&rt, "Jam session"));
    key(&mut rt, rune::Key::Enter, false);
    settle(&mut rt);
    assert!(!field(&rt));
    let asked = asked(&mut commands);
    assert!(
        matches!(&asked[..], [client::Command::Rename(name)] if name == "Jam session"),
        "{asked:?}"
    );
    assert_eq!(rt.state.nickname, saved, "nothing is saved");
    assert!(rt.state.servers == servers);
}

#[test]
fn escape_leaves_the_name_and_a_click_elsewhere_takes_it() {
    let mut rt = runtime(channel_tree, (900.0, 790.0));
    let mut commands = commands(&mut rt);
    settle(&mut rt);
    double_click(&mut rt, "member-1");
    typed(&mut rt, "Nobody");
    key(&mut rt, rune::Key::Escape, false);
    settle(&mut rt);
    assert!(!field(&rt) && asked(&mut commands).is_empty());

    double_click(&mut rt, "member-1");
    typed(&mut rt, "Somebody");
    click(&mut rt, "member-3");
    assert!(!field(&rt));
    assert!(matches!(&asked(&mut commands)[..],
        [client::Command::Rename(name)] if name == "Somebody"));

    // The same name as before asks for nothing.
    double_click(&mut rt, "member-1");
    key(&mut rt, rune::Key::Enter, false);
    settle(&mut rt);
    assert!(!field(&rt) && asked(&mut commands).is_empty());
}

#[test]
fn a_name_too_short_says_so_and_waits() {
    let mut rt = runtime(channel_tree, (900.0, 790.0));
    let mut commands = commands(&mut rt);
    settle(&mut rt);
    double_click(&mut rt, "member-1");
    typed(&mut rt, "Jo");
    key(&mut rt, rune::Key::Enter, false);
    settle(&mut rt);
    assert!(field(&rt) && rt.state.ui.passing_name.focused);
    assert!(says(&rt, "at least 3"));
    assert!(asked(&mut commands).is_empty());
    typed(&mut rt, "Joel");
    assert!(!says(&rt, "at least 3"));
    click(&mut rt, "member-3");
    assert!(!field(&rt));
    assert_eq!(asked(&mut commands).len(), 1);
}

/// Somebody moves you while you type: the field goes with you, with what is in it.
#[test]
fn being_moved_keeps_what_you_type() {
    let mut rt = runtime(channel_tree, (900.0, 790.0));
    let mut commands = commands(&mut rt);
    settle(&mut rt);
    double_click(&mut rt, "member-1");
    typed(&mut rt, "Half a na");
    let id = rt.state.active.unwrap();
    let mut state = rt.state.server().state.clone();
    let me = state.channels[0].members.remove(0);
    state.channels[1].members.push(me);
    state.current = Some(state.channels[1].clone());
    rt.update(move |s, tx| {
        crate::ui::dispatch::dispatch(
            s,
            tx,
            crate::Message::Backend(id, client::Event::State(state)),
        );
    });
    settle(&mut rt);
    let renamed = |asked: Vec<client::Command>| {
        (asked.iter()).any(|command| matches!(command, client::Command::Rename(_)))
    };
    assert!(!renamed(asked(&mut commands)), "not half of it");
    assert!(field(&rt) && rt.state.ui.passing_name.focused);
    typed(&mut rt, "me");
    key(&mut rt, rune::Key::Enter, false);
    settle(&mut rt);
    assert!(
        asked(&mut commands).iter().any(
            |command| matches!(command, client::Command::Rename(name) if name == "Half a name")
        )
    );
}

#[test]
fn return_on_your_own_row_opens_the_field_too() {
    let mut rt = runtime(channel_tree, (900.0, 790.0));
    settle(&mut rt);
    rt.update(|_, tx| tx.focus("member-1", true));
    settle(&mut rt);
    key(&mut rt, rune::Key::Enter, false);
    settle(&mut rt);
    assert!(field(&rt) && rt.state.ui.passing_name.focused);
}
