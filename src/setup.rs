//! The console setup forms share Chrome with the normal read commands.
//! Only form interaction needs Playwright. No client download or dialog text.
use super::{Ctx, ProjectArg, WriteArgs};
use clap::{Args, Subcommand};
use gconsole::{api, config::check_email, plan};
use pk_cli_core::{confirm, output, CliError};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Subcommand)]
pub enum ProjectCmd {
    /// Let Google propose the project ID.
    /// Output: console-setup/v1.
    Create {
        /// Project display name, up to 100 UTF-8 bytes.
        #[arg(long)]
        name: String,
        /// Verify an earlier submission and clear its marker without creating anything.
        #[arg(long, conflicts_with = "dry_run")]
        reconcile: bool,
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
    /// Client display name, up to 100 UTF-8 bytes.
    #[arg(long)]
    name: String,
    /// Verify an earlier submission and clear its marker without creating anything.
    #[arg(long, conflicts_with = "dry_run")]
    reconcile: bool,
    #[arg(long)]
    origin: Vec<String>,
    #[arg(long)]
    redirect: Vec<String>,
    #[command(flatten)]
    pub write: WriteArgs,
}
pub enum Step<'a> {
    Project(&'a str, bool),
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
        Step::Project(n, _) => {
            name(n)?;
            ("projectCreate", json!({"name":n}), vec![])
        }
        Step::Api(items) => {
            for svc in items {
                if svc.len() > 253
                    || !svc.ends_with(".googleapis.com")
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
        && brand.developer_contacts.iter().any(|v| v.eq_ignore_ascii_case(email))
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
            Step::Project(n, true) => format!("Verify project {n} and clear its pending marker?"),
            Step::Client(a) if a.reconcile => format!("Verify client {} on {p} and clear its pending marker?", a.name),
            Step::Project(n, _) => format!("Create project {n}?"),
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
    // The policy agreement is the owner's click, in the window.
    let show = match step {
        Step::Consent(_) if !dry => gconsole::chrome::Show::Window,
        _ => gconsole::chrome::Show::Nothing,
    };
    let mut console = ctx.console_showing(project, show)?;
    let mut result = json!({"command":command,"project":project,"dry_run":dry,"options":opts,"items":rest});
    let mut marker = None;
    let mut proposed = None;
    if let Step::Project(n, reconcile) = step {
        let path = client_marker(&ctx.profile()?.dir, "project", n)?.with_extension("project");
        if path.try_exists().map_err(|_| mismatch())? {
            let id = fs::read_to_string(&path).map_err(|_| pending_project(&path))?;
            proposed = Some(gconsole::config::project_id(&id).map_err(|_| pending_project(&path))?);
            if !dry && !reconcile {
                return Err(pending_project(&path));
            }
        } else if reconcile {
            return Err(CliError::Usage("no pending project to reconcile".into()));
        }
        marker = Some(path);
    }
    if let Step::Client(a) = step {
        let pending = client_marker(&ctx.profile()?.dir, p, &a.name)?;
        let clients = api::setup_clients(&mut console, p)?;
        if pending.try_exists().map_err(|_| uncertain_client(&pending))? {
            if !dry && !a.reconcile {
                return Err(uncertain_client(&pending));
            }
            result["client_id"] = json!(verify_client(&clients, a).map_err(|_| uncertain_client(&pending))?);
            finish_pending(&pending, dry, &mut result)?;
            output::emit_one(ctx.common.json, "console-setup", result);
            return Ok(());
        }
        if a.reconcile {
            return Err(CliError::Usage("no pending client to reconcile".into()));
        }
        if clients.iter().any(|c| c.display_name.as_deref() == Some(&a.name)) {
            return Err(CliError::Usage(
                "a client with that name already exists. Use clients show to inspect it".into(),
            ));
        }
        marker = Some(pending);
    }
    if let Step::Scopes(_) = step {
        let before = api::scopes(&mut console, p)?;
        rest.retain(|s| !before.iter().any(|c| &c.scope == s));
    }
    result["items"] = json!(rest);
    if !matches!(step, Step::Scopes(_)) || !rest.is_empty() {
        let mut request = json!({"command":command,"opts":opts,"project":project,"account":console.account,
            "port":console.running.port(),"profile":console.running.profile.name.as_str(),"rest":rest,"dry":dry,"marker":marker,"proposed":proposed});
        let form = if matches!(step, Step::Api(_)) {
            enable_services(&mut request, &rest, form)?
        } else {
            form(&request).map_err(|error| match &marker {
                Some(path) if path.exists() && matches!(step, Step::Project(..)) => pending_project(path),
                Some(path) if path.exists() => uncertain_client(path),
                _ => error,
            })?
        };
        match step {
            Step::Project(..) => {
                let id = form["project"].as_str().ok_or_else(mismatch)?;
                if proposed
                    .as_deref()
                    .is_some_and(|expected| expected != id || form["reconciled"] != true)
                {
                    return Err(mismatch());
                }
                if !dry && proposed.is_none() && form["created"] != true {
                    return Err(mismatch());
                }
                result["project"] = json!(gconsole::config::project_id(id).map_err(|_| mismatch())?);
                let path = marker.as_deref().expect("project reservation");
                if proposed.is_some() {
                    finish_pending(path, dry, &mut result)?;
                } else if !dry {
                    fs::remove_file(path).map_err(|_| pending_project(path))?;
                }
            }
            Step::Api(_) => result["apis"] = form["apis"].clone(),
            Step::Client(a) if !dry => {
                let pending = marker.as_deref().expect("clients reserve a name");
                let mut rows = api::setup_clients(&mut console, p).map_err(|_| uncertain_client(pending))?;
                for delay in [2, 4, 8] {
                    if rows.iter().any(|c| c.display_name.as_deref() == Some(&a.name)) {
                        break;
                    }
                    std::thread::sleep(Duration::from_secs(delay));
                    rows = api::setup_clients(&mut console, p).map_err(|_| uncertain_client(pending))?;
                }
                result["client_id"] = json!(verify_client(&rows, a).map_err(|_| uncertain_client(pending))?);
                fs::remove_file(pending).map_err(|_| uncertain_client(pending))?;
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
                    if form["existing"] == true {
                        return Err(CliError::Usage("the existing consent screen differs. Inspect branding show and audience show. Use branding set for supported edits".into()));
                    }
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
        eprintln!("If setup opens the policy step, the owner reviews the terms and presses Create in Chrome within 15 minutes. The window stays behind the others: `gconsole --profile {} browser front` brings it forward when they are ready.", request["profile"].as_str().unwrap_or("<name>"));
    }
    let base = runtime()?;
    let tab = gconsole::page::Tab::open(request["port"].as_u64().ok_or_else(mismatch)? as u16)?;
    let mut request = request.clone();
    request["target"] = json!(tab.target_id());
    let _cleanup = gconsole::chrome::SetupTab::register(tab)?;
    let _helper = gconsole::chrome::helper_guard()?;
    let child = Command::new(base.join("bin/node"))
        .env_clear()
        .env("PLAYWRIGHT_DIR", &base)
        .current_dir(&base)
        .args([
            "--input-type=module",
            "-e",
            concat!(include_str!("setup.mjs"), "\nawait main();"),
        ])
        .stderr(Stdio::null())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| unavailable())?;
    let seconds = match request["command"].as_str() {
        Some("consentCreate") => 1080,
        Some("scopesAdd") => 180 + 60 * request["rest"].as_array().map_or(0, Vec::len) as u64,
        Some("projectCreate") => 360,
        _ => 240,
    };
    let out = bounded(child, Duration::from_secs(seconds), request.clone()).map_err(|_| {
        CliError::Upstream(
            "setup timed out or stopped. The write may have succeeded. Do not repeat it until verified in the console"
                .into(),
        )
    })?;
    decode(out.status.code(), &out.stdout, request["command"] == "projectCreate")
}

fn unavailable() -> CliError {
    CliError::Usage("setup requires a private gconsole-runtime with Node 22+ and playwright-core. See README".into())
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
            reconcile: false,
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
        let info = json!({"brand":{"displayName":"Demo","supportEmail":"Owner@example.org"},"brandPolicy":{"visibility":"EXTERNAL","developerEmails":["OWNER@example.org"]}});
        assert!(consent_matches(&info, "Demo", "owner@example.org", false));
        assert!(!consent_matches(&info, "Demo", "owner@example.org", true));
        assert!(!consent_matches(&info, "Demo", "other@example.org", false));
        assert!(!consent_matches(&info, "Other", "owner@example.org", false));
        let mut other = info.clone();
        other["brandPolicy"]["developerEmails"] = json!(["other@example.org"]);
        assert!(!consent_matches(&other, "Demo", "owner@example.org", false));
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

fn client_marker(dir: &Path, project: &str, name: &str) -> Result<PathBuf, CliError> {
    use std::fmt::Write;
    if name.len() > 100 {
        return Err(CliError::Usage("client name exceeds 100 bytes".into()));
    }
    let mut key = format!(".pending-{project}-");
    for byte in name.bytes() {
        write!(key, "{byte:02x}").expect("string write")
    }
    Ok(dir.join(key))
}
fn uncertain_client(path: &Path) -> CliError {
    CliError::Upstream(format!("creation is unresolved. Check clients list. If the client appears, preview it with --dry-run and verify with --reconcile. Only after confirming it was never created, remove the empty marker {}",path.display()))
}
fn enable_services(
    request: &mut Value,
    services: &[String],
    mut call: impl FnMut(&Value) -> Result<Value, CliError>,
) -> Result<Value, CliError> {
    let mut rows = vec![];
    for (i, service) in services.iter().enumerate() {
        request["rest"] = json!([service]);
        let next = call(request).and_then(|v| {
            let row = &v["apis"][0];
            if row["service"] != *service
                || !(row["enabled"] == true || request["dry"] == true && row["would_enable"] == true)
            {
                return Err(mismatch());
            }
            Ok(row.clone())
        });
        match next {
            Ok(row) => rows.push(row),
            Err(_) if request["dry"] == false && rows.iter().any(|row| row["already"] != true) => {
                return Err(CliError::Upstream(format!(
                    "could not verify {service}. Verified {}",
                    services[..i].join(", ")
                ))
                .because(pk_cli_core::Reason::Provider("partial_application"))
                .with_remedy("check remaining services with api enable --dry-run"))
            }
            Err(e) => return Err(e),
        }
    }
    Ok(json!({"apis":rows}))
}

fn pending_project(path: &Path) -> CliError {
    CliError::Upstream(format!("project creation is pending. Do not resubmit. Check with --dry-run and use --reconcile once the ID appears. Only after confirming creation failed, remove {}",path.display()))
}

fn finish_pending(path: &Path, dry: bool, result: &mut Value) -> Result<(), CliError> {
    if !dry {
        fs::remove_file(path).map_err(|_| CliError::Upstream("verified but could not clear the reservation".into()))?
    }
    result["pending"] = json!(dry);
    result["reconciled"] = json!(!dry);
    Ok(())
}

fn bounded(mut child: std::process::Child, limit: Duration, request: Value) -> std::io::Result<std::process::Output> {
    use std::io::Read;
    let deadline = Instant::now() + limit;
    let input = child.stdin.take().expect("piped stdin");
    let output = child.stdout.take().expect("piped stdout");
    let writer = std::thread::spawn(move || serde_json::to_writer(input, &request));
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        output.take(65536).read_to_end(&mut bytes).map(|_| bytes)
    });
    loop {
        match child.try_wait() {
            Ok(Some(status)) if reader.is_finished() && writer.is_finished() => {
                writer.join().map_err(|_| std::io::ErrorKind::BrokenPipe)??;
                let stdout = reader.join().map_err(|_| std::io::ErrorKind::BrokenPipe)??;
                return Ok(std::process::Output {
                    status,
                    stdout,
                    stderr: vec![],
                });
            }
            Ok(_) if !gconsole::chrome::interrupted() && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(std::io::ErrorKind::TimedOut.into());
            }
        }
    }
}

#[cfg(unix)]
fn trusted(path: &Path, recursive: bool) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let m = fs::symlink_metadata(path)?;
    // SAFETY: geteuid has no preconditions.
    if m.file_type().is_symlink() || (m.uid() != 0 && m.uid() != unsafe { libc::geteuid() }) || m.mode() & 0o022 != 0 {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    #[cfg(target_os = "macos")]
    check_acl(path)?;
    if recursive && m.is_dir() {
        for entry in fs::read_dir(path)? {
            trusted(&entry?.path(), true)?
        }
    }
    Ok(())
}

#[cfg(unix)]
fn runtime() -> Result<PathBuf, CliError> {
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(unavailable)?
        .join(".local/state/gconsole-runtime");
    for ancestor in base.ancestors() {
        trusted(ancestor, false).map_err(|_| unavailable())?
    }
    for part in ["bin", "bin/node", "node_modules", "node_modules/playwright-core"] {
        trusted(&base.join(part), part.ends_with("playwright-core")).map_err(|_| unavailable())?
    }
    Ok(base)
}
#[cfg(not(unix))]
fn runtime() -> Result<PathBuf, CliError> {
    Err(unavailable())
}

#[cfg(test)]
mod setup_safety {
    use super::*;
    #[test]
    fn already_enabled_preserves_error() {
        let err = enable_services(&mut json!({"dry":false}), &["one".into(), "two".into()], |req| {
            if req["rest"][0] == "one" {
                Ok(json!({"apis":[{"service":"one","enabled":true,"already":true}]}))
            } else {
                Err(CliError::Auth("signed out".into()))
            }
        })
        .unwrap_err();
        assert_eq!(err.exit_code(), 3);
    }
    #[test]
    fn preview_preserves_pending() {
        let path = std::env::temp_dir().join(format!("reconcile-{}", std::process::id()));
        fs::File::create_new(&path).unwrap();
        let mut result = json!({});
        finish_pending(&path, true, &mut result).unwrap();
        assert!(path.exists() && result["pending"] == true);
        finish_pending(&path, false, &mut result).unwrap();
        assert!(!path.exists() && result["reconciled"] == true);
    }
    #[test]
    fn partial() {
        let error = enable_services(&mut json!({"dry":false}), &["one".into(), "two".into()], |req| {
            if req["rest"][0] == "one" {
                Ok(json!({"apis":[{"service":"one","enabled":true}]}))
            } else {
                Err(mismatch())
            }
        })
        .unwrap_err();
        assert_eq!(error.exit_code(), 5);
        assert!(error.to_string().contains("two"));
        assert!(error.to_string().contains("one"));
    }
    #[test]
    #[cfg(unix)]
    fn refuse_shared_or_linked_runtime() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = std::env::temp_dir().join(format!("setup-runtime-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        trusted(&dir, true).unwrap();
        symlink("missing", dir.join("module")).unwrap();
        assert!(trusted(&dir, true).is_err());
        fs::remove_file(dir.join("module")).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o770)).unwrap();
        assert!(trusted(&dir, true).is_err());
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    #[cfg(unix)]
    fn reap() {
        let c = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        assert_eq!(
            bounded(c, Duration::from_millis(5), json!("x".repeat(1_000_000)))
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::TimedOut
        );
    }
}

// macOS mode bits omit ACL grants. Permit deny-only ACLs such as the
// standard home directory protection. Reject all explicit allow entries.
#[cfg(target_os = "macos")]
fn check_acl(path: &Path) -> std::io::Result<()> {
    use std::{
        ffi::{c_void, CString},
        io,
        os::unix::ffi::OsStrExt,
    };
    type Handle = *mut c_void;
    unsafe extern "C" {
        fn acl_get_file(path: *const libc::c_char, kind: i32) -> Handle;
        fn acl_get_entry(acl: Handle, index: i32, entry: *mut Handle) -> i32;
        fn acl_get_tag_type(entry: Handle, tag: *mut i32) -> i32;
        fn acl_free(acl: Handle) -> i32;
    }
    const EXTENDED: i32 = 0x100;
    const DENY: i32 = 2;
    let name = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: the path is NUL-terminated, entries borrow the live ACL,
    // and all output pointers reference writable locals. Darwin returns
    // ENOENT for no extended ACL and EINVAL at the end of the entry list.
    unsafe {
        let acl = acl_get_file(name.as_ptr(), EXTENDED);
        if acl.is_null() {
            let e = io::Error::last_os_error();
            return if e.raw_os_error() == Some(libc::ENOENT) {
                Ok(())
            } else {
                Err(e)
            };
        }
        let mut index = 0;
        let mut entry = std::ptr::null_mut();
        let result = loop {
            if acl_get_entry(acl, index, &mut entry) != 0 {
                let e = io::Error::last_os_error();
                break if e.raw_os_error() == Some(libc::EINVAL) {
                    Ok(())
                } else {
                    Err(e)
                };
            }
            let mut tag = 0;
            if acl_get_tag_type(entry, &mut tag) != 0 || tag != DENY {
                break Err(io::ErrorKind::PermissionDenied.into());
            }
            index = -1;
        };
        acl_free(acl);
        result
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn reject_acl_even_when_mode_is_private() {
    let path = std::env::temp_dir().join(format!("setup-acl-{}", std::process::id()));
    fs::File::create_new(&path).unwrap();
    check_acl(&path).unwrap();
    assert!(Command::new("/bin/chmod")
        .args(["+a", "everyone allow write"])
        .arg(&path)
        .status()
        .unwrap()
        .success());
    assert!(check_acl(&path).is_err());
    fs::remove_file(path).unwrap();
}

#[cfg(all(test, unix))]
#[test]
fn parent_interrupt_reaps_child() {
    const DRIVER: &str = "GCONSOLE_INTERRUPT_TEST_DRIVER";
    if std::env::var_os(DRIVER).is_some() {
        gconsole::chrome::install_interrupt_handler();
        {
            let _guard = gconsole::chrome::helper_guard().unwrap();
            let child = Command::new("sleep")
                .arg("60")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            println!("helper={}", child.id());
            assert!(bounded(child, Duration::from_secs(10), json!({})).is_err());
        }
        std::thread::sleep(Duration::from_secs(2));
        panic!("interrupt handler did not exit")
    }
    use std::io::{BufRead, BufReader};
    let mut parent = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "setup::parent_interrupt_reaps_child", "--nocapture"])
        .env(DRIVER, "1")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let helper = BufReader::new(parent.stdout.take().unwrap())
        .lines()
        .map_while(Result::ok)
        .find_map(|l| l.split_once("helper=").map(|(_, id)| id.parse::<i32>().unwrap()))
        .unwrap();
    // SAFETY: signal only our own test subprocess. Signal zero checks existence.
    unsafe { assert_eq!(libc::kill(parent.id() as i32, libc::SIGINT), 0) }
    assert_eq!(parent.wait().unwrap().code(), Some(130));
    unsafe { assert_eq!(libc::kill(helper, 0), -1) }
    assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
}
