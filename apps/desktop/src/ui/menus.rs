//! How the menus look: who or what one is about in bold over its entries, a quiet glyph before
//! each, and what stands beside the words plain enough to read.

use rune::{El, Icon, PointerPress, el, icon, row, text};
use rune_kit::{Kit, Menu, Placement};

use super::theme::{Theme, size, ty};
use crate::App;

/// How far a menu's words stand from its edge, as the kit's own rows do.
pub const INSET: f32 = 12.0;

/// The kit for a menu: what stands beside or under an entry's words (a volume, Connect, why it
/// is greyed out) is there to be read, so it is `muted` where the kit has it `faint`.
pub fn kit(t: &Theme, k: &Kit) -> Kit {
    let mut k = k.clone();
    k.c.text_faint = t.muted;
    k.ty.small = ty::SMALL;
    k.ty.small_medium = ty::NUMERIC;
    k
}

/// The menu of what was pressed at `point`. It opens below and to the right, and where the window
/// ends above or to the left; one that fits neither below nor above moves up until all of it
/// shows, as Windows' own do. rune-kit's `context_menu` would cut it off instead.
pub fn at_pointer(s: &App, key: &str, point: PointerPress, layer: &mut Vec<El>) -> Menu {
    // What a menu hangs on. Beside it, unlike under it, a menu may slide along the window's
    // height. The window may have got smaller since.
    let (wide, tall) = s.window_size;
    layer.push(
        el().key(format!("{key}-trigger"))
            .absolute(point.x.min(wide), point.y.min(tall))
            .size(0.0, 0.0)
            .unmirrored()
            .a11y_hidden(),
    );
    Menu::new(key)
        .open(true)
        .placement(Placement::RightStart)
        .gutter(0.0)
}

/// The glyph an entry is found by, quieter than its words, which say the rest.
pub fn glyph(t: &Theme, of: &'static Icon) -> El {
    icon(of, 14.0).color(t.muted.alpha(0.8))
}

/// The same before an entry in the danger colour.
pub fn danger_glyph(t: &Theme, of: &'static Icon) -> El {
    icon(of, 14.0).color(t.poor.alpha(0.75))
}

/// Who or what the menu is about, over what can be done there. A menu with one goes on with a
/// separator, and has the same name for a screen reader.
pub fn heading(t: &Theme, key: &str, title: String) -> El {
    row()
        .key(key.to_owned())
        .h(size::CONTROL)
        .px(INSET)
        .center_y()
        .a11y_hidden()
        .child(text(title).font(ty::BODY_STRONG).color(t.text).truncate())
}
