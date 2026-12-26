//! Settings > Whisper: the lists and their keys, the reply key, and the dialogs that edit a list
//! and import TeamSpeak's. What happens to whispers to you is on Settings > Sound.

use rune::{Color, El, Icon, col, el, icon, row, text};
use rune_kit::{Checkbox, Kit};

use super::super::theme::{Theme, radius, size, ty};
use super::super::widgets::{
    Variant, button, dialog_body, error_text, faint, field, form_row, group_note, icon_button,
    muted, picker, scroll_group,
};
use super::super::{dispatch, icons, take_buttons};
use super::{Row, Section, badge, found_at, item, key_well, shortcut_row, switch_to, title_key};
use crate::whisper::{Entry, GroupKind, Key, List, MOST_TARGETS, Scope, Whom, readable_path};
use crate::whisper_app::{Candidate, EDITOR, Msg, Offer, numbered_group};
use crate::{App, Message, ServerSession, keyboard, shortcuts};

fn send(msg: Msg) -> Message {
    Message::Whisper(msg)
}

pub(in crate::ui) fn list_icon(list: &List) -> &'static Icon {
    match &list.to {
        Whom::Group(_) => &icons::SHIELD,
        Whom::Listed(entries)
            if !entries.is_empty()
                && entries
                    .iter()
                    .all(|entry| matches!(entry, Entry::Channel { .. })) =>
        {
            &icons::HASH
        }
        Whom::Listed(_) => &icons::USERS,
    }
}

/// A list's kind in the whisper colour, as the page and dialogs show it.
pub(in crate::ui) fn tile(t: &Theme, glyph: &'static Icon, side: f32) -> El {
    el().size(side, side)
        .radius(radius::CONTROL)
        .center()
        .fill(t.private.alpha(if t.dark { 0.22 } else { 0.12 }))
        .child(icon(glyph, side * 0.5).color(t.private).a11y_hidden())
        .a11y_hidden()
}

/// Whom a list whispers to, and on which server.
fn reach(s: &App, list: &List) -> String {
    let whom = s.whisper_summary(list);
    // Without a group it isn't for any server either.
    if numbered_group(list) == Some(0) {
        return whom;
    }
    format!("{whom} · {}", s.whisper_server_name(&list.server))
}

fn list_row(s: &App, t: &Theme, index: usize, list: &List) -> Row {
    let detail = reach(s, list);
    let taken = s
        .shortcut_taken(shortcuts::Binding::Whisper(Key::List(index)))
        .then(|| faint(t, "In use by another app").color(t.fair).px(2.0));
    let shortcut = col()
        .w(150.0)
        .gap(2.0)
        .child(key_well(t, &list.key))
        .children(taken);
    let e = row()
        .key(format!("whisper-list-{index}"))
        .w_full()
        .min_h(52.0)
        .px(size::CARD_PAD)
        .py(8.0)
        .gap(12.0)
        .center_y()
        .child(tile(t, list_icon(list), 28.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text(list.name.clone())
                                .font(ty::BODY)
                                .color(t.text)
                                .truncate_fade()
                                .min_w(0.0),
                        )
                        .children(list.toggle.then(|| badge(t, "Toggle"))),
                )
                .child(
                    text(detail)
                        .font(ty::CAPTION)
                        .color(t.faint)
                        .truncate_fade(),
                ),
        )
        .children(shortcuts::supported().then_some(shortcut))
        .child(icon_button(
            t,
            &format!("edit-whisper-{index}"),
            &icons::PENCIL,
            format!("Edit {}", list.name),
            Variant::Secondary,
            Some(send(Msg::Edit(index))),
        ));
    item(
        list.name.clone(),
        format!("whisper list {}", list.summary()),
        e,
    )
}

/// What the icon is called, also by search.
const IMPORT: &str = "Import from TeamSpeak";

pub(super) fn sections(s: &App, t: &Theme, k: &Kit) -> Vec<Section> {
    let import = (!s.whisper_reading).then(|| send(Msg::ImportOpen));
    let import_label = |idle| {
        if s.whisper_reading {
            "Reading…"
        } else {
            idle
        }
    };
    let mut rows: Vec<Row> = s
        .whisper
        .lists
        .iter()
        .enumerate()
        .map(|(index, list)| list_row(s, t, index, list))
        .collect();
    if rows.is_empty() {
        rows.push(item(
            "",
            "",
            row()
                .key("whisper-empty")
                .w_full()
                .px(size::CARD_PAD)
                .py(14.0)
                .gap(12.0)
                .center_y()
                .child(tile(t, &icons::WHISPER, 28.0))
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(text("No whisper lists yet").font(ty::BODY).color(t.text))
                        .child(faint(
                            t,
                            "Talk to chosen people and channels, wherever they are.",
                        )),
                )
                .child(
                    button(
                        t,
                        "import-whisper-first",
                        import_label("Import From TeamSpeak…"),
                        None,
                        Variant::Secondary,
                        import.clone(),
                    )
                    .help("The lists in its settings here, or a .whisperlist file TeamSpeak 3 exported"),
                )
                .child(button(
                    t,
                    "new-whisper-first",
                    "New List",
                    None,
                    Variant::Primary,
                    Some(send(Msg::New)),
                )),
        ));
    }
    rows.push(found_at("New list", title_key("whisper-lists")));
    rows.push(found_at(IMPORT, title_key("whisper-lists")));
    let mut lists = Section::boxed(
        "whisper-lists",
        "Whisper Lists",
        "whisper lists push to whisper talk to people channels groups new add import teamspeak ts3 whisperlist",
        rows,
    )
    .note(group_note(
        t,
        if shortcuts::supported() {
            "Hold a list's shortcut to talk only to the people and channels on it. While you whisper, nobody else hears you, on any server."
        } else {
            "Lists need global shortcuts, which don't work here. You can still whisper from the menu on a person or a channel."
        },
    ));
    // Without a list, the row that says so has both as buttons.
    if !s.whisper.lists.is_empty() {
        lists = lists.action(
            row()
                .gap(2.0)
                .child(icon_button(
                    t,
                    "import-whisper",
                    &icons::DOWNLOAD,
                    import_label(IMPORT),
                    Variant::Ghost,
                    import,
                ))
                .child(icon_button(
                    t,
                    "new-whisper",
                    &icons::PLUS,
                    "New list",
                    Variant::Ghost,
                    Some(send(Msg::New)),
                )),
        );
    }
    let reply = Section::boxed(
        "whisper-reply",
        "Reply",
        "whisper reply back answer",
        vec![item(
            "Whisper back",
            "whisper reply back answer last",
            shortcut_row(
                s,
                t,
                k,
                shortcuts::Binding::Whisper(Key::Reply),
                "Whisper back",
                Some("Held. Talks to whoever whispered to you last."),
            ),
        )],
    );
    let mut sections = vec![lists];
    if shortcuts::supported() {
        sections.push(reply);
    }
    sections
}

/// Settings > Sound: what happens to whispers to you, whether you whisper yourself or not.
pub(super) fn to_you(s: &App, t: &Theme, k: &Kit) -> Section {
    let accept = s.whisper.accept;
    let duck = s.whisper.duck;
    Section::boxed(
        "whispers",
        "Whispers to You",
        "whisper receive incoming hear",
        vec![
            item(
                "Accept whispers",
                "accept allow block incoming whispers",
                form_row(
                    t,
                    "Accept whispers",
                    Some("Off: whispers to you are dropped, with no sound."),
                    switch_to(
                        "whisper-accept",
                        "Accept whispers",
                        accept,
                        true,
                        k,
                        send(Msg::Accept(!accept)),
                    ),
                ),
            ),
            item(
                "Quieter channel while someone whispers",
                "duck lower quieter volume whisper",
                form_row(
                    t,
                    "Quieter channel while someone whispers",
                    Some("Everyone else plays at half volume until the whisper ends."),
                    switch_to(
                        "whisper-duck",
                        "Quieter channel while someone whispers",
                        duck,
                        accept,
                        k,
                        send(Msg::Duck(!duck)),
                    ),
                ),
            ),
        ],
    )
}

/// The page's own column takes dropped `.whisperlist` files.
pub(super) fn drop_zone(page: El) -> El {
    page.accepts_extensions(&["whisperlist"])
        .on_drop_files(|s: &mut App, files, tx| {
            dispatch(s, tx, send(Msg::ImportFiles(files.to_vec())));
        })
}

fn labelled_field(t: &Theme, label: &str, field: El) -> El {
    col()
        .w_full()
        .gap(6.0)
        .child(text(label.to_owned()).font(ty::BODY).color(t.text))
        .child(field)
}

/// What a picker calls these servers. It goes by the names, so no two are the same.
fn server_names(s: &App, servers: &[String]) -> Vec<String> {
    let names: Vec<String> = servers
        .iter()
        .map(|address| s.whisper_server_name(address))
        .collect();
    let same = |name: &String| names.iter().filter(|other| *other == name).count();
    let called = |(name, address): (&String, &String)| match same(name) {
        1 => name.clone(),
        _ => format!("{name} ({address})"),
    };
    names.iter().zip(servers).map(called).collect()
}

/// One person or channel on the list being edited, as its server has them; `server` is `None`
/// while you aren't connected to it.
fn entry_row(
    t: &Theme,
    k: &Kit,
    server: Option<(&ServerSession, &Offer)>,
    index: usize,
    entry: &Entry,
) -> El {
    let (glyph, detail, here) = match entry {
        Entry::Client { uid, .. } => {
            let place = server.map(|(server, _)| {
                let mut channels = server.state.channels.iter();
                let place = channels.find(|channel| channel.members.iter().any(|m| m.uid == *uid));
                place.map(|channel| channel.title())
            });
            let detail = match (place, server) {
                (Some(Some(channel)), _) => format!("In {channel}"),
                (_, Some((server, _))) => format!("Not on {} right now", server.title()),
                (_, None) => "Person".into(),
            };
            (&icons::USER, detail, place.map(|place| place.is_some()))
        }
        Entry::Channel { path, .. } => {
            let here = server.map(|(_, offer)| offer.channels.contains(path));
            let parent = path
                .rsplit_once('/')
                .map(|(parent, _)| readable_path(parent));
            let detail = match (server, parent) {
                (Some((server, _)), _) if here == Some(false) => {
                    format!("Not on {}", server.title())
                }
                (_, Some(parent)) => format!("Channel in {parent}"),
                (_, None) => "Channel".to_owned(),
            };
            (&icons::HASH, detail, here)
        }
    };
    let mut e = row()
        .key(format!("whisper-entry-{index}"))
        .w_full()
        .min_h(44.0)
        .px(12.0)
        .py(4.0)
        .gap(10.0)
        .center_y()
        .child(icon(glyph, 16.0).color(t.muted).a11y_hidden())
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(entry.title().to_owned())
                        .font(ty::BODY)
                        .color(if here == Some(false) { t.muted } else { t.text })
                        .truncate_fade(),
                )
                .child(
                    text(detail)
                        .font(ty::CAPTION)
                        .color(t.faint)
                        .truncate_fade(),
                ),
        );
    if let Entry::Channel { subchannels, .. } = entry {
        let on = *subchannels;
        e = e.child(
            Checkbox::new(on)
                .label("Subchannels")
                .on_toggle_tx(move |s: &mut App, tx| {
                    dispatch(s, tx, send(Msg::Subchannels(index, !on)));
                })
                .build(k)
                .key(format!("whisper-subchannels-{index}")),
        );
    }
    e.child(icon_button(
        t,
        &format!("whisper-remove-{index}"),
        &icons::X,
        format!("Remove {}", entry.title()),
        Variant::Ghost,
        Some(send(Msg::Remove(index))),
    ))
}

/// The list editor's width, and that of two pickers side by side in it.
const DIALOG: f32 = 600.0;
const HALF: f32 = (DIALOG - 2.0 * 16.0 - 8.0) / 2.0;

fn editor_dialog(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some(editor) = &s.whisper_editor else {
        return;
    };
    let list = &editor.list;
    let session = s.whisper_server(list).and_then(|id| s.session(id));
    let offer = s.whisper_offer(list);
    let servers = s.whisper_servers(list);
    let names = server_names(s, &servers);
    let own = list.server.trim();
    let server = servers.iter().position(|at| at.eq_ignore_ascii_case(own));
    let server = server.map(|at| names[at].clone());
    // To add to the list, or to choose a group, its server has to say what it has.
    let connect = |why: &str| {
        let server = match own {
            "" => "a server".to_owned(),
            address => s.whisper_server_name(address),
        };
        faint(t, format!("Connect to {server} to {why}."))
    };
    let mut menus = Vec::new();
    let top = row()
        .w_full()
        .gap(12.0)
        .child(el().grow(1.0).min_w(0.0).child(labelled_field(
            t,
            "Name",
            field(
                k,
                &s.ui.whisper_name,
                |s| &mut s.ui.whisper_name,
                "Raid leads, Officers…",
                Some(|value| Message::Whisper(Msg::Name(value))),
                Some(send(Msg::Save)),
            ),
        )))
        .child(el().w(200.0).child(labelled_field(
            t,
            "Server",
            picker(
                k,
                s,
                "whisper-server",
                names,
                server.as_deref(),
                "Choose a server…",
                true,
                200.0,
                move |index| send(Msg::Server(servers[index].clone())),
                &mut menus,
            ),
        )));
    let mut body = dialog_body().child(top);
    if shortcuts::supported() {
        let toggle = list.toggle;
        body = body.child(
            col()
                .w_full()
                .pb(8.0)
                .radius(radius::CARD)
                .border(1.0, t.hairline)
                .child(shortcut_row(
                    s,
                    t,
                    k,
                    shortcuts::Binding::Whisper(Key::List(EDITOR)),
                    "Shortcut",
                    None,
                ))
                .child(
                    row().w_full().px(size::CARD_PAD).child(
                        Checkbox::new(toggle)
                            .label("Press once to start, again to stop")
                            .on_toggle_tx(move |s: &mut App, tx| {
                                dispatch(s, tx, send(Msg::Toggle(!toggle)));
                            })
                            .build(k)
                            .key("whisper-toggle"),
                    ),
                ),
        );
    }
    let group = match &list.to {
        Whom::Group(group) => Some(*group),
        Whom::Listed(_) => None,
    };
    let mut kinds = vec!["People and channels".to_owned()];
    kinds.extend(GroupKind::ALL.iter().map(|kind| kind.title().to_owned()));
    let kind_name = group.map_or("People and channels", |group| group.kind.title());
    let to = labelled_field(
        t,
        "Whisper to",
        picker(
            k,
            s,
            "whisper-kind",
            kinds,
            Some(kind_name),
            "People and channels",
            true,
            HALF,
            |index| {
                send(Msg::GroupKind(
                    index
                        .checked_sub(1)
                        .and_then(|at| GroupKind::ALL.get(at).copied()),
                ))
            },
            &mut menus,
        ),
    );
    body = body.child(to.help(if group.is_some() {
        "The server works out who is in it while you speak"
    } else {
        "People are kept by identity, so they're found again after they reconnect"
    }));
    match (&list.to, group) {
        (Whom::Listed(entries), _) => {
            let server = session.zip(offer.as_ref());
            let rows = entries.iter().enumerate();
            let rows = rows.map(|(index, entry)| entry_row(t, k, server, index, entry));
            let empty = entries.is_empty().then(|| {
                el().w_full()
                    .px(size::CARD_PAD)
                    .py(14.0)
                    .child(muted(t, "Nobody yet. Add people and channels below."))
            });
            let rows = empty.into_iter().chain(rows);
            body = body.child(scroll_group(t, k, "whisper-entries", rows));
            if entries.len() > MOST_TARGETS {
                body = body.child(
                    faint(
                        t,
                        format!("A whisper reaches {MOST_TARGETS} people and channels at most, so the last ones here are left out."),
                    )
                    .color(t.fair),
                );
            }
            match offer {
                Some(offer) => {
                    let Offer {
                        people, channels, ..
                    } = offer;
                    body = body.child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .child(el().grow(1.0).child(picker(
                                k,
                                s,
                                "whisper-add-person",
                                people.iter().map(|(_, name)| name.clone()).collect(),
                                None,
                                "Add a person…",
                                true,
                                HALF,
                                move |index| {
                                    let (uid, name) = people[index].clone();
                                    send(Msg::AddPerson { uid, name })
                                },
                                &mut menus,
                            )))
                            .child(el().grow(1.0).child(picker(
                                k,
                                s,
                                "whisper-add-channel",
                                channels.iter().map(|path| readable_path(path)).collect(),
                                None,
                                "Add a channel…",
                                true,
                                HALF,
                                move |index| send(Msg::AddChannel(channels[index].clone())),
                                &mut menus,
                            ))),
                    );
                }
                None => {
                    body = body.child(connect("add its people and channels"));
                }
            }
        }
        (Whom::Group(_), Some(group)) => {
            let mut controls = row().w_full().gap(8.0);
            if group.kind.has_id() {
                let groups = offer.as_ref().map_or(&[][..], |o| o.groups(group.kind));
                let named = groups.iter().find(|(id, _)| *id == group.id);
                let current = match (named, group.id) {
                    (Some((_, name)), _) => Some(name.clone()),
                    (None, 0) => None,
                    (None, id) => Some(format!("Group {id}")),
                };
                let ids: Vec<u64> = groups.iter().map(|(id, _)| *id).collect();
                let from = offer.as_ref().map(|offer| offer.server.clone());
                let from = from.unwrap_or_default();
                controls = controls.child(el().grow(1.0).child(picker(
                    k,
                    s,
                    "whisper-group",
                    groups.iter().map(|(_, name)| name.clone()).collect(),
                    current.as_deref(),
                    "Choose a group…",
                    true,
                    HALF,
                    move |index| {
                        send(Msg::GroupId {
                            server: from.clone(),
                            id: ids[index],
                        })
                    },
                    &mut menus,
                )));
            }
            controls = controls.child(
                el().grow(1.0).child(picker(
                    k,
                    s,
                    "whisper-scope",
                    Scope::ALL
                        .iter()
                        .map(|scope| scope.title().to_owned())
                        .collect(),
                    Some(group.scope.title()),
                    "Everywhere",
                    true,
                    HALF,
                    |index| send(Msg::Scope(index)),
                    &mut menus,
                )),
            );
            body = body.child(controls);
            if group.kind.has_id() && offer.is_none() {
                body = body.child(connect("choose one of its groups"));
            }
        }
        _ => {}
    }
    if let Some(error) = &editor.error {
        body = body.child(error_text(t, error.clone()));
    }
    let mut buttons = row().w_full().gap(size::GAP).center_y().pt(4.0);
    if editor.index.is_some() {
        buttons = buttons.child(button(
            t,
            "delete-whisper",
            if editor.remove_armed {
                "Press Again to Delete"
            } else {
                "Delete List"
            },
            Some(&icons::TRASH),
            Variant::Danger,
            Some(send(Msg::Delete)),
        ));
    }
    buttons = buttons
        .child(el().grow(1.0))
        .child(button(
            t,
            "cancel-whisper",
            "Cancel",
            None,
            Variant::Secondary,
            Some(send(Msg::Cancel)),
        ))
        .child(
            button(
                t,
                "save-whisper",
                "Save",
                None,
                Variant::Primary,
                Some(send(Msg::Save)),
            )
            .default_button(),
        );
    rune_kit::Dialog::new(
        "whisper-editor",
        if editor.index.is_some() {
            "Edit Whisper List"
        } else {
            "New Whisper List"
        },
    )
    .open(true)
    .fit()
    .layer_margin(size::HEADER)
    .width(DIALOG)
    .on_close(|s: &mut App| {
        let _ = s.update(Message::Whisper(Msg::Cancel));
        s.sync_fields();
    })
    .child(take_buttons(s, body.child(buttons)))
    .build(k, layer);
    layer.extend(menus);
}

fn import_dialog(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some(import) = &s.whisper_import else {
        return;
    };
    let mut body = dialog_body();
    if import.found.is_empty() {
        body = body.child(muted(
            t,
            "No lists found. Choose a .whisperlist file TeamSpeak 3 exported (Tools › Whisper Lists › Export), or drop one on this window.",
        ));
    } else {
        let rows = 0..import.found.len();
        let rows = rows.map(|index| candidate_row(s, t, k, &import.found, index));
        body = body.child(scroll_group(t, k, "whisper-import-list", rows));
    }
    if let Some(error) = &import.error {
        body = body.child(error_text(t, error.clone()));
    }
    let picked = import
        .found
        .iter()
        .filter(|candidate| candidate.picked)
        .count();
    let choose = |look| {
        button(
            t,
            "whisper-import-file",
            "Choose File…",
            Some(&icons::FOLDER_OPEN),
            look,
            Some(send(Msg::ImportChoose)),
        )
    };
    let cancel = button(
        t,
        "whisper-import-cancel",
        "Cancel",
        None,
        Variant::Secondary,
        Some(send(Msg::ImportCancel)),
    );
    let mut buttons = row().w_full().gap(size::GAP).center_y().pt(4.0);
    let mut dialog = rune_kit::Dialog::new("whisper-import", "Import Whisper Lists");
    if import.found.is_empty() {
        buttons = buttons
            .child(el().grow(1.0))
            .child(cancel)
            .child(choose(Variant::Primary).default_button());
    } else {
        let import = button(
            t,
            "whisper-import-confirm",
            match picked {
                0 => "Import".to_owned(),
                1 => "Import 1 List".to_owned(),
                n => format!("Import {n} Lists"),
            },
            None,
            Variant::Primary,
            (picked > 0).then(|| send(Msg::ImportConfirm)),
        );
        buttons = buttons
            .child(choose(Variant::Secondary))
            .child(el().grow(1.0))
            .child(cancel)
            .child(import.default_button());
        dialog =
            dialog.description("Nothing in TeamSpeak is changed. Pick the lists to bring over.");
    }
    dialog
        .open(true)
        .fit()
        .layer_margin(size::HEADER)
        .width(640.0)
        .on_close(|s: &mut App| {
            let _ = s.update(Message::Whisper(Msg::ImportCancel));
        })
        .child(
            body.accepts_extensions(&["whisperlist"])
                .on_drop_files(|s: &mut App, files, tx| {
                    dispatch(s, tx, send(Msg::ImportFiles(files.to_vec())));
                })
                .child(buttons),
        )
        .build(k, layer);
}

/// One of the lists found, as it will be here.
fn candidate_row(s: &App, t: &Theme, k: &Kit, all: &[Candidate], index: usize) -> El {
    let candidate = &all[index];
    let list = &s.imported(&candidate.found);
    let mut detail = vec![reach(s, list)];
    if !list.key.is_empty() {
        detail.push(keyboard::label(&list.key));
    }
    let note = import_note(s, all, index);
    let picked = candidate.picked;
    row()
        .key(format!("whisper-import-{index}"))
        .w_full()
        .min_h(52.0)
        .px(size::CARD_PAD)
        .py(8.0)
        .gap(12.0)
        .center_y()
        .child(
            Checkbox::new(picked)
                .label(format!("Import {}", list.name))
                .hide_label()
                .on_toggle_tx(move |s: &mut App, tx| {
                    dispatch(s, tx, send(Msg::ImportPick(index, !picked)));
                })
                .build(k)
                .key(format!("whisper-import-pick-{index}")),
        )
        .child(tile(t, list_icon(list), 28.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(list.name.clone())
                        .font(ty::BODY)
                        .color(if picked { t.text } else { t.muted })
                        .truncate_fade(),
                )
                .child(
                    text(detail.join(" · "))
                        .font(ty::CAPTION)
                        .color(t.faint)
                        .truncate_fade(),
                ),
        )
        .children(note.map(|note| pill(t, &note, t.fair)))
}

/// What importing one list will do beyond copying it, if anything.
fn import_note(s: &App, found: &[Candidate], index: usize) -> Option<String> {
    let candidate = &found[index];
    let list = &candidate.found.list;
    if s.whisper.lists.iter().any(|saved| saved.id == list.id) {
        return Some("Replaces the one you have".into());
    }
    if candidate.found.unmapped_key.is_some() {
        return Some("Its shortcut can't be carried over".into());
    }
    if !list.key.is_empty() {
        let mut next = s.whisper.clone();
        // The ones above it come first, and keep their shortcuts.
        let above = found[..index].iter().filter(|other| other.picked);
        next.lists
            .extend(above.map(|other| other.found.list.clone()));
        let before = s.keybinds.parse_with(&next).is_ok();
        next.lists.push(list.clone());
        if before && s.keybinds.parse_with(&next).is_err() {
            return Some(format!(
                "{} is taken here, so no shortcut",
                keyboard::in_words(&list.key)
            ));
        }
    }
    None
}

fn pill(t: &Theme, label: &str, color: Color) -> El {
    el().px(8.0)
        .py(2.0)
        .radius(radius::PILL)
        .fill(color.alpha(if t.dark { 0.16 } else { 0.12 }))
        .child(text(label.to_owned()).font(ty::CAPTION).color(color))
}

pub(super) fn dialogs(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    editor_dialog(s, t, k, layer);
    import_dialog(s, t, k, layer);
}
