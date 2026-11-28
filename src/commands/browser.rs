//! `browser start|stop|status` and `profiles list`.

use pk_cli_core::{output, CliError};
use serde_json::{json, Value};

use super::Ctx;
use crate::chrome::{self, Running, State};
use crate::config::Config;

/// Start the profile's Chrome and leave it running.
pub fn start(ctx: &Ctx, focus: bool) -> Result<(), CliError> {
    let p = ctx.profile()?;
    p.ensure()?;
    let mut running = Running::ensure_with(&p, focus)?;
    let started = running.started_here();
    running.keep_open();
    ctx.note(&format!(
        "Chrome runs on port {} with its DevTools port open: stop it with `gconsole browser stop --profile {}` when done.",
        p.port, p.name
    ));
    let payload = json!({ "profile": p.name, "dir": p.dir, "port": p.port, "state": "running", "started": started });
    output::emit(ctx.common.json, "browser-status", payload, |v| output::kv(v, 0));
    Ok(())
}

/// Stop every Chrome of the profile.
pub fn stop(ctx: &Ctx) -> Result<(), CliError> {
    let p = ctx.profile()?;
    let stopped = chrome::stop(&p)?;
    let payload = json!({ "profile": p.name, "dir": p.dir, "port": p.port, "state": "stopped", "stopped": stopped });
    output::emit(ctx.common.json, "browser-status", payload, |v| {
        println!(
            "profile {}: {}",
            v["profile"].as_str().unwrap_or(""),
            if stopped { "stopped" } else { "not running" }
        )
    });
    Ok(())
}

/// What runs on the profile and its port.
pub fn status(ctx: &Ctx) -> Result<(), CliError> {
    let p = ctx.profile()?;
    let mut payload = json!({ "profile": p.name, "dir": p.dir, "port": p.port });
    let (state, other) = match chrome::state(&p) {
        State::Ours => ("running", None),
        State::Stopped => ("stopped", None),
        State::PortTaken => ("port_taken", None),
        State::ElsewhereOpen(port) => ("open_elsewhere", port),
    };
    payload["state"] = json!(state);
    if let Some(o) = other {
        payload["other_port"] = json!(o);
    }
    output::emit(ctx.common.json, "browser-status", payload, |v| output::kv(v, 0));
    Ok(())
}

/// The configured profiles, plus any profile folder under the default root
/// that the config does not name. Needs no profile of its own.
pub fn profiles(json: bool, cfg: &Config) -> Result<(), CliError> {
    let mut rows: Vec<Value> = Vec::new();
    for n in cfg.known_profiles() {
        let mut row = json!({ "name": n });
        if let Some(a) = cfg.account(&n) {
            row["account"] = json!(a);
        }
        match cfg.profile(&n) {
            Ok(p) => {
                row["dir"] = json!(p.dir);
                row["port"] = json!(p.port);
                row["browser_profile"] = json!(p.exists());
            }
            Err(e) => row["problem"] = json!(e.message()),
        }
        rows.push(row);
    }
    output::emit_list(json, "profile", rows, &["name", "account", "port", "dir"]);
    Ok(())
}
