//! Picking people in the tree as files in a list, and moving your whole channel.

use super::*;
use std::collections::BTreeSet;

fn picked(rt: &Runtime<App>) -> Vec<u16> {
    let picked: &BTreeSet<u16> = &rt.state.server().selected_members;
    picked.iter().copied().collect()
}

/// The tree has Jan, Mara and Theo in Lobby, Ines in Raid night, and Noor, Kofi and Lena in
/// Late shift.
#[test]
fn shift_clicks_pick_everyone_in_between() {
    let mut rt = runtime(channel_tree, (900.0, 790.0));
    settle(&mut rt);
    click(&mut rt, "member-2");
    click_with(&mut rt, "member-5", true, false);
    assert_eq!(picked(&rt), [2, 3, 4, 5], "across channels");
    // It turns around the first one, both ways.
    click_with(&mut rt, "member-3", true, false);
    assert_eq!(picked(&rt), [2, 3]);
    click_with(&mut rt, "member-1", true, false);
    assert_eq!(picked(&rt), [1, 2]);
    // Others join it with Ctrl, and a range from the last of them with both.
    click_with(&mut rt, "member-4", false, true);
    assert_eq!(picked(&rt), [1, 2, 4]);
    click_with(&mut rt, "member-6", true, true);
    assert_eq!(picked(&rt), [1, 2, 4, 5, 6]);
    click_with(&mut rt, "member-5", false, true);
    assert_eq!(picked(&rt), [1, 2, 4, 6], "and leave it again");
    click(&mut rt, "member-7");
    assert_eq!(picked(&rt), [7]);
    // With nobody picked there is nothing to start from.
    key(&mut rt, rune::Key::Escape, false);
    assert!(picked(&rt).is_empty());
    click_with(&mut rt, "member-3", true, false);
    assert_eq!(picked(&rt), [3]);
}

#[test]
fn a_range_leaves_out_whoever_is_folded_away() {
    let mut rt = runtime(channel_tree, (900.0, 790.0));
    rt.state.server_mut().collapsed_channels.insert(3);
    rt.invalidate();
    settle(&mut rt);
    click(&mut rt, "member-3");
    click_with(&mut rt, "member-6", true, false);
    assert_eq!(picked(&rt), [3, 5, 6], "Ines can't be seen");
    // The one it started from is folded away: it starts anew.
    rt.state.server_mut().collapsed_channels.insert(1);
    rt.invalidate();
    settle(&mut rt);
    click_with(&mut rt, "member-7", true, false);
    assert_eq!(picked(&rt), [7]);
}

/// A range on a server with a tree of its own goes by what is seen there.
#[test]
fn a_range_follows_the_rows_of_a_dense_tree() {
    let mut rt = runtime(lyl::lyl, (900.0, 2300.0));
    settle(&mut rt);
    let rows = |rt: &Runtime<App>| -> Vec<u16> {
        let mut rows: Vec<(f32, u16)> = (rt.elements().iter())
            .filter(|e| !e.exiting)
            .filter_map(|e| {
                let id = e.key.as_deref()?.strip_prefix("member-")?.parse().ok()?;
                Some((e.rect[1], id))
            })
            .collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        rows.into_iter().map(|(_, id)| id).collect()
    };
    assert_eq!(crate::ui::people_shown(rt.state.server()), rows(&rt));
}

#[test]
fn shift_and_space_pick_a_range_from_the_keyboard() {
    let mut rt = runtime(channel_tree, (900.0, 790.0));
    settle(&mut rt);
    rt.update(|_, tx| tx.focus("member-2", true));
    settle(&mut rt);
    key(&mut rt, rune::Key::Text(" ".into()), false);
    rt.update(|_, tx| tx.focus("member-4", true));
    settle(&mut rt);
    rt.key(rune::KeyEvent {
        key: rune::Key::Text(" ".into()),
        mods: rune::Mods {
            shift: true,
            ..Default::default()
        },
    });
    settle(&mut rt);
    assert_eq!(picked(&rt), [2, 3, 4]);
}

#[test]
fn a_channels_menu_brings_your_whole_channel_there() {
    let mut rt = runtime(channel_menu_everyone, (900.0, 790.0));
    let mut commands = commands(&mut rt);
    settle(&mut rt);
    assert!(says(&rt, "3 people from Lobby, with you"));
    click(&mut rt, "channel-everyone");
    assert!(rt.state.ui.channel_menu.is_none());
    let asked = asked(&mut commands);
    assert!(
        matches!(&asked[..], [client::Command::Move(ids, 3), client::Command::Join(3, _)]
            if ids[..] == [2, 3]),
        "{asked:?}"
    );

    // Not where you are already, and not alone.
    let mut rt = runtime(channel_menu_everyone, (900.0, 790.0));
    rt.state.ui.channel_menu = Some((1, rune::PointerPress { x: 150.0, y: 170.0 }));
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("channel-join").is_some() && rt.find("channel-everyone").is_none());
    let mut rt = runtime(channel_menu_everyone, (900.0, 790.0));
    let state = &mut rt.state.server_mut().state;
    state.channels[0].members.truncate(1);
    state.current = Some(state.channels[0].clone());
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("channel-join").is_some() && rt.find("channel-everyone").is_none());
}

#[test]
fn whoever_you_may_not_move_stays_and_is_named() {
    let mut rt = runtime(channel_menu, (900.0, 790.0));
    let mut commands = commands(&mut rt);
    settle(&mut rt);
    assert!(says(&rt, "Without Theo"));
    click(&mut rt, "channel-everyone");
    assert!(matches!(&asked(&mut commands)[..],
        [client::Command::Move(ids, 3), client::Command::Join(3, _)] if ids[..] == [2]));

    // Where you may move nobody, or not go yourself, it is off.
    for (scene, denied) in [
        (channel_menu as fn(&mut App), true),
        (channel_menu_full, false),
    ] {
        let mut rt = runtime(scene, (900.0, 790.0));
        let mut commands = super::commands(&mut rt);
        if denied {
            let state = &mut rt.state.server_mut().state;
            for member in &mut state.channels[0].members {
                member.can_move = Some(false);
            }
            state.current = Some(state.channels[0].clone());
        }
        rt.invalidate();
        settle(&mut rt);
        click(&mut rt, "channel-everyone");
        assert!(super::asked(&mut commands).is_empty());
    }
}
