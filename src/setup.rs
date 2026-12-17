//! The console setup forms share Chrome with the normal read commands.
//! Only form interaction needs Playwright. No client download or dialog text.
use super::{Ctx, ProjectArg, WriteArgs};
use clap::{Args, Subcommand};
use gconsole::{api, config::check_email, plan};
use pk_cli_core::{confirm, output, CliError};
use serde_json::{json, Value};
use std::process::{Command, Stdio};

#[derive(Debug, Subcommand)]
pub enum ProjectCmd {
    /// Let Google propose the project ID.
    Create {
        #[arg(long)]
        name: String,
        #[command(flatten)]
        write: WriteArgs,
    },
}
#[derive(Debug, Subcommand)]
pub enum ApiCmd {
    /// Enable services by name (for example drive.googleapis.com).
    Enable(Items),
}
#[derive(Debug, Subcommand)]
pub enum ConsentCmd {
    /// Fill the setup form. The owner accepts the policy and submits.
    Create(NewConsent),
}
#[derive(Debug, Args)]
pub struct Items {
    #[command(flatten)]
    pub project: ProjectArg,
    #[arg(required = true)]
    pub items: Vec<String>,
    #[command(flatten)]
    pub write: WriteArgs,
}
#[derive(Debug, Args)]
pub struct NewConsent {
    #[command(flatten)]
    pub project: ProjectArg,
    #[arg(long)]
    app_name: String,
    /// Support and contact address.
    #[arg(long)]
    email: String,
    /// Restrict to the organization (default External).
    #[arg(long)]
    internal: bool,
    #[command(flatten)]
    pub write: WriteArgs,
}
#[derive(Debug, Args)]
pub struct NewClient {
    #[command(flatten)]
    pub project: ProjectArg,
    #[arg(long="type",value_parser=["web","desktop"])]
    kind: String,
    #[arg(long)]
    name: String,
    #[arg(long)]
    origin: Vec<String>,
    #[arg(long)]
    redirect: Vec<String>,
    #[command(flatten)]
    pub write: WriteArgs,
}
pub enum Step<'a> {
    Project(&'a str),
    Api(&'a [String]),
    Consent(&'a NewConsent),
    Scopes(&'a [String]),
    Client(&'a NewClient),
}
fn name(s: &str) -> Result<(), CliError> {
    if s.trim().is_empty() || s.trim() != s || s.chars().any(char::is_control) {
        return Err(CliError::Usage(
            "give a nonempty name without surrounding whitespace".into(),
        ));
    }
    Ok(())
}
fn mismatch() -> CliError {
    CliError::Upstream("setup could not be verified. Check the console before trying again".into())
}

fn verify_client(rows: &[api::Client], a: &NewClient) -> Result<String, CliError> {
    let mut matches = rows.iter().filter(|c| c.display_name.as_deref() == Some(&a.name));
    let c = matches.next().ok_or_else(mismatch)?;
    let kind = if a.kind == "web" { "WEB" } else { "NATIVE_DESKTOP" };
    let same = |a: &[String], b: &[String]| {
        let mut x = a.to_vec();
        let mut y = b.to_vec();
        x.sort();
        y.sort();
        x == y
    };
    if matches.next().is_some()
        || c.client_id.is_empty()
        || c.kind.as_deref() != Some(kind)
        || !same(&c.origins, &a.origin)
        || !same(&c.redirect_uris, &a.redirect)
    {
        return Err(mismatch());
    }
    Ok(c.client_id.clone())
}

pub fn run(ctx: &Ctx, project: Option<&str>, step: Step, write: &WriteArgs) -> Result<(), CliError> {
    let (command, opts, mut rest) = match step {
        Step::Project(n) => {
            name(n)?;
            ("projectCreate", json!({"name":n}), vec![])
        }
        Step::Api(items) => {
            for svc in items {
                if !svc.ends_with(".googleapis.com")
                    || svc.split('.').any(|s| {
                        s.is_empty()
                            || !s
                                .bytes()
                                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                    })
                {
                    return Err(CliError::Usage(
                        "expected a service such as drive.googleapis.com".into(),
                    ));
                }
            }
            ("apiEnable", json!({}), items.to_vec())
        }
        Step::Consent(a) => {
            name(&a.app_name)?;
            check_email(&a.email)?;
            (
                "consentCreate",
                json!({"app-name":a.app_name,"email":a.email,"internal":a.internal}),
                vec![],
            )
        }
        Step::Scopes(items) => {
            for item in items {
                if item.is_empty() || item.contains([',', ';']) || item.chars().any(char::is_whitespace) {
                    return Err(CliError::Usage("give one scope per argument".into()));
                }
            }
            ("scopesAdd", json!({}), items.to_vec())
        }
        Step::Client(a) => {
            name(&a.name)?;
            if a.kind == "desktop" && (!a.origin.is_empty() || !a.redirect.is_empty()) {
                return Err(CliError::Usage("Desktop clients take no URIs".into()));
            }
            for o in &a.origin {
                plan::check_origin(o)?
            }
            for r in &a.redirect {
                plan::check_redirect(r)?
            }
            (
                "clientCreate",
                json!({"name":a.name,"type":a.kind,"origin":a.origin,"redirect":a.redirect}),
                vec![],
            )
        }
    };
    rest.sort();
    rest.dedup();
    let dry = write.dry_run;
    let p = project.unwrap_or_default();
    if !dry {
        confirm::require_confirmable(write.force, ctx.common.interactive(), command)?;
        confirm::confirm(write.force, &format!("Apply {command} {p} {opts} {rest:?}?"))?;
    }
    // Keep the duplicate check and submit together for concurrent invocations.
    #[cfg(unix)]
    let _lock = {
        use std::os::fd::AsRawFd;
        let dir = ctx.profile()?.dir;
        if dir.exists() {
            let file = std::fs::File::open(dir).map_err(|_| CliError::Auth("cannot open Chrome profile".into()))?;
            // SAFETY: file owns this descriptor until the guard drops.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                return Err(CliError::Usage("cannot lock this profile for setup".into()));
            }
            Some(file)
        } else {
            None
        }
    };
    let mut console = ctx.console(project)?;
    if let Step::Client(a) = step {
        if api::clients(&mut console, p)?
            .iter()
            .any(|c| c.display_name.as_deref() == Some(&a.name))
        {
            return Err(CliError::Usage("a client with that name already exists".into()));
        }
    }
    if let Step::Scopes(_) = step {
        let before = api::scopes(&mut console, p)?;
        rest.retain(|s| !before.iter().any(|c| &c.scope == s));
    }
    let mut result = json!({"command":command,"project":project,"dry_run":dry,"options":opts,"items":rest});
    if !matches!(step, Step::Scopes(_)) || !rest.is_empty() {
        let form = form(
            &json!({"command":command,"opts":opts,"project":project,"account":console.account,"port":console.running.port(),"rest":rest,"dry":dry}),
        )?;
        match step {
            Step::Project(_) => {
                let id = form["project"].as_str().ok_or_else(mismatch)?;
                if !dry && form["created"] != true {
                    return Err(mismatch());
                }
                result["project"] = json!(gconsole::config::project_id(id).map_err(|_| mismatch())?);
            }
            Step::Api(_) => {
                let rows = form["apis"].as_array().ok_or_else(mismatch)?;
                if rows.len() != rest.len()
                    || !rows.iter().zip(&rest).all(|(row, svc)| {
                        row["service"].as_str() == Some(svc)
                            && (row["enabled"] == true || (dry && row["would_enable"] == true))
                    })
                {
                    return Err(mismatch());
                }
                result["apis"] = json!(rows);
            }
            Step::Client(a) if !dry => {
                result["client_id"] = json!(verify_client(
                    &api::clients(&mut console, p).map_err(|_| mismatch())?,
                    a
                )?)
            }
            Step::Scopes(items) if !dry => {
                let after = api::scopes(&mut console, p).map_err(|_| mismatch())?;
                if !items.iter().all(|s| after.iter().any(|c| &c.scope == s)) {
                    return Err(mismatch());
                }
            }
            Step::Consent(a) if !dry || form["existing"] == true => {
                let info = api::brand_info(&mut console, p).map_err(|_| mismatch())?;
                let b = api::branding_of(&info);
                let want = if a.internal { "internal" } else { "external" };
                if api::audience_of(&info, None).user_type != want
                    || b.app_name.as_ref() != Some(&a.app_name)
                    || !b.support_email.is_some_and(|e| e.eq_ignore_ascii_case(&a.email))
                {
                    return Err(mismatch());
                }
                result["existing"] = json!(form["existing"] == true);
            }
            _ => {}
        }
    }
    output::emit_one(ctx.common.json, "console-setup", result);
    Ok(())
}

fn form(request: &Value) -> Result<Value, CliError> {
    let unavailable = || CliError::Auth("setup needs Node 22, PLAYWRIGHT_DIR and a signed-in profile".into());
    if request["command"] == "consentCreate" && request["dry"] == false {
        eprintln!("If setup opens the policy step, review the terms and press Create in Chrome within 15 minutes.");
    }
    let mut child = Command::new("node")
        .args([
            "--input-type=module",
            "-e",
            concat!(include_str!("setup.mjs"), "\nawait main();"),
        ])
        .stderr(Stdio::null())
        .env_remove("NODE_DEBUG")
        .env_remove("DEBUG")
        .env_remove("PWDEBUG")
        .env_remove("NODE_OPTIONS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| unavailable())?;
    serde_json::to_writer(child.stdin.take().unwrap(), request).map_err(|_| unavailable())?;
    let out = child.wait_with_output().map_err(|_| mismatch())?;
    match out.status.code() {
        Some(0) => serde_json::from_slice(&out.stdout).map_err(|_| mismatch()),
        Some(2) => Err(CliError::Usage(
            "project name already used or support address unavailable".into(),
        )),
        Some(3) => Err(unavailable()),
        Some(4) => Err(CliError::NotFound(
            "expected console form or control unavailable".into(),
        )),
        _ => Err(mismatch()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_back_requires_one_matching_client() {
        let fixture: Value = serde_json::from_str(include_str!("../tests/fixtures/clients_list.json")).unwrap();
        let row = api::Client::from_json(&fixture["clients"][0]).unwrap();
        let mut a = NewClient {
            project: ProjectArg { project: None },
            write: WriteArgs {
                dry_run: false,
                force: true,
            },
            name: "Demo web client".into(),
            kind: "web".into(),
            origin: vec!["https://demo.example.org".into()],
            redirect: vec!["https://demo.example.org/callback".into()],
        };
        assert!(verify_client(&[], &a).is_err());
        assert!(verify_client(&[row.clone(), row.clone()], &a).is_err());
        assert_eq!(verify_client(std::slice::from_ref(&row), &a).unwrap(), row.client_id);
        a.redirect.clear();
        assert!(verify_client(&[row], &a).is_err());
    }
}
