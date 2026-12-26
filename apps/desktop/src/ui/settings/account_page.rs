//! Settings > Account: signing in, what is in the account, and what Flexspeak sends about how
//! you use it.

use rune::El;
use rune_kit::Kit;

use super::super::monster;
use super::super::theme::Theme;
use super::super::widgets::{Variant, button, form_row};
use super::{Row, Section, item, switch};
use crate::monster::{Action, Gate};
use crate::{App, Message};

pub(super) fn sections(s: &App, t: &Theme, k: &Kit) -> Vec<Section> {
    let mut sections = Vec::new();
    if let Some(choice) = monster::sync_choice(s, t) {
        sections.push(
            Section::open(
                "account-sync",
                "Settings Sync",
                "sync settings account other computer keep choose",
                vec![item("", "", choice)],
            )
            .untitled(),
        );
    }
    sections.push(account(s, t, k));
    sections.push(privacy(s, t, k));
    sections
}

/// Who is signed in and the way out, or the way in.
fn account(s: &App, t: &Theme, k: &Kit) -> Section {
    let section = |boxed: bool, rows| {
        let new = if boxed { Section::boxed } else { Section::open };
        new(
            "account",
            "Account",
            "account sign in log in login register email passkey",
            rows,
        )
        .untitled()
    };
    let form = match &s.monster.gate {
        // Signed out, before the page has asked for it.
        None if s.monster.session.is_none() => Some(&Gate::Email),
        gate => gate.as_ref(),
    };
    if let Some(gate) = form {
        let form = monster::sign_in(s, t, k, gate, false);
        return section(false, vec![item("", "", form)]);
    }
    let me = s.monster.me.as_ref();
    let needs_name = me.is_some_and(|me| me.needs_name);
    // The address only in part: the window may be on someone's stream.
    let about: Vec<String> = me
        .map(|me| monster::masked(&me.email))
        .into_iter()
        .chain(monster::sync_status(s))
        .collect();
    let mut rows: Vec<Row> = vec![item(
        "Signed in",
        "sign out log out logout email sync",
        form_row(
            t,
            // The server hasn't said whose it is yet.
            me.map_or_else(|| "Signed in".into(), |me| me.name.clone()),
            Some(about.join(" · ").as_str()).filter(|about| !about.is_empty()),
            does(
                t,
                "account-sign-out",
                "Sign Out",
                "Sign out",
                Some(Message::Monster(Action::SignOut)),
            ),
        ),
    )];
    rows.push(item(
        "Username",
        "username display name rename change leaderboard",
        form_row(
            t,
            "Username",
            Some(if needs_name {
                "You haven't picked one, so others see a made-up name."
            } else {
                "What others see on the leaderboard."
            }),
            does(
                t,
                "account-username",
                if needs_name { "Choose…" } else { "Change…" },
                "Change your username",
                me.is_some().then_some(Message::Monster(Action::Rename)),
            ),
        ),
    ));
    rows.push(item(
        "Linked identities",
        "link unlink identity teamspeak collection",
        form_row(
            t,
            "Linked identities",
            None,
            does(
                t,
                "account-identities",
                "Change…",
                "Change your linked identities",
                me.is_some().then_some(Message::Monster(Action::Identities)),
            ),
        ),
    ));
    rows.push(item(
        "Delete account",
        "delete remove account data gdpr",
        form_row(
            t,
            "Delete account",
            None,
            does(
                t,
                "account-delete",
                "Delete…",
                "Delete your account",
                Some(Message::AccountDeleteAsk(true)),
            ),
        ),
    ));
    section(true, rows)
}

/// The button at the end of a row, which says only what the row's own label leaves open: `label`
/// is the whole of it, for a screen reader.
fn does(t: &Theme, key: &str, says: &str, label: &str, message: Option<Message>) -> El {
    button(t, key, says, None, Variant::Secondary, message).label(label.to_owned())
}

/// The usage data and the problem reports, each with its own switch.
fn privacy(s: &App, t: &Theme, k: &Kit) -> Section {
    let mut rows = vec![
        item(
            "Usage data",
            "usage data statistics recap telemetry analytics tracking count privacy opt out",
            form_row(
                t,
                "Usage data",
                Some("Time, streams, people and channels, saved to your account for recaps."),
                switch(
                    "recap-count",
                    "Usage data",
                    // On until it is switched off, though nothing counts before the OK.
                    s.recap.counting() || s.recap.asks(),
                    s.recap.works(),
                    k,
                    |_, on| Message::RecapCount(on),
                ),
            ),
        ),
        item(
            "Crash and problem reports",
            "crash problem reports errors bugs telemetry diagnostics logs send privacy opt out",
            form_row(
                t,
                "Crash and problem reports",
                Some("No names, chat or servers."),
                switch(
                    "problem-reports",
                    "Crash and problem reports",
                    s.problem_reports != Some(false),
                    true,
                    k,
                    |_, on| Message::ProblemReports(on),
                ),
            ),
        ),
        item(
            "What is sent",
            "what is sent list data telemetry privacy",
            form_row(
                t,
                "What is sent",
                None,
                does(
                    t,
                    "privacy-whats-sent",
                    "Show",
                    "Show what is sent",
                    Some(Message::WhatIsSent),
                ),
            ),
        ),
    ];
    let holds = s.recap.holds();
    if holds || s.recap.erasing() {
        rows.push(item(
            "Delete usage data",
            "delete usage data statistics recap erase gdpr",
            form_row(
                t,
                "Delete usage data",
                (!holds).then_some("Deleted here. Your account follows once the server answers."),
                does(
                    t,
                    "recap-delete",
                    "Delete…",
                    "Delete your usage data",
                    holds.then_some(Message::RecapDeleteAsk(true)),
                ),
            ),
        ));
    }
    Section::boxed(
        "privacy",
        "Privacy",
        "privacy data telemetry sent collect gdpr",
        rows,
    )
}
