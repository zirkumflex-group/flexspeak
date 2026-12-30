//! Named states for previews: `flexspeak --snap out.png --scene connected`. They change only what
//! the view shows; no session, device or file is touched.

/// The scenes of a file, each called what its function is: `server_switch` is `server-switch`.
macro_rules! scenes {
    ($($scene:ident),+ $(,)?) => {
        pub const LIST: &[super::Scene] = &[$((stringify!($scene), $scene)),+];
    };
}

mod account;
pub mod arrival;
mod cans;
mod chat;
mod chat_files;
mod chat_history;
mod connected;
mod dialogs;
pub mod drawing;
mod evening;
pub mod identity;
pub mod large_chat;
pub mod lyl;
mod multiview;
mod people;
mod server_list;
mod servers;
mod settings_pages;
mod setup;
mod sharing;
mod tree;
mod watching;
mod whispering;

use std::sync::{LazyLock, OnceLock};

use crate::{App, settings};

type Scene = (&'static str, fn(&mut App));

/// Every scene there is. Each file lists its own.
pub static SCENES: LazyLock<Vec<Scene>> = LazyLock::new(|| {
    let lists = [
        account::LIST,
        arrival::LIST,
        cans::LIST,
        chat::LIST,
        chat_files::LIST,
        chat_history::LIST,
        connected::LIST,
        dialogs::LIST,
        drawing::LIST,
        evening::LIST,
        identity::LIST,
        large_chat::LIST,
        lyl::LIST,
        multiview::LIST,
        people::LIST,
        server_list::LIST,
        servers::LIST,
        settings_pages::LIST,
        setup::LIST,
        sharing::LIST,
        tree::LIST,
        watching::LIST,
        whispering::LIST,
    ];
    let mut scenes = lists.concat();
    for (name, _) in &mut scenes {
        *name = name.replace('_', "-").leak();
    }
    scenes
});

/// The scenes this launch can show: all of them, and the one it asks for in light mode where its
/// name has `-light` at the end.
pub fn for_launch() -> &'static [Scene] {
    let mut scenes = SCENES.clone();
    let asked = crate::ui::launch::value_of("--scene");
    if let Some((name, scene)) = asked.and_then(|name| in_light(&name).map(|scene| (name, scene))) {
        LIGHT.get_or_init(|| scene);
        scenes.push((name.leak(), |s| {
            LIGHT.get().expect("set above")(s);
            s.appearance.scheme = settings::ColorScheme::Light;
        }));
    }
    scenes.leak()
}

static LIGHT: OnceLock<fn(&mut App)> = OnceLock::new();

/// The scene that `name` means in light mode.
fn in_light(name: &str) -> Option<fn(&mut App)> {
    let name = name.strip_suffix("-light")?;
    let (_, scene) = SCENES.iter().find(|(scene, _)| *scene == name)?;
    Some(*scene)
}

/// Scenes keep a fixed scheme and a fixed evening, so previews don't depend on the machine's
/// appearance or on when they are taken.
fn dark(s: &mut App) {
    crate::clock::hold();
    s.appearance = settings::Appearance {
        scheme: settings::ColorScheme::Dark,
        ..Default::default()
    };
}

/// Previews have the extras on, and their own scenes switch them off.
const EVERY_EXTRA: crate::extras::Chosen = crate::extras::Chosen {
    whisper: Some(true),
    monster: Some(true),
    drawing: Some(true),
    lyl: None,
};

fn saved(s: &mut App) {
    dark(s);
    s.onboarding = None;
    // Previews start from the default log, whatever this machine last left it at.
    s.log_pane = Default::default();
    s.chat_options = Default::default();
    // And without the collection server built in: the online scenes set their own.
    s.monster.server = None;
    s.monster.session = None;
    // Asked about once; its own scenes ask.
    s.problem_reports = Some(false);
    let servers = vec![
        settings::Server {
            name: "Zirkumflex".into(),
            address: "ts.zirkumflex.io".into(),
            ..Default::default()
        },
        settings::Server {
            name: "Friday Squad".into(),
            address: "voice.friday.gg:9988".into(),
            ..Default::default()
        },
        settings::Server::new("ts3.example.org"),
    ];
    s.saved = Some(settings::Settings {
        servers: servers.clone(),
        nickname: "Jan".into(),
        extras: EVERY_EXTRA,
        ..settings::Settings::default()
    });
    s.extras = EVERY_EXTRA;
    s.servers = servers;
    s.address = "ts.zirkumflex.io".into();
    s.nickname = "Jan".into();
    s.alerts = Default::default();
    s.sync_fields();
}

#[cfg(test)]
mod tests;
