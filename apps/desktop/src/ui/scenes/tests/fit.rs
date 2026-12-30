//! Every scene builds, and nothing in it runs out of its box: at the window sizes people have, and
//! with the longest names they can give things.

use super::*;
use crate::whisper::{Entry, Whom};
use rune::{OverflowKind, OverflowWarning};
use std::sync::Mutex;

/// Each scene in the smallest window, in a large one, at the size the app opens with, and at one
/// where rows begin to wrap. That last one is in light mode, so every scene is drawn in it too.
/// With `FLEXSPEAK_SCENES` naming a file, what each came to goes there, for `scripts/scenes.py`.
#[test]
fn every_scene_builds_and_fits_its_window() {
    let wrong = Mutex::new(Vec::new());
    let file = std::env::var_os("FLEXSPEAK_SCENES");
    let prints = file.as_ref().map(|_| Mutex::new(Vec::<String>::new()));
    let check = |rt: &mut Runtime<App>, name: &str, window: &str| {
        run(rt, 30, 1.0 / 30.0);
        // The last frame as the window draws it, so the scene's glyphs and pictures are made too.
        rt.frame(0.0);
        assert!(
            rt.find("content").is_some(),
            "{name}, {window}: there is no content"
        );
        let warnings = rt.overflow_warnings();
        let found = warnings.iter().filter(|warning| !is_meant(warning));
        let found = found.map(|warning| format!("{name}, {window}: {}", warning.message));
        wrong.lock().unwrap().extend(found);
        if let Some(prints) = &prints {
            let line = format!("{name}\t{window}\t{:016x}", print(rt));
            prints.lock().unwrap().push(line);
        }
    };
    // These take most of the suite's time, so a window is used again wherever that shows the same
    // as a new one.
    for_every_scene(|name, scene| {
        let mut rt = runtime(scene, crate::MIN_SIZE);
        check(&mut rt, name, "760x560");
        longest_names(&mut rt.state);
        rt.invalidate();
        check(&mut rt, name, "760x560, longest names");
        put_away(rt);

        let mut rt = runtime(scene, (1600.0, 1000.0));
        check(&mut rt, name, "1600x1000");
        rt.set_viewport((1180.0, 790.0), 2.0);
        check(&mut rt, name, "1180x790");
        rt.set_viewport((900.0, 700.0), 2.0);
        rt.state.appearance.scheme = crate::settings::ColorScheme::Light;
        rt.invalidate();
        check(&mut rt, name, "900x700, light");
        put_away(rt);
    });
    if let (Some(file), Some(prints)) = (file, prints) {
        let mut prints = prints.into_inner().unwrap();
        prints.sort();
        std::fs::write(file, prints.join("\n")).unwrap();
    }
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The frame just drawn as one number, which stays the same for as long as the picture does. What
/// a shader paints by itself, a can or a video, isn't in it.
fn print(rt: &mut Runtime<App>) -> u64 {
    use rune::render::Kind;
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    for part in rt.instances() {
        let mut part = *part;
        // Where a letter or a picture lies in memory depends on what was drawn before it.
        match Kind::from_f32(part.params[1]) {
            Some(Kind::Glyph) => (part.uv, part.border) = ([0.0; 4], [0.0; 4]),
            Some(Kind::Image) => part.uv = [0.0; 4],
            _ => {}
        }
        format!("{part:?}").hash(&mut hash);
    }
    let drawn = rt.frame_snapshot(0.0).snapshot;
    format!("{:?}{:?}", drawn.clear_color, drawn.commands).hash(&mut hash);
    hash.finish()
}

/// Names stay in one piece as long as there is room for it, and break where they read best.
#[test]
fn a_dialogs_title_breaks_a_name_only_where_it_has_to() {
    let broken = |title: &str| {
        let title = super::super::super::widgets::title_with(title);
        title.trim_end_matches('\u{200b}').replace('\u{200b}', "|")
    };
    for whole in [
        "Join Wettbewerbsvorbereitungsgruppe-WARHAMMER",
        "Connect to teamspeak.gaming-community-hamburg.de",
        "Volume for xX_WARLORD.MCWIZARD.MAXIMUS_Xx",
    ] {
        assert_eq!(broken(whole), whole);
    }
    assert_eq!(
        broken("Connect to wettbewerbsvorbereitungsgruppe.teamspeak.example.com"),
        "Connect to wettbewerbsvorbereitungsgruppe.|teamspeak.|example.|com"
    );
    assert_eq!(broken(&"W".repeat(30)), ["W"; 30].join("|"));
    assert_eq!(broken(&"Щ".repeat(30)), ["Щ"; 30].join("|"));
    let family = "👨\u{200d}👩\u{200d}👧".repeat(12);
    assert_eq!(broken(&family), family, "a joined emoji stays one");
}

/// The album's boards reach past their shelf, a stream being dragged follows the pointer, the
/// colours to draw in stand over their button, and buttons lined up by their words, badges and
/// arrows stand out a little. A text never may.
fn is_meant(warning: &OverflowWarning) -> bool {
    warning.kind == OverflowKind::Escape
        && (warning.overflow_pt <= 12.0
            || warning.path.contains("/shelf-")
            || warning.path.ends_with("stream-drag")
            || warning.path.ends_with("draw-colours"))
}

/// Gives everything that people name the longest name there can be, without a gap to break it at.
fn longest_names(app: &mut App) {
    const PERSON: &str = "xX_WARLORD-MCWIZARD-MAXIMUS_Xx";
    const CHANNEL: &str = "Wettbewerbsvorbereitungsgruppe-WARHAMMER";
    const SERVER: &str = "DonaudampfschifffahrtsgesellschaftskapitaensmuetzenabzeichenClan";
    const ADDRESS: &str = "wettbewerbsvorbereitungsgruppe-warhammer.teamspeak-hosting.example.com";
    const DEVICE: &str = "Kopfhoererverstaerker-Mehrkanalschnittstelle_USB-Audio-Class-2.0";
    const FILE: &str = "Donaudampfschifffahrtsgesellschaftskapitaensmuetzenabzeichenfabrikationsanleitung_2026-12-24_final_final_v2_WIRKLICH_FINAL";
    let mut addresses = std::collections::HashMap::new();
    let mut address = |old: &mut String| {
        if old.trim().is_empty() {
            return;
        }
        let next = addresses.len();
        *old = addresses
            .entry(old.trim().to_owned())
            .or_insert_with(|| format!("{next}.{ADDRESS}:9987"))
            .clone();
    };
    for server in &mut app.servers {
        address(&mut server.address);
        server.name = SERVER.into();
        if !server.own_name.is_empty() {
            server.own_name = SERVER.into();
        }
        if !server.nickname.is_empty() {
            server.nickname = PERSON.into();
        }
    }
    let entry = |entry: &mut Entry| match entry {
        Entry::Client { name, .. } => *name = PERSON.into(),
        // Every channel has the same name here, so what it is in tells them apart no more.
        Entry::Channel { path, .. } => *path = format!("{CHANNEL}/{CHANNEL}"),
    };
    let to = |to: &mut Whom| {
        if let Whom::Listed(entries) = to {
            entries.iter_mut().for_each(entry);
        }
    };
    for list in &mut app.whisper.lists {
        address(&mut list.server);
        list.name = SERVER.into();
        to(&mut list.to);
    }
    if let Some(editor) = &mut app.whisper_editor {
        address(&mut editor.list.server);
        editor.list.name = SERVER.into();
        to(&mut editor.list.to);
        to(&mut editor.before);
    }
    let channel = |channel: &mut client::Channel| {
        let tag = channel
            .name
            .strip_prefix('[')
            .and_then(|rest| rest.split_once(']'))
            .map(|(tag, _)| format!("[{tag}]"));
        channel.name = format!("{}{CHANNEL}", tag.unwrap_or_default());
        if !channel.topic.0.is_empty() {
            channel.topic.0 = FILE.into();
        }
        for member in &mut channel.members {
            member.name = PERSON.into();
            if let Some(away) = &mut member.away
                && !away.0.is_empty()
            {
                away.0 = FILE.into();
            }
        }
    };
    for session in app.sessions.iter_mut().chain([&mut app.home]) {
        address(&mut session.address);
        session.name = SERVER.into();
        session.state.server = SERVER.into();
        session.nickname = PERSON.into();
        session.known_as = PERSON.into();
        session.state.channels.iter_mut().for_each(channel);
        session.state.current.iter_mut().for_each(channel);
        for group in session
            .state
            .server_groups
            .iter_mut()
            .chain(&mut session.state.channel_groups)
        {
            group.name = CHANNEL.into();
        }
        for stream in &mut session.streaming.catalog {
            stream.name = FILE.into();
        }
        for peer in &mut session.chat.peers {
            peer.name = PERSON.into();
        }
        if session.chat.here != 0 {
            let here = session.chat.here;
            session.chat.enter(here, CHANNEL);
            for own in [false, true] {
                let scope = session.chat.target.clone();
                session.chat.add(
                    scope,
                    chat::Kind::Message,
                    own,
                    PERSON.into(),
                    CHANNEL.into(),
                    FILE,
                    "21:04".into(),
                );
            }
        }
        session.pokes.rename_all(PERSON, FILE);
        let drafts = (session.poke.iter_mut().map(|draft| &mut draft.people))
            .chain(session.moderation.iter_mut().map(|draft| &mut draft.people))
            .chain(session.group_edit.iter_mut().map(|draft| &mut draft.people));
        for person in drafts.flatten() {
            person.name = PERSON.into();
        }
        if let Some(ended) = &mut session.ended_shares {
            ended.names.fill(FILE.into());
        }
    }
    app.nickname = PERSON.into();
    if let Some(saved) = &mut app.saved {
        saved.nickname = PERSON.into();
    }
    for contact in app.contacts.people.values_mut() {
        contact.name = PERSON.into();
    }
    for kept in &mut app.identities.kept {
        kept.name = PERSON.into();
    }
    for person in &mut app.monster.people {
        person.name = PERSON.into();
    }
    if let Some(visit) = &mut app.monster.visit {
        visit.name = PERSON.into();
    }
    if let Some(me) = &mut app.monster.me {
        me.name = PERSON.into();
        me.email = format!("{ADDRESS}@{ADDRESS}");
    }
    for (n, device) in app
        .devices
        .inputs
        .iter_mut()
        .chain(&mut app.devices.outputs)
        .chain(&mut app.input)
        .chain(&mut app.output)
        .enumerate()
    {
        device.name = format!("{DEVICE}{n}");
    }
    for theme in &mut app.custom_themes {
        if let Some(name) = theme.get_mut("name") {
            *name = SERVER.into();
        }
    }
    if let Some(whispering) = &mut app.whispering {
        whispering.name = SERVER.into();
    }
    if let Some(last) = &mut app.last_whisper {
        last.name = PERSON.into();
    }
    if let Some(target) = &mut app.ui.user_volume {
        target.name = PERSON.into();
    }
    for prompt in &mut app.server_password_prompts {
        prompt.title = SERVER.into();
    }
    app.sync_fields();
}
