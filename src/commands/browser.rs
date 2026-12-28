//! `browser start|front|stop|status`.

use pk_cli_core::{output, CliError};
use serde_json::json;

use super::Ctx;
use crate::chrome::{self, Running, Show, State};

/// Start the profile's Chrome and leave it running, with no window unless asked.
pub fn start(ctx: &Ctx, window: bool, focus: bool) -> Result<(), CliError> {
    if focus {
        return Err(CliError::Usage(format!(
            "a start never takes the focus: run `gconsole --profile {} browser front` when the owner is ready to act",
            ctx.profile_name
        )));
    }
    let p = ctx.profile()?;
    p.ensure()?;
    let mut running = Running::ensure(&p, if window { Show::Window } else { Show::Nothing })?;
    let started = running.started_here();
    running.keep_open();
    ctx.note(&format!(
        "Chrome runs on port {} with its DevTools port open: stop it with `gconsole --profile {} browser stop` when done.",
        p.port, p.name
    ));
    let payload = json!({ "profile": p.name, "dir": p.dir, "port": p.port, "state": "running", "started": started });
    output::emit(ctx.common.json, "browser-status", payload, |v| output::kv(v, 0));
    Ok(())
}

/// Bring the running window forward, for an owner who is ready to act in it.
pub fn front(ctx: &Ctx) -> Result<(), CliError> {
    let p = ctx.profile()?;
    chrome::front(&p)?;
    let (state, other) = state_words(&chrome::state(&p));
    let mut payload = json!({ "profile": p.name, "dir": p.dir, "port": p.port, "state": state, "front": true });
    if let Some(o) = other {
        payload["other_port"] = json!(o);
    }
    output::emit(ctx.common.json, "browser-status", payload, |v| {
        println!("profile {}: in front", v["profile"].as_str().unwrap_or(""))
    });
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
    let (state, other) = state_words(&chrome::state(&p));
    payload["state"] = json!(state);
    if let Some(o) = other {
        payload["other_port"] = json!(o);
    }
    output::emit(ctx.common.json, "browser-status", payload, |v| output::kv(v, 0));
    Ok(())
}

/// A state in browser-status/v1's words, and the other port it runs on.
fn state_words(state: &State) -> (&'static str, Option<u16>) {
    match state {
        State::Ours => ("running", None),
        State::Stopped => ("stopped", None),
        State::PortTaken => ("port_taken", None),
        State::ElsewhereOpen(port) => ("open_elsewhere", *port),
    }
}
