//! Settings > Appearance: how large everything is, light or dark, and the colour themes.

use rune::{Color, El, col, el, icon, row, text};
use rune_kit::Kit;

use super::super::dispatch::send;
use super::super::icons;
use super::super::style::interface_zoom;
use super::super::theme::{Theme, motion, radius, size, ty};
use super::super::widgets::{
    Variant, button, choice_of_words, error_text, faint, fold_row, form_row,
};
use super::{
    Fold, Row, Section, advanced, content_width, found_at, item, row_key, switch, title_key,
};
use crate::settings::{Appearance, ColorScheme, ThemeName};
use crate::{App, Message, SettingsPage};

/// The colour scheme, then a theme for light and one for dark. Choices apply and save at once.
pub(super) fn sections(s: &App, t: &Theme, k: &Kit) -> Vec<Section> {
    let current = &s.appearance;
    let width = content_width(s);
    let schemes = grid(
        width,
        150.0,
        ColorScheme::ALL.len(),
        ColorScheme::ALL
            .into_iter()
            .map(|scheme| scheme_card(t, current, scheme))
            .collect(),
    )
    .role("radiogroup")
    .label("Colour scheme");
    let themes = grid(
        width,
        112.0,
        ThemeName::ALL.len(),
        ThemeName::ALL
            .into_iter()
            .map(|name| theme_card(t, current, name))
            .collect(),
    );
    let mut sections = vec![
        interface_section(s, t, k),
        Section::open(
            "scheme",
            "Colour Scheme",
            "appearance color light dark system mode",
            vec![item("", "", schemes)],
        ),
        Section::open(
            "themes",
            "Themes",
            "appearance theme accent colour color palette",
            // Each theme is found by name and opens at the section.
            std::iter::once(item("", "", themes))
                .chain(
                    ThemeName::ALL
                        .into_iter()
                        .map(|name| found_at(name.title(), title_key("themes"))),
                )
                .collect(),
        ),
        more_themes(s, t),
        advanced(
            s,
            t,
            SettingsPage::Appearance,
            vec![system_clients_row(s, t, k)],
        ),
    ];
    if let Some(current) = &s.omarchy {
        sections.insert(0, omarchy_section(s, t, k, &current.name));
    }
    sections
}

/// How large text and controls are drawn, a zoom over the whole window for screens where the
/// usual size reads small, and whether anything moves.
fn interface_section(s: &App, t: &Theme, k: &Kit) -> Section {
    use crate::settings::INTERFACE_SIZES;
    let sizes = choice_of_words(
        t,
        "interface-size",
        "Interface size",
        INTERFACE_SIZES
            .into_iter()
            .map(|size| (format!("{size}%"), Message::InterfaceSize(size)))
            .collect(),
        INTERFACE_SIZES
            .iter()
            .position(|size| *size == s.interface_size),
    );
    // The window may be too small to show what is chosen; see `interface_zoom`.
    let held_back = interface_zoom(s) + 0.005 < f32::from(s.interface_size) / 100.0;
    Section::boxed(
        "interface",
        "Interface",
        "",
        vec![
            item(
                "Interface size",
                "interface size zoom scale text font bigger larger smaller read readable",
                form_row(
                    t,
                    "Interface size",
                    Some(if held_back {
                        "Make the window larger to see this size."
                    } else if cfg!(target_os = "macos") {
                        "Also \u{2318}+ and \u{2318}\u{2212}."
                    } else {
                        "Also Ctrl+Plus and Ctrl+Minus."
                    }),
                    sizes,
                ),
            ),
            item(
                "Disable animations",
                "disable animations animation motion effects reduce",
                form_row(
                    t,
                    "Disable animations",
                    None,
                    switch(
                        "disable-animations",
                        "Disable animations",
                        s.appearance.disable_animations,
                        true,
                        k,
                        |s, disable_animations| {
                            Message::Appearance(Appearance {
                                disable_animations,
                                ..s.appearance.clone()
                            })
                        },
                    ),
                ),
            ),
        ],
    )
    .untitled()
}

/// Whether the channel tree lists the server's own logins too.
fn system_clients_row(s: &App, t: &Theme, k: &Kit) -> Row {
    let on = s
        .hide_system_clients
        .load(std::sync::atomic::Ordering::Relaxed);
    item(
        "Hide system clients",
        "serveradmin server query bot admin lobby channel tree list members people clients",
        form_row(
            t,
            "Hide system clients",
            Some("Such as serveradmin, the server's own query login."),
            switch(
                "hide-system-clients",
                "Hide system clients",
                on,
                true,
                k,
                |_, on| Message::HideSystemClients(on),
            ),
        ),
    )
}

/// Only on an Omarchy desktop, where the app follows the desktop's theme unless told not to.
fn omarchy_section(s: &App, t: &Theme, k: &Kit, name: &str) -> Section {
    let following = !s.appearance.ignore_omarchy;
    let detail = if following {
        format!("Using {name}.")
    } else {
        "Using the theme chosen below.".to_owned()
    };
    Section::boxed(
        "omarchy",
        "Omarchy",
        "omarchy desktop follow match theme",
        vec![item(
            "Match Omarchy theme",
            "match omarchy theme",
            form_row(
                t,
                "Match Omarchy theme",
                Some(&detail),
                switch(
                    "follow-omarchy",
                    "Match Omarchy theme",
                    following,
                    true,
                    k,
                    |s, on| {
                        Message::Appearance(Appearance {
                            ignore_omarchy: !on,
                            ..s.appearance.clone()
                        })
                    },
                ),
            ),
        )],
    )
}

/// The bundled collections and the user's own themes, one group each. They are folded away
/// until you open them or use one.
fn more_themes(s: &App, t: &Theme) -> Section {
    let groups = s.theme_library.collections();
    let used = [false, true]
        .into_iter()
        .any(|dark| s.appearance.extra_theme(dark).is_some());
    let open = s.ui.more_themes.unwrap_or(used);
    let width = content_width(s);
    let names: Vec<&str> = groups.iter().map(|(name, _)| *name).collect();
    let count: usize = groups.iter().map(|(_, themes)| themes.len()).sum();
    let line = fold_row(
        t,
        "more-themes-open",
        names.join(", "),
        format!("{count} themes"),
        open,
        move |s| s.ui.more_themes = Some(!open),
    );
    let mut rows = vec![item("", "", line)];
    let collections = groups
        .iter()
        .enumerate()
        .flat_map(|(index, (name, themes))| {
            let cards = || {
                let cards = themes.iter().map(|theme| extra_card(s, t, theme));
                col()
                    .key(format!("collection-{name}"))
                    .w_full()
                    // Apart from the cards above, so each caption goes with its own.
                    .pt(if index == 0 { 0.0 } else { 8.0 })
                    .gap(6.0)
                    .child(faint(t, (*name).to_owned()).px(2.0))
                    .child(grid(width, 140.0, usize::MAX, cards.collect()))
            };
            let collection = Row {
                el: open.then(cards),
                fold: Some(Fold::MoreThemes),
                ..item(name.to_string(), "", el())
            };
            // Each theme is found by name and opens at its collection.
            let at = row_key("more-themes", name);
            let themes: Vec<Row> = themes
                .iter()
                .map(|theme| Row {
                    fold: Some(Fold::MoreThemes),
                    ..found_at(format!("{name} {}", theme.label), at.clone())
                })
                .collect();
            std::iter::once(collection).chain(themes)
        });
    rows.extend(collections);
    let section = Section::open(
        "more-themes",
        "More Themes",
        "appearance theme custom tokyo night catppuccin omarchy",
        rows,
    );
    let problems = &s.theme_library.problems;
    let unread = &s.settings_edit_problem;
    if !open && problems.is_empty() && unread.is_none() {
        return section;
    }
    let mut note = col().w_full().gap(4.0).child(
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(
                col().grow(1.0).min_w(0.0).px(2.0).child(
                    faint(
                        t,
                        "Add your own as custom_themes in settings.json. They show up here \
                             when you save it.",
                    )
                    .w_full(),
                ),
            )
            .child(button(
                t,
                "open-settings-folder",
                "Open Folder",
                Some(&icons::FOLDER_OPEN),
                Variant::Secondary,
                s.settings_path
                    .as_ref()
                    .map(|_| Message::OpenSettingsFolder),
            )),
    );
    for problem in problems {
        note = note.child(error_text(t, format!("Skipped {problem}")));
    }
    if let Some(problem) = unread {
        note = note.child(error_text(t, problem.clone()));
    }
    section.note(note)
}

fn extra_card(s: &App, t: &Theme, theme: &crate::themes::Extra) -> El {
    let mut swatches = row().gap(8.0);
    for dark in [false, true] {
        if let Some(colors) = theme.colors(dark) {
            swatches = swatches.child(extra_orb(&s.appearance, t, theme, colors, dark));
        }
    }
    theme_cell()
        .key(format!("extra-{}", theme.id))
        .padding(10.0)
        .radius(radius::CARD)
        .fill(t.surface)
        .border(1.0, t.hairline)
        .child(
            row().w_full().gap(10.0).center_y().child(swatches).child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(
                        text(theme.label.clone())
                            .font(ty::BODY_STRONG)
                            .color(t.text)
                            .truncate_fade(),
                    )
                    .child(faint(
                        t,
                        match (theme.light.is_some(), theme.dark.is_some()) {
                            (true, true) => "Light and dark",
                            (true, false) => "Light",
                            _ => "Dark",
                        },
                    )),
            ),
        )
}

/// Pressing a swatch uses that theme for its mode. On a fixed scheme it also switches to that
/// mode, so the choice shows at once; System keeps following the computer.
fn extra_orb(
    current: &Appearance,
    t: &Theme,
    theme: &crate::themes::Extra,
    colors: &crate::themes::Colors,
    dark: bool,
) -> El {
    const SIZE: f32 = 30.0;
    let palette = Theme::extra(colors, dark);
    let selected = current.extra_theme(dark) == Some(theme.id.as_str());
    let mode = if dark { "dark" } else { "light" };
    let help = format!("Use {} in {mode} mode", theme.label);
    let mut next = current.clone();
    if dark {
        next.dark_theme_id = Some(theme.id.clone());
    } else {
        next.light_theme_id = Some(theme.id.clone());
    }
    if next.scheme != ColorScheme::System {
        next.scheme = if dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
    }
    let mut orb = el()
        .key(format!("{}-{mode}", theme.id))
        .role("radio")
        .label(help.clone())
        .help(help)
        .checked(selected)
        .size(SIZE, SIZE)
        .radius(SIZE / 2.0)
        .fill(palette.surface)
        .radial_gradient(
            [0.62, 0.32],
            SIZE * 0.78,
            [
                (0.0, palette.accent),
                (0.45, palette.accent.alpha(0.55)),
                (1.0, palette.accent.alpha(0.0)),
            ],
        )
        .border(1.0, palette.hairline)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.08))
        .press(t.wash(0.14))
        .focus_ring(2.0, 3.0, t.accent.alpha(0.7))
        .motion(motion::QUICK)
        .on_press(send(Message::Appearance(next)));
    if selected {
        orb = orb.outline(2.0, 3.0, t.accent);
    }
    orb
}

fn scheme_card(t: &Theme, current: &Appearance, scheme: ColorScheme) -> El {
    let selected = current.scheme == scheme;
    let light = Theme::new(current.light_theme, false);
    let dark = Theme::new(current.dark_theme, true);
    let preview = match scheme {
        ColorScheme::Light => mini_window(&light),
        ColorScheme::Dark => mini_window(&dark),
        ColorScheme::System => row()
            .w_full()
            .h_full()
            .child(mini_window(&light).w_frac(0.5))
            .child(mini_window(&dark).w_frac(0.5)),
    };
    let mut card = col()
        .key(format!("scheme-{}", scheme.title()))
        .role("radio")
        .label(scheme.title())
        .checked(selected)
        .w_full()
        .padding(8.0)
        .gap(8.0)
        .radius(radius::CARD)
        .fill(t.surface)
        .border(1.0, if selected { t.accent } else { t.hairline })
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.04))
        .press(t.wash(0.08))
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .motion(motion::QUICK)
        .on_press(send(Message::Appearance(Appearance {
            scheme,
            ..current.clone()
        })))
        .child(
            el().w_full()
                .h(76.0)
                .radius(radius::CONTROL)
                .clip_rounded(radius::CONTROL)
                .border(1.0, t.hairline)
                .child(preview)
                .a11y_hidden(),
        )
        .child(
            text(scheme.title())
                .font(if selected { ty::BODY_STRONG } else { ty::BODY })
                .color(if selected { t.text } else { t.muted })
                .self_center(),
        );
    if selected {
        card = card.outline(1.0, 0.0, t.accent);
    }
    card
}

/// A window in miniature, painted with `p`: sidebar, a heading and two lines, and a composer.
fn mini_window(p: &Theme) -> El {
    let line = |share: f32, c: Color| el().w_frac(share).h(5.0).radius(2.5).fill(c);
    let sidebar = col()
        .w_frac(0.26)
        .h_full()
        .padding(7.0)
        .gap(5.0)
        .fill(p.chrome)
        .child(el().w_full().h(7.0).radius(3.5).fill(p.raised))
        .child(el().w_full().h(5.0).radius(2.5).fill(p.accent.alpha(0.35)))
        .child(el().w_full().h(5.0).radius(2.5).fill(p.wash(0.08)))
        .child(el().w_frac(0.7).h(5.0).radius(2.5).fill(p.wash(0.08)));
    let main = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .padding(8.0)
        .gap(5.0)
        .fill(p.canvas)
        .child(line(0.4, p.wash(0.16)))
        .child(line(0.6, p.wash(0.08)))
        .child(line(0.3, p.wash(0.08)))
        .child(el().grow(1.0))
        .child(
            row()
                .w_full()
                .h(14.0)
                .px(4.0)
                .radius(7.0)
                .fill(p.surface)
                .border(1.0, p.hairline)
                .center_y()
                .child(el().grow(1.0))
                .child(el().size(7.0, 7.0).radius(3.5).fill(p.accent)),
        );
    row()
        .h_full()
        .grow(1.0)
        .w_full()
        .fill(p.canvas)
        .child(sidebar)
        .child(el().w(1.0).h_full().fill(p.hairline))
        .child(main)
}

/// One cell of the grid of bundled collections: three to a row, two or one as the window
/// narrows.
fn theme_cell() -> El {
    col()
        .w_full()
        .padding(size::CARD_PAD)
        .border(1.0, Color::TRANSPARENT)
}

/// One of the five built-in themes: all in one row while there is room.
fn swatch_cell() -> El {
    col()
        .w_full()
        .px(8.0)
        .py(12.0)
        .border(1.0, Color::TRANSPARENT)
}

fn theme_card(t: &Theme, current: &Appearance, name: ThemeName) -> El {
    swatch_cell()
        .key(format!("theme-{}", name.title()))
        .gap(10.0)
        .items_center()
        .radius(radius::CARD)
        .fill(t.surface)
        .border(1.0, t.hairline)
        .child(
            row()
                .gap(14.0)
                .py(3.0)
                .child(orb(t, current, name, false))
                .child(orb(t, current, name, true)),
        )
        .child(text(name.title()).font(ty::BODY).color(t.text))
}

/// A swatch of `name`'s light or dark palette. Pressing it uses that theme for that mode.
fn orb(t: &Theme, current: &Appearance, name: ThemeName, dark: bool) -> El {
    const SIZE: f32 = 36.0;
    let p = Theme::new(name, dark);
    let selected = current.extra_theme(dark).is_none() && current.theme(dark) == name;
    let mode = if dark { "dark" } else { "light" };
    let help = format!("Use {} in {mode} mode", name.title());
    let next = if dark {
        Appearance {
            dark_theme: name,
            dark_theme_id: None,
            ..current.clone()
        }
    } else {
        Appearance {
            light_theme: name,
            light_theme_id: None,
            ..current.clone()
        }
    };
    let mut e = el()
        .key(format!("{}-{mode}", name.title()))
        .role("radio")
        .label(help.clone())
        .help(help)
        .checked(selected)
        .size(SIZE, SIZE)
        .radius(SIZE / 2.0)
        .fill(p.surface)
        .radial_gradient(
            [0.62, 0.32],
            SIZE * 0.78,
            [
                (0.0, p.accent),
                (0.45, p.accent.alpha(0.55)),
                (1.0, p.accent.alpha(0.0)),
            ],
        )
        .border(1.0, p.hairline)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.08))
        .press(t.wash(0.14))
        .focus_ring(2.0, 3.0, t.accent.alpha(0.7))
        .motion(motion::QUICK)
        .on_press(send(Message::Appearance(next)));
    if selected {
        e = e.outline(2.0, 3.0, t.accent).child(
            el().key("badge")
                .absolute(SIZE - 12.0, SIZE - 12.0)
                .size(16.0, 16.0)
                .radius(8.0)
                .center()
                .fill(t.surface)
                .border(1.0, t.hairline)
                .child(
                    icon(if dark { &icons::MOON } else { &icons::SUN }, 10.0)
                        .color(t.text)
                        .a11y_hidden(),
                )
                .a11y_hidden(),
        );
    }
    e
}

/// Cards in as many equal columns as `width` holds at `least` points each, but no more than
/// `most`. A short last row keeps the columns' width.
fn grid(width: f32, least: f32, most: usize, cards: Vec<El>) -> El {
    const GAP: f32 = 12.0;
    let columns = (((width + GAP) / (least + GAP)) as usize).clamp(1, most);
    let mut rows = col().w_full().gap(GAP);
    let mut cards = cards.into_iter().peekable();
    while cards.peek().is_some() {
        let mut line = row().w_full().gap(GAP);
        for _ in 0..columns {
            let cell = el().grow(1.0).w(0.0).min_w(0.0);
            line = line.child(match cards.next() {
                Some(card) => cell.child(card),
                None => cell.a11y_hidden(),
            });
        }
        rows = rows.child(line);
    }
    rows
}
