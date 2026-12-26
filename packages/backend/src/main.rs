use std::net::SocketAddr;

use flexspeak_api::tracker::{Item, Tracker};
use flexspeak_backend::{
    AppState, Clock, Config, Mail, backup, delete_account, items, put_item, remove_item, reports,
    router,
};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("healthcheck") => std::process::exit(if healthy() { 0 } else { 1 }),
        Some("backup") => std::process::exit(backup_to(args.get(1))),
        Some("reports") => std::process::exit(print_reports(args.get(1))),
        Some("items") => std::process::exit(change_items(&args[1..])),
        Some("delete-account") => std::process::exit(delete_account_of(args.get(1))),
        _ => {}
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let config = match Config::from_env() {
        Ok(config) => config,
        Err(problem) => {
            tracing::error!("not starting: {problem}");
            std::process::exit(2);
        }
    };
    if let Mail::Dev(code) = &config.mail {
        tracing::warn!(
            "DEV_CODE is set: every sign-in code is {code} and no email is sent. \
             Anyone can sign in as anyone. Never run a public server like this."
        );
    }
    if !config.passkeys {
        tracing::warn!("PASSKEYS=off: a sign-in code alone signs people in.");
    }
    let port = config.port;
    tracing::info!(
        "data in {}, public at {}",
        config.data_dir.display(),
        config.public_url
    );
    let state = match AppState::new(config, Clock::system()) {
        Ok(state) => state,
        Err(problem) => {
            tracing::error!("not starting: {problem}");
            std::process::exit(2);
        }
    };

    state.sweep_in_background();

    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(listener) => listener,
        Err(e) => {
            tracing::error!("not starting: can't listen on {addr}: {e}");
            std::process::exit(2);
        }
    };
    tracing::info!("listening on {addr}");
    let app = router(state).into_make_service_with_connect_info::<SocketAddr>();
    if let Err(e) = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown())
        .await
    {
        tracing::error!("server stopped: {e}");
        std::process::exit(1);
    }
}

/// Ctrl-C, or the SIGTERM a container host sends before it stops the container.
async fn shutdown() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut term) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            term.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {},
        () = term => {},
    }
    tracing::info!("shutting down");
}

/// `flexspeak-backend healthcheck`: asks the running server for `/health`, so the container
/// image needs no HTTP client of its own.
fn healthy() -> bool {
    use std::{
        io::{Read, Write},
        net::TcpStream,
        time::Duration,
    };
    let port = std::env::var("PORT")
        .ok()
        .and_then(|p| p.trim().parse::<u16>().ok())
        .unwrap_or(8787);
    let Ok(mut stream) = TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(3),
    ) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    if stream
        .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut head = [0u8; 12];
    stream.read_exact(&mut head).is_ok() && head.ends_with(b" 200")
}

/// `flexspeak-backend backup <file>`: writes a consistent copy of the database in `DATA_DIR`
/// to `<file>` while the server keeps running, so the image needs no `sqlite3` tool.
fn backup_to(dest: Option<&String>) -> i32 {
    let Some(dest) = dest else {
        eprintln!("usage: flexspeak-backend backup <file>");
        return 2;
    };
    match backup(&data_dir(), std::path::Path::new(dest)) {
        Ok(()) => {
            println!("backed up to {dest}");
            0
        }
        Err(problem) => {
            eprintln!("backup failed: {problem}");
            1
        }
    }
}

/// `flexspeak-backend reports [days]`: prints the problem reports of the last days (7 unless it
/// says otherwise), one JSON object on each line.
fn print_reports(days: Option<&String>) -> i32 {
    let days = match days.map(|days| days.parse::<i64>()) {
        None => 7,
        Some(Ok(days)) if days > 0 => days,
        Some(_) => {
            eprintln!("usage: flexspeak-backend reports [days]");
            return 2;
        }
    };
    match reports(&data_dir(), days) {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            0
        }
        Err(problem) => {
            eprintln!("the reports can't be read: {problem}");
            1
        }
    }
}

const ITEMS_USAGE: &str = "\
usage: flexspeak-backend items <tracker>
       flexspeak-backend items <tracker> add <id> <name> <line> <dark> <main> <light> <second> \
       [other name]...
       flexspeak-backend items <tracker> remove <id>
The four colours are written like 7ddc1f.";

/// `flexspeak-backend items <tracker>`: prints what can be added to that tracker, one JSON object
/// on each line, or changes it. `add` with an id that is there corrects that one.
fn change_items(args: &[String]) -> i32 {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some(tracker) = args.first().and_then(|id| Tracker::from_id(id)) else {
        eprintln!("{ITEMS_USAGE}");
        return 2;
    };
    let done = match &args[1..] {
        [] => items(&data_dir(), tracker).and_then(|items| {
            for item in items {
                println!(
                    "{}",
                    serde_json::to_string(&item).map_err(|e| e.to_string())?
                );
            }
            Ok(())
        }),
        [
            "add",
            id,
            name,
            line,
            dark,
            main,
            light,
            second,
            aliases @ ..,
        ] => {
            let colors = [dark, main, light, second]
                .map(|color| u32::from_str_radix(color.trim_start_matches('#'), 16));
            let [Ok(dark), Ok(main), Ok(light), Ok(second)] = colors else {
                eprintln!("{ITEMS_USAGE}");
                return 2;
            };
            let item = Item {
                id: (*id).into(),
                name: (*name).into(),
                line: (*line).into(),
                palette: [dark, main, light, second],
                aliases: aliases.iter().map(|&alias| alias.into()).collect(),
            };
            put_item(&data_dir(), tracker, &item).map(|()| println!("{name} is on the list"))
        }
        ["remove", id] => remove_item(&data_dir(), tracker, id)
            .map(|()| println!("what was added under {id} is off the list")),
        _ => {
            eprintln!("{ITEMS_USAGE}");
            return 2;
        }
    };
    match done {
        Ok(()) => 0,
        Err(problem) => {
            eprintln!("the list wasn't changed: {problem}");
            1
        }
    }
}

/// `flexspeak-backend delete-account <email>`: removes that account and everything in it,
/// as the app's own "delete account" does, for a request made to the server's owner.
fn delete_account_of(email: Option<&String>) -> i32 {
    let Some(email) = email else {
        eprintln!("usage: flexspeak-backend delete-account <email>");
        return 2;
    };
    match delete_account(&data_dir(), email) {
        Ok(true) => {
            println!("deleted the account of {email} and everything in it");
            0
        }
        Ok(false) => {
            eprintln!("there is no account with the address {email}");
            1
        }
        Err(problem) => {
            eprintln!("could not delete: {problem}");
            1
        }
    }
}

/// `DATA_DIR`, as the server reads it.
fn data_dir() -> std::path::PathBuf {
    std::env::var("DATA_DIR")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "/data".into())
        .into()
}
