//! The bar that shows while somebody whispers.

use super::*;

#[test]
fn a_whisper_no_key_is_held_for_has_a_stop() {
    let mut rt = runtime(connected_whisper_toggled, (900.0, 790.0));
    settle(&mut rt);
    assert!(rt.state.whispering.is_some());
    click(&mut rt, "stop-whisper");
    settle(&mut rt);
    assert!(rt.state.whispering.is_none() && rt.find("whisper-bar").is_none());
    let mut rt = runtime(connected_whispering, (900.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("whisper-bar").is_some() && rt.find("stop-whisper").is_none());
}

#[test]
fn what_the_whisper_bar_says_stays_inside_it() {
    for scene in [
        connected_whispering,
        connected_whisper_muted,
        connected_whisper_elsewhere,
    ] {
        let mut rt = runtime(scene, (900.0, 790.0));
        settle(&mut rt);
        let ([x, y, w, h], _) = rt.presented("whisper-bar").expect("the bar");
        let ([tx, ty, tw, th], _) = rt.presented("whisper-words").expect("its words");
        assert!(tx >= x && tx + tw <= x + w && ty >= y && ty + th <= y + h);
        let ([mx, my, ..], _) = rt.presented("mute").expect("the microphone");
        assert!(
            my >= y + h && mx == x,
            "over the buttons, as wide as they are"
        );
    }
}
