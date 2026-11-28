//! `test-users list|add|remove`.

use pk_cli_core::{confirm, output, CliError};
use serde_json::{json, Value};

use super::Ctx;
use crate::api;
use crate::config::check_email;
use crate::plan::{self, Plan};

pub fn list(ctx: &Ctx, project: &str) -> Result<(), CliError> {
    let mut console = ctx.console(Some(project))?;
    let users = api::test_users(&mut console, project)?;
    let rows = users.iter().map(|u| json!({ "email": u })).collect();
    output::emit_list(ctx.common.json, "test-user", rows, &["email"]);
    Ok(())
}

/// Add (`add`) or remove `emails`, then read the list back and require that
/// it shows the change.
pub fn change(
    ctx: &Ctx,
    project: &str,
    emails: &[String],
    add: bool,
    dry_run: bool,
    force: bool,
) -> Result<(), CliError> {
    for e in emails {
        check_email(e)?;
    }
    let verb = if add { "adding" } else { "removing" };
    if !dry_run {
        confirm::require_confirmable(
            force,
            ctx.common.interactive(),
            &format!("{verb} test users of {project}"),
        )?;
    }
    let mut console = ctx.console(Some(project))?;
    let current = api::test_users(&mut console, project)?;
    let p = plan::plan(&current, emails, add, plan::lowercase);
    if add {
        let unknown = api::not_accounts(&mut console, &p.changes)?;
        if !unknown.is_empty() {
            return Err(CliError::Usage(format!(
                "not a Google account: {}. A test user must be a Google Account, Google Workspace or Cloud Identity account",
                unknown.join(", ")
            )));
        }
    }
    if p.is_noop() || dry_run {
        return emit(ctx, project, add, dry_run, &p, &current, false);
    }
    if add && p.result.len() > api::TEST_USER_CAP {
        return Err(CliError::Usage(format!(
            "{project} would have {} test users; Google allows at most {}",
            p.result.len(),
            api::TEST_USER_CAP
        )));
    }
    confirm::confirm(
        force,
        &format!(
            "{} {} as test users of {project}?",
            if add { "Add" } else { "Remove" },
            p.changes.join(", ")
        ),
    )?;
    api::set_test_users(&mut console, project, &p.result)?;
    let after = api::test_users(&mut console, project)?;
    verify(&after, &p, add)?;
    emit(ctx, project, add, false, &p, &after, true)
}

/// The read-back holds every added address, and none removed.
fn verify(after: &[String], p: &Plan, add: bool) -> Result<(), CliError> {
    let has = |e: &String| after.iter().any(|a| a.eq_ignore_ascii_case(e));
    let wrong: Vec<&String> = p.changes.iter().filter(|e| has(e) != add).collect();
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(CliError::Upstream(format!(
            "the console accepted the change, but reading the test users back {} {}",
            if add { "does not show" } else { "still shows" },
            wrong.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        )))
    }
}

fn emit(
    ctx: &Ctx,
    project: &str,
    add: bool,
    dry_run: bool,
    p: &Plan,
    users: &[String],
    written: bool,
) -> Result<(), CliError> {
    let key = if add { "added" } else { "removed" };
    let payload = json!({
        "project": project,
        "dry_run": dry_run,
        "written": written,
        key: p.changes,
        if add { "already_present" } else { "already_absent" }: p.unchanged,
        "test_users": if dry_run { p.result.clone() } else { users.to_vec() },
    });
    output::emit(ctx.common.json, "test-user-change", payload, |v: &Value| {
        let changes = v[key].as_array().map(Vec::len).unwrap_or(0);
        if dry_run {
            println!(
                "dry run: would {} {changes} test user(s) of {project}",
                if add { "add" } else { "remove" }
            );
        } else if written {
            println!("{key} {changes} test user(s) of {project}; read back and verified");
        } else {
            println!("nothing to change for {project}");
        }
        for u in v["test_users"].as_array().into_iter().flatten() {
            println!("  {}", u.as_str().unwrap_or(""));
        }
    });
    Ok(())
}
