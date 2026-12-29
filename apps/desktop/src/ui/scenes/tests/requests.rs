//! Somebody asking to watch your stream.

use super::*;

/// Who asks to watch shows in the live bar, and on a card wherever that isn't in view.
#[test]
fn a_request_to_watch_can_be_answered_wherever_you_are() {
    use crate::client::Command;
    fn card(rt: &Runtime<App>) -> Option<[f32; 4]> {
        let elements = rt.elements();
        let is_it = |key: &str| key.starts_with("notice-watch-");
        let mut cards = elements
            .iter()
            .filter(|e| !e.exiting && e.key.as_deref().is_some_and(is_it));
        let card = cards.next().map(|e| e.target);
        assert!(cards.next().is_none(), "one at a time");
        card
    }
    let mut rt = runtime(sharing, crate::MIN_SIZE);
    settle(&mut rt);
    assert!(rt.find("allow").is_some() && card(&rt).is_none());
    for (scene, asking) in [
        (sharing_request_fullscreen as fn(&mut App), 2),
        (sharing_request_settings, 4),
        (sharing_request_elsewhere, 7),
    ] {
        let mut rt = runtime(scene, crate::MIN_SIZE);
        let (sender, mut commands) = tokio::sync::mpsc::channel(8);
        let asked_on = |s: &mut App| {
            let sessions = s.sessions.iter_mut();
            let mut shares =
                sessions.filter(|session| !session.streaming.sharing.shares.is_empty());
            shares.next().unwrap().id
        };
        let id = asked_on(&mut rt.state);
        rt.state.session_mut(id).unwrap().session = Some(sender);
        settle(&mut rt);
        let [x, y, width, height] = card(&rt).unwrap();
        // The live bar may have the same button, out of sight.
        let elements = rt.elements();
        let allow = elements.iter().find(|e| {
            let [left, top, ..] = e.target;
            e.key.as_deref() == Some("allow")
                && (x..x + width).contains(&left)
                && (y..y + height).contains(&top)
        });
        let [left, top, wide, tall] = allow.unwrap().target;
        click_at(&mut rt, left + wide / 2.0, top + tall / 2.0);
        match &asked(&mut commands)[..] {
            [Command::DecideViewer(1, viewer, true)] => assert_eq!(*viewer, asking),
            other => panic!("Unexpected commands: {other:?}"),
        }
        // Answered or withdrawn, it goes; the next one has their turn.
        let session = rt.state.session_mut(id).unwrap();
        let requests = &mut session.streaming.sharing.shares[0].requests;
        requests.remove(0);
        let more = requests.len();
        rt.invalidate();
        settle(&mut rt);
        assert_eq!(card(&rt).is_some(), more > 0);
    }
}

#[test]
fn once_four_watch_only_deny_is_left_and_it_says_why() {
    for scene in [sharing_request_full as fn(&mut App), sharing_options_full] {
        let mut rt = runtime(scene, crate::MIN_SIZE);
        settle(&mut rt);
        assert!(rt.find("allow").is_none() && rt.find("deny").is_some());
        assert!(says(&rt, "4 of 4 are watching"));
    }
}
