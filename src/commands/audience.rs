//! `audience show|publish|unpublish`, `scopes list`, `branding show`.

use pk_cli_core::{confirm, output, CliError, Reason};
use serde_json::json;

use super::Ctx;
use crate::api;

/// The reason a publishing change is refused without `--owner-approved`.
pub const OWNER_DECISION: Reason = Reason::Provider("owner_decision");

pub fn show(ctx: &Ctx, project: &str) -> Result<(), CliError> {
    let mut console = ctx.console(Some(project))?;
    let a = api::audience(&mut console, project)?;
    output::emit_one(ctx.common.json, "audience", a.to_json(project));
    Ok(())
}

/// Publish (`publish`) or return to Testing. Refused (exit 6) without
/// `owner_approved`, before Chrome or the network is touched.
pub fn set_status(
    ctx: &Ctx,
    project: &str,
    publish: bool,
    owner_approved: bool,
    dry_run: bool,
    force: bool,
) -> Result<(), CliError> {
    let target = if publish { "in_production" } else { "testing" };
    if !owner_approved && !dry_run {
        return Err(CliError::ConfirmationRequired(format!(
            "changing {project}'s publishing status to {target} is the project owner's decision"
        ))
        .because(OWNER_DECISION)
        .with_remedy("pass --owner-approved once the owner has decided it; never on inference"));
    }
    if !dry_run {
        confirm::require_confirmable(
            force,
            ctx.common.interactive(),
            &format!("setting {project} to {target}"),
        )?;
    }
    let mut console = ctx.console(Some(project))?;
    let before = api::audience(&mut console, project)?;
    let already = before.published == publish;
    if already || dry_run {
        let payload = json!({
            "project": project,
            "dry_run": dry_run,
            "written": false,
            "publishing_status": before.status(),
            "would_become": if already { None } else { Some(target) },
        });
        output::emit_one(ctx.common.json, "audience-change", payload);
        return Ok(());
    }
    confirm::confirm(force, &format!("Set {project}'s publishing status to {target}?"))?;
    api::set_published(&mut console, project, publish)?;
    let after = api::audience(&mut console, project)?;
    if after.published != publish {
        return Err(CliError::Upstream(format!(
            "the console accepted the change, but {project} reads back as {}",
            after.status()
        )));
    }
    let payload = json!({ "project": project, "dry_run": false, "written": true, "publishing_status": after.status() });
    output::emit_one(ctx.common.json, "audience-change", payload);
    Ok(())
}

pub fn scopes(ctx: &Ctx, project: &str) -> Result<(), CliError> {
    let mut console = ctx.console(Some(project))?;
    let scopes = api::scopes(&mut console, project)?;
    let rows = scopes.iter().map(api::Scope::to_json).collect();
    output::emit_list(ctx.common.json, "scope", rows, &["scope", "sensitivity", "description"]);
    Ok(())
}

pub fn branding(ctx: &Ctx, project: &str) -> Result<(), CliError> {
    let mut console = ctx.console(Some(project))?;
    let b = api::branding(&mut console, project)?;
    output::emit_one(ctx.common.json, "branding", b.to_json(project));
    Ok(())
}
