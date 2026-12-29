//! The interface's colours and size, as chosen in the settings.

use super::theme::Theme;
use crate::App;

type CachedStyle = (
    crate::settings::Appearance,
    bool,
    Option<crate::themes::Colors>,
    std::rc::Rc<(Theme, rune_kit::Kit)>,
);

pub(super) fn style(s: &App) -> std::rc::Rc<(Theme, rune_kit::Kit)> {
    thread_local! {
        static STYLE: std::cell::RefCell<Option<CachedStyle>> = const { std::cell::RefCell::new(None) };
    }
    let dark = s.appearance.is_dark(s.system_dark);
    let (dark, colors) = if !s.appearance.ignore_omarchy
        && let Some(current) = &s.omarchy
    {
        (current.dark, Some(current.colors))
    } else {
        (
            dark,
            s.appearance
                .extra_theme(dark)
                .and_then(|id| s.theme_library.find(id)?.colors(dark))
                .copied(),
        )
    };
    STYLE.with_borrow_mut(|cache| {
        if let Some((appearance, cached_dark, cached_colors, value)) = cache
            && appearance == &s.appearance
            && *cached_dark == dark
            && *cached_colors == colors
        {
            return value.clone();
        }
        let t = super::theme(s);
        let value = std::rc::Rc::new((t, t.kit()));
        *cache = Some((s.appearance.clone(), dark, colors, value.clone()));
        value
    })
}

/// The zoom Settings > Appearance > Interface Size asks for, held back while the window is too
/// small for it, so the view never lays out below the window's minimum size.
pub fn interface_zoom(s: &App) -> f32 {
    let wanted = f32::from(s.interface_size) / 100.0;
    if wanted <= 1.0 {
        return 1.0;
    }
    let (width, height) = (
        s.window_size.0 * s.ui.window_zoom,
        s.window_size.1 * s.ui.window_zoom,
    );
    if width <= 0.0 || height <= 0.0 {
        return wanted;
    }
    let fits = (width / crate::MIN_SIZE.0).min(height / crate::MIN_SIZE.1);
    // In whole percent, so a window dragged a point at a time doesn't zoom by fractions.
    (wanted.min(fits).max(1.0) * 100.0).floor() / 100.0
}

/// The next interface size up or down from the current one, or the usual size.
pub(super) fn step_interface_size(current: u16, step: i32) -> u16 {
    let sizes = crate::settings::INTERFACE_SIZES;
    if step == 0 {
        return sizes[0];
    }
    let at = sizes
        .iter()
        .position(|size| *size >= current)
        .unwrap_or(sizes.len() - 1) as i32;
    sizes[(at + step).clamp(0, sizes.len() as i32 - 1) as usize]
}
