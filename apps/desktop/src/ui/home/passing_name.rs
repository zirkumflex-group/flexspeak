//! The field on your own row for another name until you leave the server.

use rune::{El, Tx, el, row};
use rune_kit::TextInput;

use super::super::dispatch::dispatch;
use super::super::style::style;
use super::super::theme::{Theme, ty};
use super::super::widgets::error_text;
use super::channels::ROW_END;
use crate::{App, Message};

/// In place of your name, whose letters stay within two points of where they were.
pub(super) fn name_field(s: &App, height: f32) -> El {
    let server = s.server();
    let problem = server.passing_name.as_ref().and_then(|draft| draft.problem);
    let input = TextInput::new(&s.ui.passing_name)
        // Left empty, that is who you are again.
        .placeholder(s.name_for(server))
        .label("Your name here until you leave")
        .text_style(ty::TREE)
        .width(None)
        .height(height - 2.0)
        .invalid(problem.is_some())
        .on_edit(|s: &mut App| &mut s.ui.passing_name)
        .on_change(|s: &mut App, tx: &mut Tx| {
            let typed = s.ui.passing_name.text.clone();
            dispatch(s, tx, Message::PassingName(typed));
        })
        .on_submit(|s: &mut App, tx: &mut Tx| dispatch(s, tx, Message::SubmitPassingName))
        .on_blur(|s: &mut App, tx: &mut Tx| dispatch(s, tx, Message::LeavePassingName))
        .on_key(|s: &mut App, key: &rune::KeyEvent, tx: &mut Tx| {
            let leave = key.key == rune::Key::Escape;
            if leave {
                dispatch(s, tx, Message::CancelPassingName);
            }
            leave
        })
        .build(&style(s).1);
    el().key("passing-name")
        .grow(1.0)
        .min_w(0.0)
        .ml(-PADDING)
        .child(input)
}

/// What the field keeps clear before its words.
const PADDING: f32 = 6.0;

/// Under the row, why the name can't be used.
pub(super) fn problem(s: &App, t: &Theme, from: f32) -> Option<El> {
    let problem = s.server().passing_name.as_ref()?.problem?;
    let words = error_text(t, problem).key("passing-name-problem");
    let words = words.grow(1.0).min_w(0.0);
    Some(row().w_full().pl(from).pr(ROW_END).pb(4.0).child(words))
}
