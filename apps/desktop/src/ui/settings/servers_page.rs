//! Settings > Servers, and the Add and Edit Server dialog, which opens over whatever is on
//! screen.
//!
//! Adding a server asks for its address and nothing else: it says itself what it is called, and
//! asks for a password if it has one. The rest waits under More Options. Editing one shows
//! everything there is to it, the server first and you on it after that.

use rune::{El, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Select, SelectOption, Switch};

use super::super::theme::{Theme, radius, size, ty};
use super::super::widgets::{
    Variant, button, divider, error_text, faint, field, icon_button, select_field,
};
use super::super::{dispatch, home, icons, modals, rail};
use super::profile_page::identity_note;
use super::{Action, Row, Section, bookmarks, found_at, item, title_key};
use crate::onboarding::address_key;
use crate::{App, Message, ServerEditor, identities, settings};

/// The list of identities in the dialog, by what the app knows it is open by.
pub const IDENTITY_LIST: &str = "server-identity";
/// Said wherever an identity is chosen.
const IDENTITY_HELP: &str = "Your groups and permissions on the server belong to it.";
/// What the switch in the dialog is called, and what a server's row says of it.
const AUTO_CONNECT: &str = "Connect when Flexspeak opens";

/// The saved servers, one row each. The list saves as it changes.
pub(super) fn section(s: &App, t: &Theme) -> Section {
    let servers = s.servers.iter().enumerate();
    let mut rows: Vec<Row> = servers
        .map(|(index, server)| server_row(s, t, index, server))
        .collect();
    rows.push(found_at("Add server", title_key("servers")));
    let import = bookmarks::import_button(s, t, "import-servers");
    if import.is_some() {
        rows.push(found_at(bookmarks::IMPORT, title_key("servers")));
    }
    let section = Section::boxed(
        "servers",
        "Saved Servers",
        "servers list bookmarks address hostname",
        rows,
    )
    // Where the saved servers' card has it while you're disconnected.
    .action(Action::Buttons(
        row()
            .gap(size::GAP)
            .children(import)
            .child(add_button(t, "add-server-settings")),
    ));
    match bookmarks::note(s, t) {
        Some(note) => section.note(note),
        None => section,
    }
}

/// The way to a new server, over every list of them.
pub(in crate::ui) fn add_button(t: &Theme, key: &str) -> El {
    button(
        t,
        key,
        "Add Server…",
        Some(&icons::PLUS),
        Variant::Secondary,
        Some(Message::AddServer),
    )
}

fn server_row(s: &App, t: &Theme, index: usize, server: &settings::Server) -> Row {
    let session = s.session_at(&server.address);
    let caption = |words: String| {
        text(words.clone())
            .font(ty::CAPTION)
            .color(t.faint)
            .truncate_fade()
            .help_when_truncated(words)
    };
    let state = session.map(|session| {
        let state = if session.connected && !session.stopping {
            "Connected"
        } else {
            session.progress()
        };
        text(state).font(ty::CAPTION).color(t.accent)
    });
    let names = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    text(server.title().to_owned())
                        .font(ty::BODY_STRONG)
                        .color(t.text)
                        .truncate_fade()
                        .min_w(0.0),
                )
                .children(state),
        )
        .children(server.subtitle().map(caption))
        .children(chosen(s, server).map(caption))
        .children(identity_gone(s, server).then(|| {
            text("Its identity isn't on this computer")
                .font(ty::CAPTION)
                .color(t.fair)
                .truncate_fade()
        }));
    let e = row()
        .key(format!("saved-server-{index}"))
        .w_full()
        .min_h(52.0)
        .px(size::CARD_PAD)
        .py(8.0)
        .gap(size::GAP)
        .center_y()
        .child(home::saved_tile(s, server.title(), &server.address))
        .child(names.ml(4.0))
        // First of the controls, so those of a server you are on, which has none, stand under
        // the others' all the same.
        .children(session.is_none().then(|| {
            button(
                t,
                &format!("connect-server-{index}"),
                "Connect",
                Some(&icons::CONNECT),
                Variant::Secondary,
                Some(Message::Connect(index)),
            )
        }))
        .child(edit_button(t, "edit-server", index, server));
    Row {
        // Two servers can call themselves the same.
        id: Some(server.address.clone()),
        ..item(
            server.title(),
            format!(
                "server {} {} {} edit identity nickname permissions groups rights rank auto \
                 connect autoconnect launch startup password default channel icon picture",
                server.name, server.own_name, server.address
            ),
            e,
        )
    }
}

/// The way to everything about a saved server, in its row here and on the first page.
pub(in crate::ui) fn edit_button(
    t: &Theme,
    key: &str,
    index: usize,
    server: &settings::Server,
) -> El {
    icon_button(
        t,
        &format!("{key}-{index}"),
        &icons::PENCIL,
        format!("Edit {}", server.title()),
        Variant::Ghost,
        Some(Message::EditServer(index)),
    )
}

/// What was chosen for a server that isn't as everywhere: who you are there, where you arrive,
/// and whether it connects by itself.
fn chosen(s: &App, server: &settings::Server) -> Option<String> {
    let mut facts = Vec::new();
    if let Some(nickname) = server.own_nickname() {
        facts.push(format!("As {nickname}"));
    }
    facts.extend(identity_fact(s, server));
    if let Some(channel) = &server.default_channel {
        facts.push(format!("Joins {}", channel.name));
    }
    if server.auto_connect {
        facts.push("Connects when Flexspeak opens".into());
    }
    (!facts.is_empty()).then(|| facts.join(" · "))
}

/// Who you are on a server, once there is more than one you could be. TeamSpeak calls most
/// people's identity "Default", so with one of its own it is said whose that is.
pub(in crate::ui) fn identity_fact(s: &App, server: &settings::Server) -> Option<String> {
    let name = s.identities.name(&server.identity)?;
    if !server.identity.is_empty() {
        return Some(format!("TeamSpeak identity: {name}"));
    }
    (!s.identities.kept.is_empty()).then(|| format!("Identity: {name}"))
}

/// Whether the identity chosen for a server isn't on this computer.
pub(in crate::ui) fn identity_gone(s: &App, server: &settings::Server) -> bool {
    s.identities.name(&server.identity).is_none()
}

/// Which identity to be on a server, with the ways to bring one over in the same list. The open
/// list goes on top of `layer`, so a dialog adds its own part first.
fn identity_list(
    s: &App,
    k: &Kit,
    chosen: &str,
    enabled: bool,
    width: f32,
    layer: &mut Vec<El>,
) -> El {
    const OWN: &str = "own";
    const IMPORT: &str = "import";
    const FILE: &str = "file";
    let kept = &s.identities.kept;
    let mut options = vec![SelectOption::new(OWN, identities::OWN)];
    // "Default", as TeamSpeak calls most people's, would read as Flexspeak's own.
    options.extend(
        kept.iter()
            .zip(identities::names(kept))
            .map(|(kept, name)| SelectOption::new(kept.id.as_str(), format!("TeamSpeak: {name}"))),
    );
    let group = "Bring Over Another";
    if !s.identities.teamspeak.is_empty() {
        options.push(SelectOption::new(IMPORT, "From TeamSpeak").group(group));
    }
    options.push(SelectOption::new(FILE, "From a File…").group(group));
    let current = if chosen.is_empty() { OWN } else { chosen };
    let select = Select::options(IDENTITY_LIST, options)
        .current(Some(current))
        .placeholder("Not on this computer")
        .label("Your identity")
        .max_height(320.0)
        .disabled(!enabled || s.identities.importing)
        .on_choose(|s: &mut App, id: &str, tx: &mut Tx| {
            s.ui.open = None;
            let message = match id {
                OWN => Message::ServerIdentity(String::new()),
                IMPORT => Message::ImportIdentities,
                FILE => Message::PickIdentityFiles,
                id => Message::ServerIdentity(id.to_owned()),
            };
            dispatch(s, tx, message);
        });
    select_field(k, s, IDENTITY_LIST, select, width, layer)
}

const DIALOG: f32 = 460.0;
const PAD: f32 = 16.0;
/// Where the fields start: past the longest of their names.
const LABEL: f32 = 100.0;
const LABEL_GAP: f32 = 12.0;
/// How wide the fields are.
const FIELD: f32 = DIALOG - 2.0 * PAD - LABEL - LABEL_GAP;

/// A field with its name before it.
fn line(t: &Theme, label: &str, control: El) -> El {
    row()
        .w_full()
        .gap(LABEL_GAP)
        .items_start()
        .child(
            row().w(LABEL).h(size::CONTROL).center_y().child(
                text(label.to_owned())
                    .font(ty::BODY)
                    .color(t.muted)
                    .truncate(),
            ),
        )
        .child(col().grow(1.0).min_w(0.0).gap(6.0).child(control))
}

/// The Add or Edit Server dialog, while it is open: over the Settings window, or over whatever
/// else it was opened from.
pub(in crate::ui) fn dialog(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some(editor) = &s.server_editor else {
        return;
    };
    let editing = editor.index;
    let in_use = editing.is_some_and(|index| s.server_in_use(index));
    let mut list = Vec::new();
    let address = line(
        t,
        "Address",
        field(
            k,
            &s.ui.server_address,
            |s| &mut s.ui.server_address,
            if editing.is_some() {
                "Hostname or IP"
            } else {
                "Address or invitation link"
            },
            (!in_use).then_some(Message::ServerAddress as fn(String) -> Message),
            Some(Message::SubmitServer),
        ),
    );
    let mut body = col().w_full().px(PAD).pb(PAD).gap(12.0);
    if editing.is_some() {
        body = body
            .child(name_line(s, t, k, editor))
            .child(address)
            .child(password_line(s, t, k, editor, in_use))
            .child(divider(t))
            .child(nickname_line(s, t, k))
            .child(identity_line(s, t, k, editor, &mut list))
            .child(divider(t))
            .child(auto_connect_line(t, k, editor));
    } else {
        body = body.child(address).children(bookmarks::note(s, t));
        // What an invitation filled in is never out of sight.
        let link = &editor.link;
        let password = editor.more || !editor.password.is_empty() || !link.password.is_empty();
        let nickname = editor.more || !editor.nickname.is_empty() || !link.nickname.is_empty();
        if !editor.more {
            body = body
                .children(password.then(|| password_line(s, t, k, editor, false)))
                .children(nickname.then(|| nickname_line(s, t, k)));
        }
        body = body.child(more_line(t, editor.more));
        if editor.more {
            body = body
                .child(name_line(s, t, k, editor))
                .child(password_line(s, t, k, editor, false))
                .child(nickname_line(s, t, k))
                .child(identity_line(s, t, k, editor, &mut list))
                .child(auto_connect_line(t, k, editor));
        }
    }
    if let Some(error) = &editor.error {
        body = body.child(error_text(t, error.clone()));
    } else if in_use {
        body = body.child(faint(
            t,
            "Disconnect to change the address or password, or to remove the server.",
        ));
    }
    let title = if editing.is_some() {
        "Edit Server"
    } else {
        "Add Server"
    };
    rune_kit::Dialog::new("server-editor", title)
        .open(true)
        .fit()
        .width(DIALOG)
        .on_close(|s: &mut App| {
            let _ = s.update(Message::CancelServer);
            s.sync_fields();
        })
        .child(body.child(buttons(s, t, editor, in_use)))
        .build(k, layer);
    layer.append(&mut list);
}

/// Opens and folds what a new server can do without.
fn more_line(t: &Theme, open: bool) -> El {
    row()
        .key("server-more")
        .role("button")
        .label("More options")
        .expanded(open)
        .h(size::CONTROL)
        .self_start()
        .ml(-6.0)
        .px(6.0)
        .gap(6.0)
        .center_y()
        .radius(radius::CONTROL)
        .focusable(true)
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.05))
        .press(t.wash(0.09))
        .on_press(super::super::send(Message::ServerMore(!open)))
        .child(
            icon(&icons::CHEVRON_RIGHT, 12.0)
                .color(t.muted)
                .rotate(if open {
                    std::f32::consts::FRAC_PI_2
                } else {
                    0.0
                })
                .a11y_hidden(),
        )
        .child(
            text("More options")
                .font(ty::BODY)
                .color(t.muted)
                .a11y_hidden(),
        )
}

/// How the server looks here: its name, led by its picture as in every list.
fn name_line(s: &App, t: &Theme, k: &Kit, editor: &ServerEditor) -> El {
    // What the server calls itself, as long as the address is still that server's.
    let own = editor
        .index
        .and_then(|index| s.servers.get(index))
        .filter(|server| address_key(&server.address) == address_key(&editor.address))
        .map_or("", |server| server.own_name.as_str());
    let picture = editor.picture.as_ref().map(|tile| tile.pixels.clone());
    let picture = picture.or_else(|| s.server_icons.of(&editor.icon, &editor.address));
    let chosen = editor.picture.is_some() || !editor.icon.is_empty();
    let called = [&editor.name, own, &editor.address];
    let called = called.into_iter().find(|name| !name.trim().is_empty());
    let face = match (picture, called) {
        // Nothing is known of it yet, so it has no initials and no color of its own.
        (None, None) => el()
            .size(size::CONTROL, size::CONTROL)
            .center()
            .fill(t.recess)
            .child(icon(&icons::SERVER, 14.0).color(t.muted)),
        (picture, called) => rail::face_of(
            s,
            picture,
            called.unwrap_or_default(),
            &editor.address,
            size::CONTROL,
            ty::SMALL_STRONG,
        ),
    };
    let name = field(
        k,
        &s.ui.server_name,
        |s| &mut s.ui.server_name,
        if own.is_empty() {
            "The server's own name"
        } else {
            own
        },
        Some(Message::ServerName as fn(String) -> Message),
        Some(Message::SubmitServer),
    );
    let mut looks = row()
        .w_full()
        .gap(size::GAP)
        .center_y()
        .child(
            face.key("server-icon")
                .radius(radius::CONTROL)
                .a11y_hidden(),
        )
        .child(name.grow(1.0).min_w(0.0))
        .child(icon_button(
            t,
            "pick-server-icon",
            &icons::IMAGE,
            if editor.reading {
                "Opening the picture…"
            } else {
                "Choose an icon…"
            },
            Variant::Secondary,
            (!editor.reading).then_some(Message::PickServerIcon),
        ));
    if chosen || editor.reading {
        looks = looks.child(icon_button(
            t,
            "clear-server-icon",
            &icons::CLOSE,
            "Back to the usual icon",
            Variant::Ghost,
            Some(Message::ClearServerIcon),
        ));
    }
    let also = settings::also_called(&editor.name, own)
        .map(|own| faint(t, format!("Leave it empty to show “{own}”")));
    line(
        t,
        "Name",
        col().w_full().gap(6.0).child(looks).children(also),
    )
}

fn password_line(s: &App, t: &Theme, k: &Kit, editor: &ServerEditor, in_use: bool) -> El {
    let password = field(
        k,
        &s.ui.server_password,
        |s| &mut s.ui.server_password,
        "Only if it has one",
        (!in_use).then_some(Message::ServerPassword as fn(String) -> Message),
        Some(Message::SubmitServer),
    );
    // There is nothing to remember before one is typed.
    let typed = !editor.password.is_empty() || editor.remember;
    let remember = (crate::secret::AVAILABLE && typed).then(|| {
        modals::remember_password(
            k,
            editor.remember,
            (!in_use).then_some(Message::ServerRemember as fn(bool) -> Message),
            "server-remember",
        )
    });
    line(
        t,
        "Password",
        col().w_full().gap(6.0).child(password).children(remember),
    )
}

/// What you are called there.
fn nickname_line(s: &App, t: &Theme, k: &Kit) -> El {
    let nickname = field(
        k,
        &s.ui.server_nickname,
        |s| &mut s.ui.server_nickname,
        // The one you have there while this is empty.
        s.nickname.trim(),
        Some(Message::ServerNickname as fn(String) -> Message),
        Some(Message::SubmitServer),
    );
    line(t, "Your nickname", nickname)
}

/// What the server knows you by.
fn identity_line(s: &App, t: &Theme, k: &Kit, editor: &ServerEditor, layer: &mut Vec<El>) -> El {
    let changeable = editor
        .index
        .is_none_or(|index| s.identity_changeable(index));
    let identity = col()
        .key("identity-field")
        .w_full()
        .gap(6.0)
        .child(identity_list(
            s,
            k,
            &editor.identity,
            changeable,
            FIELD,
            layer,
        ))
        .child(faint(t, IDENTITY_HELP))
        .children(bring_over(s, t).filter(|_| changeable))
        .children(identity_note(s, t).map(|note| note.key("identities-note")));
    line(t, "Your identity", identity)
}

/// The way to the identity you have in TeamSpeak, in full view until one was brought over. After
/// that the list has it.
fn bring_over(s: &App, t: &Theme) -> Option<El> {
    if s.identities.teamspeak.is_empty() || !s.identities.kept.is_empty() {
        return None;
    }
    let importing = s.identities.importing;
    Some(
        button(
            t,
            "dialog-import-identities",
            if importing {
                "Reading TeamSpeak…"
            } else {
                "Use Mine From TeamSpeak"
            },
            Some(&icons::DOWNLOAD),
            Variant::Secondary,
            (!importing).then_some(Message::ImportIdentities),
        )
        .self_start(),
    )
}

fn auto_connect_line(t: &Theme, k: &Kit, editor: &ServerEditor) -> El {
    let on = editor.auto_connect;
    // It can't answer the server's question for a password by itself.
    let asks = on && !editor.password.is_empty() && !editor.remember;
    let why = if crate::secret::AVAILABLE {
        "Remember the password, or the server asks for it each time."
    } else {
        "The server asks for its password each time."
    };
    col()
        .w_full()
        .gap(2.0)
        .child(
            row()
                .w_full()
                .min_h(size::CONTROL)
                .gap(LABEL_GAP)
                .center_y()
                .child(
                    text(AUTO_CONNECT)
                        .font(ty::BODY)
                        .color(t.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .a11y_hidden(),
                )
                .child(
                    Switch::new(on)
                        .label(AUTO_CONNECT)
                        .hide_label()
                        .on_toggle_tx(move |s: &mut App, tx| {
                            dispatch(s, tx, Message::ServerAutoConnect(!on));
                        })
                        .build(k)
                        .key("server-auto-connect"),
                ),
        )
        .children(asks.then(|| faint(t, why)))
}

/// The dialog's last line: what takes the server away, or brings others over, then the way out
/// and the answer.
fn buttons(s: &App, t: &Theme, editor: &ServerEditor, in_use: bool) -> El {
    let editing = editor.index;
    let before = if editing.is_some() {
        Some(
            button(
                t,
                "remove-server",
                if editor.remove_armed {
                    "Press Again to Remove"
                } else {
                    "Remove"
                },
                Some(&icons::TRASH),
                if editor.remove_armed {
                    Variant::Danger
                } else {
                    Variant::Ghost
                },
                (!in_use).then_some(Message::RemoveServer),
            )
            .help("Remove this server"),
        )
    } else {
        bookmarks::import_button(s, t, "dialog-import-servers")
    };
    // Somebody else there takes a new connection, which the button says.
    let reconnects = editing.is_some_and(|index| {
        in_use
            && s.identity_changeable(index)
            && (s.servers.get(index)).is_some_and(|server| server.identity != editor.identity)
    });
    let save = if reconnects {
        "Save and Reconnect"
    } else if editing.is_some() {
        "Save"
    } else if editor.connect {
        "Connect"
    } else {
        "Add Server"
    };
    row()
        .w_full()
        .gap(size::GAP)
        .center_y()
        .pt(4.0)
        .children(before)
        .child(el().grow(1.0))
        .child(button(
            t,
            "cancel-server",
            "Cancel",
            None,
            Variant::Secondary,
            Some(Message::CancelServer),
        ))
        .child(
            button(
                t,
                "submit-server",
                save,
                None,
                Variant::Primary,
                (!editor.reading).then_some(Message::SubmitServer),
            )
            .default_button(),
        )
}
