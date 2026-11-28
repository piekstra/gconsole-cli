//! `auth login|status|logout`: the owner's sign-in in the profile's Chrome.

use std::path::Path;
use std::time::{Duration, Instant};

use pk_cli_core::{confirm, output, CliError};
use serde_json::{json, Value};

use super::Ctx;
use crate::chrome::{self, Running};
use crate::console;
use crate::page::Tab;
use crate::profile::Profile;

/// How often the sign-in tab's address is read while the owner signs in.
const WATCH_EVERY: Duration = Duration::from_secs(2);

/// Open the profile's window on the console as the account, wait for the
/// owner to sign in (reading only the tab's address, never the page), and
/// record the account for the profile.
pub fn login(ctx: &mut Ctx, dir: Option<&Path>, wait: Duration, keep_open: bool) -> Result<(), CliError> {
    let account = ctx
        .account_flag
        .clone()
        .or_else(|| ctx.cfg.account(&ctx.profile_name))
        .ok_or_else(|| CliError::Usage("name the Google account to sign in: --account <email>".into()))?;
    if wait.is_zero() {
        return Err(CliError::Usage("--wait must be at least 1 minute".into()));
    }
    let name = ctx.profile_name.clone();
    if let Some(d) = dir {
        let p = Profile::resolve(&name, d, None)?;
        ctx.cfg.profiles.entry(name.clone()).or_default().dir = Some(p.dir);
    }
    let profile = ctx.cfg.profile(&name)?;
    profile.ensure()?;

    let mut running = Running::ensure_with(&profile, true)?;
    let mut tab = Tab::open_visible(running.port())?;
    tab.close_blank_others()?;
    tab.navigate(
        &console::console_url("/welcome", None, &account),
        Duration::from_secs(45),
    )?;

    let mut href = tab.address()?.unwrap_or_default();
    if !console::is_console(&href) {
        ctx.note(&format!(
            "Sign in as {account} in the Chrome window that opened (profile {name}). Waiting up to {} min; only the tab's address is read.",
            wait.as_secs() / 60
        ));
        let deadline = Instant::now() + wait;
        loop {
            std::thread::sleep(WATCH_EVERY);
            match tab.address()? {
                Some(h) => href = h,
                None => {
                    return Err(CliError::Auth(
                        "the sign-in tab was closed before sign-in finished".into(),
                    ))
                }
            }
            if console::is_console(&href) {
                break;
            }
            if Instant::now() >= deadline {
                return Err(CliError::Auth(format!(
                    "not signed in after {} min; the window is closed. Run the same command again to retry",
                    wait.as_secs() / 60
                )));
            }
        }
    }

    let entry = ctx.cfg.profiles.entry(name.clone()).or_default();
    entry.account = Some(account.clone());
    if ctx.cfg.default_profile.is_none() && ctx.cfg.profiles.len() == 1 {
        ctx.cfg.default_profile = Some(name.clone());
    }
    ctx.store.save(&ctx.cfg)?;

    if keep_open {
        running.keep_open();
        ctx.note(&format!(
            "Chrome stays open on port {}: anything on this machine can drive it until `gconsole browser stop --profile {name}`.",
            profile.port
        ));
    } else {
        tab.close();
    }
    let payload = json!({
        "stored": true,
        "verified": true,
        "profile": name,
        "account": account,
    });
    output::emit(ctx.common.json, "auth-login", payload, |v| {
        println!(
            "signed in as {} in profile {}",
            v["account"].as_str().unwrap_or(""),
            v["profile"].as_str().unwrap_or("")
        );
    });
    Ok(())
}

/// `auth-status/v1`: the profile's folder, its account, and (unless
/// `offline`) whether the console loads signed in.
pub fn status(ctx: &Ctx, offline: bool) -> Result<(), CliError> {
    let profile = ctx.profile()?;
    let account = ctx.account().ok();
    let kept = profile.exists();
    let mut session_valid: Option<bool> = None;
    if !offline && kept && account.is_some() {
        match ctx.console(None) {
            Ok(c) => {
                session_valid = Some(true);
                drop(c);
            }
            Err(e) if e.is_auth() => session_valid = Some(false),
            Err(e) => {
                if !ctx.common.quiet {
                    eprintln!("warning: could not check the session: {e}");
                }
            }
        }
    }
    let authenticated = session_valid.unwrap_or(kept && account.is_some());
    let mut payload = json!({
        "required": true,
        "authenticated": authenticated,
        "method": "browser-session",
    });
    if let Some(a) = &account {
        payload["username"] = json!(a);
    }
    payload["browser_profile"] = json!(kept);
    if let Some(v) = session_valid {
        payload["session_valid"] = json!(v);
    }
    payload["profile"] = json!(profile.name);
    payload["dir"] = json!(profile.dir);
    payload["port"] = json!(profile.port);
    output::emit(ctx.common.json, "auth-status", payload, |v| output::kv(v, 0));
    Ok(())
}

/// Stop the profile's Chrome and remove its folder (signing it out); with
/// `forget`, also drop the profile from the config.
pub fn logout(ctx: &mut Ctx, forget: bool, force: bool) -> Result<(), CliError> {
    let profile = ctx.profile()?;
    let what = format!(
        "removing profile {}'s browser folder {} signs it out of Google",
        profile.name,
        profile.dir.display()
    );
    confirm::require_confirmable(force, ctx.common.interactive(), &what)?;
    let removing = profile.exists();
    if removing {
        check_is_chrome_profile(&profile.dir)?;
        confirm::confirm(force, &format!("Remove {}?", profile.dir.display()))?;
    }
    chrome::stop(&profile)?;
    if removing {
        std::fs::remove_dir_all(&profile.dir)
            .map_err(|e| CliError::Other(format!("removing {}: {e}", profile.dir.display())))?;
    }
    if forget {
        ctx.cfg.profiles.remove(&profile.name);
        if ctx.cfg.default_profile.as_deref() == Some(profile.name.as_str()) {
            ctx.cfg.default_profile = None;
        }
        ctx.store.save(&ctx.cfg)?;
    }
    let payload = json!({ "profile": profile.name, "removed": removing, "forgotten": forget });
    output::emit(ctx.common.json, "auth-logout", payload, |v: &Value| {
        println!(
            "profile {}: {}{}",
            v["profile"].as_str().unwrap_or(""),
            if removing {
                "browser folder removed"
            } else {
                "no browser folder"
            },
            if forget { "; configuration removed" } else { "" }
        );
    });
    Ok(())
}

/// Refuse to remove a folder that is not empty and holds no Chrome
/// profile, in case the config names the wrong one.
fn check_is_chrome_profile(dir: &Path) -> Result<(), CliError> {
    let empty = std::fs::read_dir(dir).map(|mut d| d.next().is_none()).unwrap_or(false);
    if empty || dir.join("Local State").is_file() {
        Ok(())
    } else {
        Err(CliError::Usage(format!(
            "{} does not look like a Chrome profile (no Local State): not removing it",
            dir.display()
        )))
    }
}
