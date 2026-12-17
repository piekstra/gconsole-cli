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
    /// Output: console-setup/v1.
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
    /// Output: console-setup/v1.
    Enable(Items),
}
#[derive(Debug, Subcommand)]
pub enum ConsentCmd {
    /// Fill the setup form. The owner accepts the policy and submits.
    /// Output: console-setup/v1.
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
    #[arg(long = "support-email", alias = "email")]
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

fn plan_step(step: &Step<'_>) -> Result<(&'static str, Value, Vec<String>), CliError> {
    let (command, opts, mut rest) = match *step {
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
                json!({"app_name":a.app_name,"support_email":a.email,"internal":a.internal}),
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
    Ok((command, opts, rest))
}

fn consent_matches(info: &Value, app: &str, email: &str, internal: bool) -> bool {
    let brand = api::branding_of(info);
    api::audience_of(info, None).user_type == if internal { "internal" } else { "external" }
        && brand.app_name.as_deref() == Some(app)
        && brand.support_email.is_some_and(|e| e.eq_ignore_ascii_case(email))
}
fn includes_scopes(after: &[api::Scope], items: &[String]) -> bool {
    items.iter().all(|s| after.iter().any(|c| &c.scope == s))
}

pub fn run(ctx: &Ctx, project: Option<&str>, step: Step, write: &WriteArgs) -> Result<(), CliError> {
    let (command, opts, mut rest) = plan_step(&step)?;
    let dry = write.dry_run;
    let p = project.unwrap_or_default();
    if !dry {
        let prompt = match step {
            Step::Project(n) => format!("Create project {n}?"),
            Step::Api(_) => format!("Enable {} on {p}?", rest.join(", ")),
            Step::Consent(a) => format!(
                "Set up {} on {p} with {} for {} users?",
                a.app_name,
                a.email,
                if a.internal { "internal" } else { "external" }
            ),
            Step::Scopes(_) => format!("Add {} to {p}?", rest.join(", ")),
            Step::Client(a) => format!(
                "Create {} client {} on {p} with origins [{}] and redirects [{}] without saving the secret?",
                a.kind,
                a.name,
                a.origin.join(", "),
                a.redirect.join(", ")
            ),
        };
        confirm::require_confirmable(write.force, ctx.common.interactive(), &prompt)?;
        confirm::confirm(write.force, &prompt)?;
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
                if !includes_scopes(&after, items) {
                    return Err(mismatch());
                }
            }
            Step::Consent(a) if !dry || form["existing"] == true => {
                let info = api::brand_info(&mut console, p).map_err(|_| mismatch())?;
                if !consent_matches(&info, &a.app_name, &a.email, a.internal) {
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
    if serde_json::to_writer(child.stdin.take().expect("stdin is piped"), request).is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return Err(unavailable());
    }
    let out = child.wait_with_output().map_err(|_| mismatch())?;
    decode(out.status.code(), &out.stdout, request["command"] == "projectCreate")
}

fn unavailable() -> CliError {
    CliError::Usage("setup needs Node 22 and an absolute PLAYWRIGHT_DIR containing Playwright".into())
}

fn decode(code: Option<i32>, bytes: &[u8], project: bool) -> Result<Value, CliError> {
    match code {
        Some(0) => serde_json::from_slice(bytes).map_err(|_| mismatch()),
        Some(2) if project => Err(CliError::Usage(
            "a project with that name already exists. Check the resource manager for its ID".into(),
        )),
        Some(2) => Err(CliError::Usage(
            "the support address is unavailable for this account".into(),
        )),
        Some(3) => Err(CliError::Auth("sign in to the console again".into())),
        Some(4) => Err(CliError::Upstream(
            "expected console form or control unavailable".into(),
        )),
        Some(8) => Err(unavailable()),
        _ if project => Err(CliError::Upstream(
            "the project may still appear. Do not submit again. Check the project list or use --dry-run later".into(),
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
        a.kind = "desktop".into();
        assert!(plan_step(&Step::Client(&a)).is_err());
        a.kind = "web".into();
        a.redirect.clear();
        assert!(verify_client(&[row], &a).is_err());
    }
}

#[cfg(test)]
mod guards {
    use super::*;
    #[test]
    fn inputs() {
        for n in ["", " ", " name", "a\nb"] {
            assert!(name(n).is_err())
        }
        assert!(name("Example app").is_ok());
        for (value, ok) in [
            ("drive.googleapis.com", true),
            ("bad..googleapis.com", false),
            ("bad.example", false),
        ] {
            assert_eq!(plan_step(&Step::Api(&[value.into()])).is_ok(), ok);
        }
        for (value, ok) in [("openid", true), ("a b", false), ("a,b", false), ("", false)] {
            assert_eq!(plan_step(&Step::Scopes(&[value.into()])).is_ok(), ok);
        }
    }
    #[test]
    fn reads() {
        let info = json!({"brand":{"displayName":"Demo","supportEmail":"Owner@example.org"},"brandPolicy":{"visibility":"EXTERNAL"}});
        assert!(consent_matches(&info, "Demo", "owner@example.org", false));
        assert!(!consent_matches(&info, "Demo", "owner@example.org", true));
        assert!(!consent_matches(&info, "Demo", "other@example.org", false));
        assert!(!consent_matches(&info, "Other", "owner@example.org", false));
        let rows = [api::Scope {
            scope: "openid".into(),
            description: None,
            sensitivity: None,
        }];
        assert!(includes_scopes(&rows, &["openid".into()]));
        assert!(!includes_scopes(&rows, &["id".into()]));
    }
    #[test]
    fn helper_errors() {
        for (code, exit) in [(2, 2), (3, 3), (4, 5), (5, 5), (8, 2)] {
            assert_eq!(decode(Some(code), b"", false).unwrap_err().exit_code(), exit);
        }
        assert!(decode(Some(5), b"", true)
            .unwrap_err()
            .to_string()
            .contains("Do not submit"));
    }
}
