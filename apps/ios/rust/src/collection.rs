//! The Monster page's state for the SwiftUI app: the desktop's own tracker and its rules, with
//! the collection server behind them, as JSON commands in and JSON events out.
//!
//! The tracker decides what each tap asks of the server and what each answer changes; this
//! file only runs what it asks for, as `main` does on desktop, and describes the result.

use crate::{
    backend_api::{self, Server},
    bridge::{Callback, Sink, text},
    client,
    monster::{
        self, Action, Answer, Board, CAFFEINE_SLEEP_MG, CAFFEINE_TRACE_MG, Caffeine, Can, Effect,
        FoundIdentity, Gate, Levels, Notice, PasskeyStep, Section, Tracker, api,
    },
};
use chrono::{Local, NaiveDate, TimeZone};
use serde_json::{Value, json};
use std::{
    ffi::{c_char, c_void},
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::mpsc;

/// The chart: six hours back, eighteen ahead, a point every five minutes, as on desktop.
const CHART_BACK: i64 = 6 * 3600;
const CHART_AHEAD: i64 = 18 * 3600;
const CHART_STEP: i64 = 300;

pub struct Collection {
    input: mpsc::UnboundedSender<Input>,
}

enum Input {
    Command(Value),
    Answer(Answer),
    Levels(Result<api::CaffeineLevels, api::Problem>),
}

/// Starts the page's state. `server` replaces the collection server this build was made for,
/// for a test server; empty keeps the built-in one. Events arrive through `callback`, on a
/// background thread.
///
/// # Safety
/// `server` must be a valid NUL-terminated string or null. `context` must stay valid for the
/// life of the app.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn flexspeak_collection_open(
    server: *const c_char,
    callback: Callback,
    context: *mut c_void,
) -> *mut Collection {
    let sink = Sink { callback, context };
    let typed = unsafe { text(server) };
    let typed = typed.trim().trim_end_matches('/');
    let server = if typed.is_empty() {
        monster::built_in_server()
    } else if typed.starts_with("http://") || typed.starts_with("https://") {
        Some(typed.to_owned())
    } else {
        None
    };
    let (input, inputs) = mpsc::unbounded_channel();
    let answers = input.clone();
    let started = std::thread::Builder::new()
        .name("collection".into())
        .spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            runtime.block_on(Page::new(server, sink, answers).run(inputs));
        });
    if started.is_err() {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(Collection { input }))
}

/// Sends one JSON command to the page. Unknown commands are ignored.
///
/// # Safety
/// `collection` must come from `flexspeak_collection_open`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn flexspeak_collection_command(
    collection: *mut Collection,
    command: *const c_char,
) {
    let Some(collection) = (unsafe { collection.as_ref() }) else {
        return;
    };
    if let Ok(command) = serde_json::from_str(&unsafe { text(command) }) {
        let _ = collection.input.send(Input::Command(command));
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

fn local_date(at: i64) -> Option<NaiveDate> {
    Local
        .timestamp_opt(at, 0)
        .single()
        .map(|time| time.date_naive())
}

/// Where the session is kept between launches: beside the TeamSpeak identity, in the app's
/// own folder.
fn session_path() -> Option<PathBuf> {
    let dirs = directories::ProjectDirs::from("io", "Venator", "TeamSpeakNative")?;
    Some(dirs.data_local_dir().join("backend-session"))
}

struct Page {
    tracker: Tracker,
    levels: Levels,
    sink: Sink,
    answers: mpsc::UnboundedSender<Input>,
    /// The uids of everyone in the channel tree, as member rows carry them.
    members: Vec<String>,
    /// Your own row's uid while connected, to know whether the account has it linked.
    own_uid: String,
    nickname: String,
    weight_kg: Option<u32>,
    low_mg: Option<u32>,
    beside_names: bool,
    /// What the cans last sent were, so they travel only when they change.
    sent_cans: Option<(usize, i64)>,
    sent_visit: Option<(i64, usize)>,
    /// The can whose card opens with the next state sent.
    opened: Option<i64>,
}

impl Page {
    fn new(server: Option<String>, sink: Sink, answers: mpsc::UnboundedSender<Input>) -> Self {
        let mut tracker = Tracker::default();
        // Its page has no points yet, only the rankings from before them.
        tracker.ranking = monster::Ranking::Collection;
        tracker.server = server;
        Self {
            tracker,
            levels: Levels::default(),
            sink,
            answers,
            members: Vec::new(),
            own_uid: String::new(),
            nickname: String::new(),
            weight_kg: None,
            low_mg: None,
            beside_names: true,
            sent_cans: None,
            sent_visit: None,
            opened: None,
        }
    }

    async fn run(mut self, mut inputs: mpsc::UnboundedReceiver<Input>) {
        self.sink.send(&flavours());
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let mut ticks = 0u32;
        loop {
            tokio::select! {
                input = inputs.recv() => {
                    let Some(input) = input else { return };
                    let effects = match input {
                        Input::Command(command) => self.command(&command),
                        Input::Answer(answer) => self.answered(answer),
                        Input::Levels(result) => {
                            self.levels.answer(result);
                            self.send_levels();
                            continue;
                        }
                    };
                    for effect in effects {
                        self.perform(effect);
                    }
                    self.send_state();
                }
                _ = tick.tick() => {
                    ticks += 1;
                    self.ask_levels();
                    // The curve moves on with the clock.
                    if ticks.is_multiple_of(60) && self.tracker.session.is_some() {
                        self.send_state();
                        self.send_levels();
                    }
                }
            }
        }
    }

    fn command(&mut self, command: &Value) -> Vec<Effect> {
        let text = |key: &str| command[key].as_str().unwrap_or_default().to_owned();
        let tracker = &mut self.tracker;
        match command["type"].as_str().unwrap_or_default() {
            // The page opens: sign in, or read the collection of the session kept.
            "open" => {
                tracker.open(None);
                let saved = session_path().and_then(|path| backend_api::load_session(&path));
                tracker.connect(saved)
            }
            // The app starts: the cans of a kept session, so the caffeine is known.
            "warm" => {
                if !tracker.session_read {
                    tracker.session_read = true;
                    tracker.session =
                        session_path().and_then(|path| backend_api::load_session(&path));
                }
                tracker.warm()
            }
            "sendCode" => tracker.act(Action::SendCode(text("email"))),
            "sendAgain" => tracker.act(Action::SendAgain),
            "otherAddress" => tracker.act(Action::OtherAddress),
            "checkCode" => tracker.act(Action::CheckCode(text("code"))),
            "passkeySignIn" => tracker.act(Action::PasskeySignIn),
            "openPasskey" => tracker.act(Action::OpenPasskey),
            "cancelPasskey" => tracker.act(Action::CancelPasskey),
            "rename" => tracker.act(Action::Rename),
            "saveName" => tracker.act(Action::SaveName(text("name"))),
            "keepName" => tracker.act(Action::KeepName),
            "link" => tracker.act(Action::Link(command["index"].as_u64().unwrap_or(0) as usize)),
            "linkAll" => tracker.act(Action::LinkAll),
            "enter" => tracker.act(Action::Enter),
            "signOut" => {
                self.levels.clear();
                self.tracker.act(Action::SignOut)
            }
            "add" => {
                let id = text("flavour");
                match monster::flavours()
                    .iter()
                    .position(|flavour| flavour.id == id)
                {
                    Some(index) => tracker.add_online(index, now()),
                    None => Vec::new(),
                }
            }
            "dismissNotice" => {
                tracker.notice = None;
                Vec::new()
            }
            "overview" => tracker.show(Section::Overview),
            "leaderboard" => tracker.show(Section::Leaderboard),
            "rank" => match serde_json::from_value(command["by"].clone()) {
                Ok(ranking) => tracker.rank(ranking),
                Err(_) => Vec::new(),
            },
            "hide" => tracker.hide(command["hidden"].as_bool().unwrap_or(false)),
            "person" => match command["user"].as_i64() {
                Some(user) => tracker.show(Section::Person(user)),
                None => Vec::new(),
            },
            // What the app's own settings and the voice connection say.
            "settings" => {
                self.weight_kg = command["weight"].as_u64().map(|kg| kg as u32);
                self.low_mg = command["low"].as_u64().map(|mg| mg as u32);
                self.beside_names = command["besideNames"].as_bool().unwrap_or(true);
                self.nickname = text("nickname");
                if !self.beside_names {
                    self.levels.clear();
                }
                Vec::new()
            }
            "members" => {
                self.own_uid = text("own");
                self.members = command["uids"]
                    .as_array()
                    .map(|uids| {
                        uids.iter()
                            .filter_map(|uid| uid.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn answered(&mut self, answer: Answer) -> Vec<Effect> {
        let listed = matches!(answer, Answer::Flavours(Ok(_)));
        let effects = self.tracker.answer(answer);
        if listed {
            self.sink.send(&flavours());
        }
        // A new card opens, also one found again after its answer was lost. Your channel hears
        // of it, if the account has this identity linked.
        if std::mem::take(&mut self.tracker.fresh) {
            self.levels.stale(Instant::now());
            self.opened = self.tracker.featured().map(|can| can.id);
            if let Some(can) = self.tracker.featured()
                && self.linked()
            {
                self.sink.send(&json!({
                    "type": "announce",
                    "text": can.unboxed().announcement(),
                }));
            }
        }
        effects
    }

    /// Whether the account has the identity you are connected with linked. A TeamSpeak 6
    /// server shows your row by a uid the account doesn't keep, so the key decides too.
    fn linked(&self) -> bool {
        if self.own_uid.is_empty() {
            return false;
        }
        self.tracker.linked(&self.own_uid)
            || client::load_identity().is_ok_and(|identity| {
                self.tracker
                    .linked_key(&identity.key().to_pub(), &self.own_uid)
            })
    }

    /// Does what the tracker asked for: a call to the server answers later, through `answers`.
    fn perform(&mut self, effect: Effect) {
        let Some(base) = self.tracker.server.clone() else {
            return;
        };
        let server = Server::new(&base, self.tracker.session.clone());
        let answers = self.answers.clone();
        let reply = move |answer: Answer| {
            let _ = answers.send(Input::Answer(answer));
        };
        match effect {
            Effect::Keep(session) => {
                if let Some(path) = session_path()
                    && let Err(error) = backend_api::write_session(&path, session.as_deref())
                {
                    tracing::warn!("The session couldn't be kept: {error}");
                }
            }
            Effect::Browse(url) => self.sink.send(&json!({ "type": "browse", "url": url })),
            Effect::FindIdentity => {
                let found = client::load_identity().ok().map(|identity| FoundIdentity {
                    source: monster::OWN_SOURCE,
                    name: self.nickname.trim().to_owned(),
                    uid: identity.key().to_pub().get_uid(),
                    linked: false,
                    here: true,
                });
                self.tracker.found(found.into_iter().collect());
            }
            Effect::Me => drop(tokio::spawn(async move {
                reply(Answer::Me(server.me().await));
            })),
            Effect::LoginStart(email) => drop(tokio::spawn(async move {
                let result = server.login_start(&email).await;
                reply(Answer::LoginStarted(email, result));
            })),
            Effect::LoginFinish { email, code } => drop(tokio::spawn(async move {
                reply(Answer::LoginFinished(
                    server.login_finish(&email, &code).await,
                ));
            })),
            Effect::LoginPasskey => drop(tokio::spawn(async move {
                reply(Answer::Ticket(server.login_passkey().await));
            })),
            Effect::Poll { ticket, generation } => drop(tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                reply(Answer::Polled(generation, server.login_poll(&ticket).await));
            })),
            Effect::Link(uid) => drop(tokio::spawn(async move {
                let result = match client::load_identity() {
                    Ok(identity) => server.link_identity(&identity, monster::OWN_SOURCE).await,
                    Err(error) => Err(api::Problem {
                        error: api::problem::INVALID.into(),
                        message: format!("{error:#}"),
                        tries_left: None,
                    }),
                };
                reply(Answer::Linked(uid, result));
            })),
            Effect::Unlink(uid) => drop(tokio::spawn(async move {
                let result = server.unlink(&uid).await;
                reply(Answer::Linked(uid, result));
            })),
            Effect::Flavours => drop(tokio::spawn(async move {
                reply(Answer::Flavours(
                    server.items(api::tracker::Tracker::Monster).await,
                ));
            })),
            Effect::Cans => drop(tokio::spawn(async move {
                reply(Answer::Cans(server.cans().await));
            })),
            Effect::Add(can) => drop(tokio::spawn(async move {
                reply(Answer::Added(server.add_can(&can).await));
            })),
            Effect::Import(cans) => drop(tokio::spawn(async move {
                reply(Answer::Imported(server.import(&cans).await));
            })),
            Effect::Leaderboard(ranking) => drop(tokio::spawn(async move {
                reply(Answer::Leaderboard(
                    ranking,
                    server.leaderboard(ranking).await,
                ));
            })),
            Effect::Person(user) => drop(tokio::spawn(async move {
                reply(Answer::Person(user, server.collection(user).await));
            })),
            Effect::Hide(hidden) => drop(tokio::spawn(async move {
                let update = backend_api::UpdateMe {
                    hidden: Some(hidden),
                    ..Default::default()
                };
                reply(Answer::Hidden(hidden, server.update_me(&update).await));
            })),
            Effect::Name(name) => drop(tokio::spawn(async move {
                let update = backend_api::UpdateMe {
                    name: Some(name),
                    ..Default::default()
                };
                reply(Answer::Named(server.update_me(&update).await));
            })),
            Effect::DeleteAccount => drop(tokio::spawn(async move {
                reply(Answer::Deleted(server.delete_me().await));
            })),
            // Nothing waits on it: the app has forgotten the session either way.
            Effect::SignOut(session) => drop(tokio::spawn(async move {
                if let Err(problem) = Server::new(&base, Some(session)).sign_out().await {
                    tracing::warn!("Signing out on the server failed: {}", problem.message);
                }
            })),
        }
    }

    /// Asks how much caffeine the people in view have in them, when that is due.
    fn ask_levels(&mut self) {
        if !self.beside_names || self.tracker.session.is_none() {
            return;
        }
        let Some(base) = self.tracker.server.clone() else {
            return;
        };
        // Your own level comes from your own cans, with your own weight.
        let members: Vec<&str> = self
            .members
            .iter()
            .map(String::as_str)
            .filter(|uid| *uid != self.own_uid)
            .collect();
        let Some(query) = self.levels.request(&members, Instant::now()) else {
            return;
        };
        let server = Server::new(&base, self.tracker.session.clone());
        let answers = self.answers.clone();
        tokio::spawn(async move {
            let _ = answers.send(Input::Levels(server.caffeine(&query).await));
        });
    }

    /// The caffeine beside names: whole milligrams, nothing under a trace.
    fn send_levels(&self) {
        let now = now();
        let levels: serde_json::Map<String, Value> = self
            .members
            .iter()
            .filter_map(|uid| {
                let mg = self.levels.of(uid, now)?.mg(now);
                (mg >= CAFFEINE_TRACE_MG).then(|| (uid.clone(), json!(mg.round() as u32)))
            })
            .collect();
        self.sink
            .send(&json!({ "type": "levels", "levels": levels }));
    }

    fn send_state(&mut self) {
        let t = &self.tracker;
        let now = now();
        let today = local_date(now).unwrap_or_default();
        let mut state = json!({
            "type": "monster",
            "online": t.online(),
            "signedIn": t.session.is_some() && t.gate.is_none(),
            "busy": t.busy,
            "loading": t.loading,
            "adding": t.adding,
            "gate": t.gate.as_ref().map(gate),
            "problem": t.gate_problem,
            "me": t.me.as_ref().map(|me| json!({
                "id": me.id, "name": me.name, "needsName": me.needs_name,
            })),
            "hidden": t.hidden,
            "notice": t.notice.as_ref().map(|notice| match notice {
                Notice::Added(rarity) => json!({ "added": rarity }),
                Notice::Failed(why) | Notice::NotLoaded(why) => json!({ "failed": why }),
            }),
            "ranking": t.ranking,
            "people": monster::ranked(&t.people, t.ranking, monster::Month::of(now), !t.hidden)
                .into_iter()
                .map(|person| json!({
                    "user": person.user,
                    "name": person.name,
                    "you": person.you,
                    "cards": person.standing.cards,
                    "legendary": person.standing.legendary,
                    "flavours": person.standing.flavours,
                }))
                .collect::<Vec<_>>(),
            "peopleLoading": t.people_loading,
            "peopleProblem": t.people_problem,
            "board": board(&Board::new(&t.cans, today, |at| local_date(at).unwrap_or(today))),
            "caffeine": caffeine(&t.cans, now, self.weight_kg, self.low_mg),
        });
        // The cans are the bulk of it, so they travel only when they have changed.
        let cans = (t.cans.len(), t.cans.last().map_or(0, |can| can.id));
        if self.sent_cans != Some(cans) {
            self.sent_cans = Some(cans);
            state["cans"] = t.cans.iter().map(can).collect();
        }
        if let Some(id) = self.opened.take() {
            state["opened"] = json!(id);
        }
        match &t.visit {
            Some(visit) => {
                let seen = (visit.user, visit.cans.as_ref().map_or(0, Vec::len));
                let mut described = json!({
                    "user": visit.user,
                    "name": visit.name,
                    "loading": visit.cans.is_none() && visit.problem.is_none(),
                    "problem": visit.problem,
                });
                if let Some(cans) = &visit.cans {
                    described["board"] = board(&Board::new(cans, today, |at| {
                        local_date(at).unwrap_or(today)
                    }));
                    if self.sent_visit != Some(seen) {
                        described["cans"] = cans.iter().map(can).collect();
                    }
                }
                self.sent_visit = Some(seen);
                state["visit"] = described;
            }
            None => self.sent_visit = None,
        }
        self.sink.send(&state);
    }
}

fn gate(gate: &Gate) -> Value {
    match gate {
        Gate::Email => json!({ "step": "email" }),
        Gate::Code {
            email,
            wrong,
            tries_left,
            resent,
            ..
        } => json!({
            "step": "code", "email": email, "wrong": wrong, "triesLeft": tries_left,
            "resent": resent,
        }),
        Gate::Passkey { step, waiting, .. } => json!({
            "step": "passkey",
            "kind": match step {
                PasskeyStep::Create => "create",
                PasskeyStep::Confirm => "confirm",
                PasskeyStep::SignIn => "signIn",
            },
            "waiting": waiting,
        }),
        Gate::Name { asked } => json!({ "step": "username", "asked": asked }),
        Gate::Identity(found) => json!({
            "step": "identity",
            "identities": found.iter().map(|identity| json!({
                "source": identity.source,
                "name": identity.name,
                "uid": identity.uid,
                "linked": identity.linked,
            })).collect::<Vec<_>>(),
        }),
    }
}

fn can(can: &Can) -> Value {
    json!({
        "id": can.id,
        "flavour": can.flavour,
        "at": can.at,
        "rarity": can.rarity,
        "seed": can.seed,
    })
}

fn board(board: &Board) -> Value {
    json!({
        "total": board.total,
        "flavours": board.flavours,
        "currentStreak": board.current_streak,
        "longestStreak": board.longest_streak,
        "longestBreak": board.longest_break,
        "bestDay": board.best_day,
        "litres": board.litres,
        "caffeineG": board.caffeine_g,
        "sugarG": board.sugar_g,
        "kcal": board.kcal,
        "byRarity": board.by_rarity,
    })
}

/// The caffeine in you now and its curve, by the desktop's estimate, with when it falls under
/// the sleep mark and under the level the low notice goes by.
fn caffeine(cans: &[Can], now: i64, weight_kg: Option<u32>, low_mg: Option<u32>) -> Value {
    let curve = Caffeine::new(cans, now).weighing(weight_kg);
    let from = now - CHART_BACK;
    let points: Vec<f32> = (0..=(CHART_BACK + CHART_AHEAD) / CHART_STEP)
        .map(|step| (curve.mg(from + step * CHART_STEP) * 10.0).round() / 10.0)
        .collect();
    let today = local_date(now);
    json!({
        "now": now,
        "mg": curve.mg(now),
        "halfLife": curve.half_life_hours(),
        "from": from,
        "step": CHART_STEP,
        "points": points,
        "sleepMg": CAFFEINE_SLEEP_MG,
        "sleepAt": curve.falls_below(CAFFEINE_SLEEP_MG as f32, now),
        "lowAt": low_mg.and_then(|mg| curve.falls_below(mg as f32, now)),
        "today": cans.iter().filter(|can| local_date(can.at) == today).count(),
        "opened": curve.opened(),
    })
}

/// Every flavour, sent as the page opens and again when the server's list has come: the list and
/// its colours live in the shared rules.
fn flavours() -> Value {
    use api::monster::Rarity;
    let rarities: Vec<Value> = [
        Rarity::Common,
        Rarity::Uncommon,
        Rarity::Rare,
        Rarity::Mythic,
        Rarity::Legendary,
    ]
    .into_iter()
    .map(|rarity| json!({ "id": rarity, "name": rarity.name(), "color": rarity.color() }))
    .collect();
    json!({
        "type": "flavours",
        "flavours": monster::flavours().iter().enumerate().map(|(index, flavour)| {
            let (sugar, kcal) = monster::nutrition(flavour);
            json!({
                "id": flavour.id,
                "name": flavour.name,
                "line": flavour.line,
                "palette": flavour.palette,
                "aliases": flavour.aliases,
                "common": monster::common(index),
                "sugar": sugar,
                "kcal": kcal,
            })
        }).collect::<Vec<_>>(),
        "rarities": rarities,
    })
}
