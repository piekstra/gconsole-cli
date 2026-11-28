//! `clients list|show`, `clients origins add|remove`, `clients redirects
//! add|remove`. Never a secret: the page removes every secret field before
//! the CLI sees a client (`console.rs`).

use pk_cli_core::{confirm, output, resolve, CliError};
use serde_json::{json, Value};

use super::Ctx;
use crate::api::{self, Client};
use crate::plan;

/// Which list of a Web client a write changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Origins,
    Redirects,
}

impl Field {
    fn noun(self) -> &'static str {
        match self {
            Field::Origins => "JavaScript origins",
            Field::Redirects => "redirect URIs",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Field::Origins => "origins",
            Field::Redirects => "redirect_uris",
        }
    }

    fn of(self, c: &Client) -> &[String] {
        match self {
            Field::Origins => &c.origins,
            Field::Redirects => &c.redirect_uris,
        }
    }
}

pub fn list(ctx: &Ctx, project: &str) -> Result<(), CliError> {
    let mut console = ctx.console(Some(project))?;
    let clients = api::clients(&mut console, project)?;
    let rows = clients.iter().map(Client::to_json).collect();
    output::emit_list(
        ctx.common.json,
        "oauth-client",
        rows,
        &["client_id", "name", "type", "origins", "redirect_uris"],
    );
    Ok(())
}

pub fn show(ctx: &Ctx, project: &str, query: &str) -> Result<(), CliError> {
    let mut console = ctx.console(Some(project))?;
    let clients = api::clients(&mut console, project)?;
    let c = find(&clients, query)?;
    output::emit_one(ctx.common.json, "oauth-client", c.to_json());
    Ok(())
}

/// A client by id, or a unique part of its id or name.
fn find<'a>(clients: &'a [Client], query: &str) -> Result<&'a Client, CliError> {
    resolve::pick(
        clients,
        query,
        |c| vec![c.client_id.clone()],
        |c| c.display_name.as_deref().unwrap_or(&c.client_id),
        "OAuth client",
    )
}

#[allow(clippy::too_many_arguments)]
pub fn change(
    ctx: &Ctx,
    project: &str,
    query: &str,
    field: Field,
    uris: &[String],
    add: bool,
    dry_run: bool,
    force: bool,
) -> Result<(), CliError> {
    for u in uris {
        match field {
            Field::Origins => plan::check_origin(u)?,
            Field::Redirects => plan::check_redirect(u)?,
        }
    }
    let verb = if add { "adding" } else { "removing" };
    if !dry_run {
        confirm::require_confirmable(
            force,
            ctx.common.interactive(),
            &format!("{verb} {} of a client", field.noun()),
        )?;
    }
    let mut console = ctx.console(Some(project))?;
    let clients = api::clients(&mut console, project)?;
    let client = find(&clients, query)?.clone();
    if client.kind.as_deref().is_some_and(|k| k != "WEB") {
        return Err(CliError::Usage(format!(
            "client {} is a {} client; only Web clients have {}",
            client.client_id,
            client.kind.as_deref().unwrap_or("?"),
            field.noun()
        )));
    }
    let p = plan::plan(field.of(&client), uris, add, plan::exact);
    let emit = |after: &Client, written: bool| {
        let key = if add { "added" } else { "removed" };
        let mut payload = json!({
            "project": project,
            "client_id": after.client_id,
            "field": field.key(),
            "dry_run": dry_run,
            "written": written,
            key: p.changes,
            if add { "already_present" } else { "already_absent" }: p.unchanged,
        });
        payload[field.key()] = json!(if dry_run {
            p.result.clone()
        } else {
            field.of(after).to_vec()
        });
        output::emit(ctx.common.json, "oauth-client-change", payload, |v: &Value| {
            let n = v[key].as_array().map(Vec::len).unwrap_or(0);
            if dry_run {
                println!(
                    "dry run: would {} {n} of {}'s {}",
                    if add { "add" } else { "remove" },
                    after.client_id,
                    field.noun()
                );
            } else if written {
                println!(
                    "{key} {n} of {}'s {}; read back and verified",
                    after.client_id,
                    field.noun()
                );
            } else {
                println!("nothing to change for {}", after.client_id);
            }
            for u in v[field.key()].as_array().into_iter().flatten() {
                println!("  {}", u.as_str().unwrap_or(""));
            }
        });
    };
    if p.is_noop() || dry_run {
        emit(&client, false);
        return Ok(());
    }
    confirm::confirm(
        force,
        &format!(
            "{} {} {} {}'s {}?",
            if add { "Add" } else { "Remove" },
            p.changes.join(", "),
            if add { "to" } else { "from" },
            client.client_id,
            field.noun()
        ),
    )?;
    let mut updated = client.clone();
    match field {
        Field::Origins => updated.origins = p.result.clone(),
        Field::Redirects => updated.redirect_uris = p.result.clone(),
    }
    api::update_client(&mut console, project, &updated)?;
    let after = api::clients(&mut console, project)?
        .into_iter()
        .find(|c| c.client_id == client.client_id)
        .ok_or_else(|| CliError::Upstream(format!("client {} is gone after the write", client.client_id)))?;
    let wrong: Vec<&String> = p
        .changes
        .iter()
        .filter(|u| field.of(&after).contains(u) != add)
        .collect();
    if !wrong.is_empty() {
        return Err(CliError::Upstream(format!(
            "the console accepted the change, but reading the client back {} {}",
            if add { "does not show" } else { "still shows" },
            wrong.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        )));
    }
    emit(&after, true);
    if !ctx.common.quiet {
        eprintln!("Google can take 5 minutes to a few hours to apply a client change; test sign-in after that.");
    }
    Ok(())
}
