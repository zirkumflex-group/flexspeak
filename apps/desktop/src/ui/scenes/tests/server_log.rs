//! The server log at the sidebar's foot.

use super::*;

/// The log opens and folds from its name and its chevron, and nothing on the stage moves.
#[test]
fn the_log_opens_at_the_sidebars_foot_without_moving_the_stage() {
    let mut rt = runtime(evening_watching, (2560.0, 1392.0));
    settle(&mut rt);
    let sidebar = rect(&rt, "sidebar");
    assert_eq!(sidebar[2], theme::size::SIDEBAR);
    let stage = rect(&rt, "main-pane");
    for (press, open) in [
        ("log-name", true),
        ("log-name", false),
        ("log-fold", true),
        ("log-fold", false),
    ] {
        click(&mut rt, press);
        settle(&mut rt);
        assert_eq!(!rt.state.log_pane.collapsed, open);
        assert_eq!(rect(&rt, "main-pane"), stage);
        assert_eq!(rect(&rt, "sidebar"), sidebar);
    }
}

#[test]
fn the_open_log_offers_search_and_escape_closes_it() {
    let mut rt = runtime(server_log, (900.0, 790.0));
    settle(&mut rt);
    click(&mut rt, "log-search-open");
    settle(&mut rt);
    assert!(rt.state.server().log.searching);
    assert!(rt.state.ui.log_search.focused);
    click(&mut rt, "log-people");
    settle(&mut rt);
    click(&mut rt, "log-person-0");
    settle(&mut rt);
    assert!(rt.state.server().log.person().is_some());
    assert!(rt.find("log-people-menu").is_none(), "closes on choosing");
    key(&mut rt, rune::Key::Escape, false);
    settle(&mut rt);
    assert!(!rt.state.server().log.searching);
    assert!(!rt.state.server().log.filtering());
}

/// What a line shows is what finds it, from the name into what they did.
#[test]
fn the_log_finds_the_words_a_line_shows() {
    let mut rt = runtime(server_log, (900.0, 790.0));
    settle(&mut rt);
    click(&mut rt, "log-search-open");
    typed(&mut rt, "mara conn");
    settle(&mut rt);
    assert!(says(&rt, "Mara connected"));
    assert!(!says(&rt, "Theo connected") && !says(&rt, "Mara lost connection"));
}

#[test]
fn the_server_log_leaves_a_small_windows_channels_their_rows() {
    for size in [(900.0, 790.0), crate::MIN_SIZE] {
        let mut rt = runtime(server_log_tall, size);
        settle(&mut rt);
        assert!(rt.find("server-log").is_some());
        assert!(rect(&rt, "channel-scroll")[3] > 60.0, "at {size:?}");
    }
}
