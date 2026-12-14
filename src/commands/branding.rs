//! `branding show|set`: the consent screen's app name, support email,
//! links and authorized domains.

use pk_cli_core::{confirm, output, CliError};
use serde_json::{json, Value};

use super::Ctx;
use crate::api::{self, Branding, BrandingUpdate};
use crate::config::check_email;
use crate::plan;

pub fn show(ctx: &Ctx, project: &str) -> Result<(), CliError> {
    let mut console = ctx.console(Some(project))?;
    let b = api::branding(&mut console, project)?;
    output::emit_one(ctx.common.json, "branding", b.to_json(project));
    Ok(())
}

/// What `branding set` was asked to change. For the three links an empty
/// string clears the link.
#[derive(Debug, Clone, Default)]
pub struct Request {
    pub app_name: Option<String>,
    pub support_email: Option<String>,
    pub home_page: Option<String>,
    pub privacy_policy: Option<String>,
    pub terms_of_service: Option<String>,
    pub add_domains: Vec<String>,
    pub remove_domains: Vec<String>,
}

impl Request {
    /// Check every value, before Chrome starts.
    pub fn check(&self) -> Result<(), CliError> {
        if self.app_name.is_none()
            && self.support_email.is_none()
            && self.home_page.is_none()
            && self.privacy_policy.is_none()
            && self.terms_of_service.is_none()
            && self.add_domains.is_empty()
            && self.remove_domains.is_empty()
        {
            return Err(CliError::Usage(
                "nothing to set: give at least one of --app-name, --support-email, --home-page, --privacy-policy, --terms, --authorized-domain, --remove-authorized-domain".into(),
            ));
        }
        if let Some(n) = &self.app_name {
            if n.trim().is_empty() {
                return Err(CliError::Usage("the app name cannot be empty".into()));
            }
        }
        if let Some(e) = &self.support_email {
            check_email(e)?;
        }
        for (what, v) in [
            ("home page", &self.home_page),
            ("privacy policy", &self.privacy_policy),
            ("terms of service", &self.terms_of_service),
        ] {
            if let Some(v) = v.as_deref().filter(|v| !v.is_empty()) {
                plan::check_link(what, v)?;
            }
        }
        for d in self.add_domains.iter().chain(&self.remove_domains) {
            plan::check_domain(d)?;
        }
        if let Some(d) = self
            .add_domains
            .iter()
            .find(|d| self.remove_domains.iter().any(|r| r.eq_ignore_ascii_case(d)))
        {
            return Err(CliError::Usage(format!(
                "authorized domain {d} is both added and removed"
            )));
        }
        Ok(())
    }

    /// The update against `current`: the requested values, the domain list
    /// with the additions and removals applied (lowercase, as Google keeps
    /// them).
    pub fn update(&self, current: &Branding) -> BrandingUpdate {
        let domains = if self.add_domains.is_empty() && self.remove_domains.is_empty() {
            None
        } else {
            let lower = |v: &[String]| v.iter().map(|d| d.to_ascii_lowercase()).collect::<Vec<_>>();
            let added = plan::plan(
                &current.authorized_domains,
                &lower(&self.add_domains),
                true,
                plan::lowercase,
            );
            let removed = plan::plan(&added.result, &lower(&self.remove_domains), false, plan::lowercase);
            Some(removed.result)
        };
        BrandingUpdate {
            app_name: self.app_name.as_ref().map(|s| s.trim().to_string()),
            support_email: self.support_email.clone(),
            home_page: self.home_page.clone(),
            privacy_policy: self.privacy_policy.clone(),
            terms_of_service: self.terms_of_service.clone(),
            authorized_domains: domains,
        }
    }
}

/// One changed field: its output name, and its value before and after
/// (`null` for an empty link; lists for the authorized domains).
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub field: &'static str,
    pub from: Value,
    pub to: Value,
}

fn text(v: &Option<String>) -> Value {
    v.as_ref().filter(|s| !s.is_empty()).map_or(Value::Null, |s| json!(s))
}

/// The fields `update` changes from `before` to `after`, and the fields the
/// request named whose value was already right.
pub fn diff(asked: &BrandingUpdate, before: &Branding, after: &Branding) -> (Vec<Change>, Vec<&'static str>) {
    let mut changes = Vec::new();
    let mut unchanged = Vec::new();
    let fields: [(&'static str, bool, Value, Value); 6] = [
        (
            "app_name",
            asked.app_name.is_some(),
            text(&before.app_name),
            text(&after.app_name),
        ),
        (
            "support_email",
            asked.support_email.is_some(),
            text(&before.support_email),
            text(&after.support_email),
        ),
        (
            "home_page",
            asked.home_page.is_some(),
            text(&before.home_page),
            text(&after.home_page),
        ),
        (
            "privacy_policy",
            asked.privacy_policy.is_some(),
            text(&before.privacy_policy),
            text(&after.privacy_policy),
        ),
        (
            "terms_of_service",
            asked.terms_of_service.is_some(),
            text(&before.terms_of_service),
            text(&after.terms_of_service),
        ),
        (
            "authorized_domains",
            asked.authorized_domains.is_some(),
            json!(before.authorized_domains),
            json!(after.authorized_domains),
        ),
    ];
    // Google may keep the domains in another order.
    let same = |a: &Value, b: &Value| match (a.as_array(), b.as_array()) {
        (Some(a), Some(b)) => {
            let set = |v: &[Value]| {
                let mut s: Vec<String> = v
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_ascii_lowercase)
                    .collect();
                s.sort();
                s
            };
            set(a) == set(b)
        }
        _ => a == b,
    };
    for (field, named, from, to) in fields {
        if !named {
            continue;
        }
        if same(&from, &to) {
            unchanged.push(field);
        } else {
            changes.push(Change { field, from, to });
        }
    }
    (changes, unchanged)
}

/// Links whose host is under none of `b`'s authorized domains. Google
/// requires each link on an authorized domain before it publishes or
/// verifies the app.
pub fn off_domain_links(b: &Branding) -> Vec<String> {
    [&b.home_page, &b.privacy_policy, &b.terms_of_service]
        .into_iter()
        .flatten()
        .filter(|url| {
            let host = plan::link_host(url);
            !b.authorized_domains.iter().any(|d| plan::under_domain(&host, d))
        })
        .cloned()
        .collect()
}

/// Change the branding, then read it back and require that it shows the
/// change.
pub fn set(ctx: &Ctx, project: &str, req: &Request, dry_run: bool, force: bool) -> Result<(), CliError> {
    req.check()?;
    if !dry_run {
        confirm::require_confirmable(
            force,
            ctx.common.interactive(),
            &format!("changing {project}'s branding"),
        )?;
    }
    let mut console = ctx.console(Some(project))?;
    let info = api::brand_info(&mut console, project)?;
    let before = api::branding_of(&info);
    let asked = req.update(&before);
    let wanted = asked.applied_to(&before);
    let (changes, unchanged) = diff(&asked, &before, &wanted);
    let send = asked.against(&before);
    if send.is_empty() || dry_run {
        return emit(ctx, project, dry_run, false, &changes, &unchanged, &wanted);
    }
    let names: Vec<&str> = changes.iter().map(|c| c.field).collect();
    if !ctx.common.quiet && !ctx.common.json {
        print_diff(&changes);
    }
    confirm::confirm(force, &format!("Change {} of {project}'s branding?", names.join(", ")))?;
    // The prompt can wait on a person, and the domains go as a whole list:
    // send nothing planned from a read that is no longer current.
    let info = api::brand_info(&mut console, project)?;
    if api::branding_of(&info) != before {
        return Err(CliError::Upstream(format!(
            "{project}'s branding changed while the confirmation was open; nothing was written"
        ))
        .with_remedy("run the command again to see the new difference"));
    }
    api::set_branding(&mut console, project, &info, &send)?;
    let mut missing = Vec::new();
    for attempt in 0..READ_BACKS {
        if attempt > 0 {
            std::thread::sleep(READ_BACK_PAUSE);
        }
        let after = api::branding(&mut console, project)?;
        missing = diff(&asked, &after, &wanted).0;
        if missing.is_empty() {
            return emit(ctx, project, false, true, &changes, &unchanged, &after);
        }
    }
    Err(CliError::Upstream(format!(
        "the console accepted the change, but reading the branding back does not show it: {}",
        missing
            .iter()
            .map(|c| format!("{} is {} (wanted {})", c.field, c.from, c.to))
            .collect::<Vec<_>>()
            .join("; ")
    )))
}

/// How many times a write is read back before a mismatch is reported, and
/// the pause between reads: Google may answer with the old branding for a
/// moment after its operation reports done.
const READ_BACKS: usize = 3;
const READ_BACK_PAUSE: std::time::Duration = std::time::Duration::from_secs(2);

fn print_diff(changes: &[Change]) {
    let shown = |v: &Value| v.as_str().map_or_else(|| "(none)".to_string(), str::to_string);
    for c in changes {
        println!("  {}", c.field);
        match (c.from.as_array(), c.to.as_array()) {
            (Some(from), Some(to)) => {
                for d in from.iter().filter(|d| !to.contains(d)) {
                    println!("    - {}", shown(d));
                }
                for d in to.iter().filter(|d| !from.contains(d)) {
                    println!("    + {}", shown(d));
                }
            }
            _ => {
                println!("    - {}", shown(&c.from));
                println!("    + {}", shown(&c.to));
            }
        }
    }
}

fn emit(
    ctx: &Ctx,
    project: &str,
    dry_run: bool,
    written: bool,
    changes: &[Change],
    unchanged: &[&str],
    branding: &Branding,
) -> Result<(), CliError> {
    let off = off_domain_links(branding);
    let mut warnings = Vec::new();
    if !off.is_empty() {
        warnings.push(format!(
            "not on an authorized domain: {}; Google requires the links on an authorized domain to publish or verify the app",
            off.join(", ")
        ));
    }
    let mut b = branding.to_json(project);
    b.as_object_mut().map(|o| o.shift_remove("project"));
    let payload = json!({
        "project": project,
        "dry_run": dry_run,
        "written": written,
        "changes": changes.iter().map(|c| json!({ "field": c.field, "from": c.from, "to": c.to })).collect::<Vec<_>>(),
        "unchanged": unchanged,
        "branding": b,
        "warnings": warnings,
    });
    output::emit(ctx.common.json, "branding-change", payload, |_| {
        let n = changes.len();
        if dry_run {
            println!("dry run: would change {n} field(s) of {project}'s branding");
            print_diff(changes);
        } else if written {
            println!("changed {n} field(s) of {project}'s branding; read back and verified");
        } else {
            println!("nothing to change in {project}'s branding");
        }
        if !unchanged.is_empty() {
            println!("already set: {}", unchanged.join(", "));
        }
    });
    if !ctx.common.quiet {
        for w in &warnings {
            eprintln!("warning: {w}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn current() -> Branding {
        Branding {
            app_name: Some("Demo App".into()),
            support_email: Some("support@example.com".into()),
            home_page: Some("https://demo.example.org/".into()),
            privacy_policy: Some("https://demo.example.org/privacy".into()),
            terms_of_service: None,
            authorized_domains: vec!["example.org".into()],
            developer_contacts: vec!["owner@example.com".into()],
        }
    }

    #[test]
    fn nothing_asked_is_a_usage_error() {
        assert!(Request::default().check().is_err());
        let r = Request {
            add_domains: vec!["example.com".into()],
            remove_domains: vec!["EXAMPLE.com".into()],
            ..Request::default()
        };
        assert!(r.check().is_err());
        let r = Request {
            app_name: Some("  ".into()),
            ..Request::default()
        };
        assert!(r.check().is_err());
        let r = Request {
            terms_of_service: Some(String::new()),
            ..Request::default()
        };
        assert!(r.check().is_ok(), "an empty link clears it");
    }

    #[test]
    fn plan_and_diff() {
        let before = current();
        let r = Request {
            home_page: Some("https://demo.example.org/".into()),
            privacy_policy: Some("https://demo.example.org/privacy.html".into()),
            add_domains: vec!["Example.com".into(), "example.org".into()],
            remove_domains: vec!["example.net".into()],
            ..Request::default()
        };
        r.check().unwrap();
        let asked = r.update(&before);
        assert_eq!(
            asked.authorized_domains.as_deref(),
            Some(&["example.org".to_string(), "example.com".to_string()][..])
        );
        let wanted = asked.applied_to(&before);
        let (changes, unchanged) = diff(&asked, &before, &wanted);
        assert_eq!(unchanged, ["home_page"]);
        assert_eq!(
            changes.iter().map(|c| c.field).collect::<Vec<_>>(),
            ["privacy_policy", "authorized_domains"]
        );
        let send = asked.against(&before);
        assert_eq!(send.home_page, None, "an unchanged field is not sent");
        assert!(send.privacy_policy.is_some());

        // Removing a present domain, in any case; removing every domain.
        let r = Request {
            remove_domains: vec!["EXAMPLE.org".into()],
            ..Request::default()
        };
        let asked = r.update(&before);
        assert_eq!(asked.authorized_domains.as_deref(), Some(&[][..]));
        let wanted = asked.applied_to(&before);
        let (changes, _) = diff(&asked, &before, &wanted);
        assert_eq!(changes[0].field, "authorized_domains");
        assert_eq!(changes[0].from, json!(["example.org"]));
        assert_eq!(changes[0].to, json!([]));
        let mut two = before.clone();
        two.authorized_domains.push("example.com".into());
        let r = Request {
            remove_domains: vec!["example.com".into()],
            ..Request::default()
        };
        assert_eq!(
            r.update(&two).authorized_domains.as_deref(),
            Some(&["example.org".to_string()][..])
        );

        // The same values again: nothing to send.
        let again = r.update(&wanted).against(&wanted);
        assert!(again.is_empty());
    }

    #[test]
    fn clearing_a_link() {
        let before = current();
        let r = Request {
            privacy_policy: Some(String::new()),
            ..Request::default()
        };
        let asked = r.update(&before);
        let wanted = asked.applied_to(&before);
        assert_eq!(wanted.privacy_policy, None);
        let (changes, _) = diff(&asked, &before, &wanted);
        assert_eq!(changes[0].to, Value::Null);
        // Clearing what is already empty changes nothing.
        let r = Request {
            terms_of_service: Some(String::new()),
            ..Request::default()
        };
        assert!(r.update(&before).against(&before).is_empty());
    }

    #[test]
    fn links_off_the_authorized_domains() {
        let mut b = current();
        assert!(off_domain_links(&b).is_empty());
        b.terms_of_service = Some("https://elsewhere.example.net/terms".into());
        assert_eq!(off_domain_links(&b), ["https://elsewhere.example.net/terms"]);
    }
}
