//! The signed-in Cloud console in one tab, and the console's own requests
//! made from it.
//!
//! The console's pages call Google's internal APIs (`*.clients6.google.com`)
//! with the browser's session: its cookies, a hash of one of them made in
//! the page (`SAPISIDHASH`), the account index and the console's public API
//! key. [`Console::call`] makes the same request from inside the page, so
//! the session never leaves Chrome: the CLI sends a request description in
//! and gets the status and the parsed body back, with every field whose
//! name mentions a secret removed in the page before it is returned.

use std::collections::HashMap;
use std::time::Duration;

use pk_cli_core::{CliError, Reason};
use serde_json::{json, Value};

use crate::chrome::Running;
use crate::page::Tab;

pub const CONSOLE: &str = "https://console.cloud.google.com";
/// The reason an error carries when Google shows its sign-in page.
pub const SIGNED_OUT: Reason = Reason::Provider("signed_out");

/// How long a console page may take to load.
const LOAD: Duration = Duration::from_secs(45);
/// How long one API call may take.
const CALL: Duration = Duration::from_secs(30);

/// A console tab signed in as `account`. Dropping it closes the tab, and
/// stops Chrome if this command started it.
pub struct Console {
    // Field order is drop order: the tab closes before Chrome stops.
    pub tab: Tab,
    pub running: Running,
    pub account: String,
    /// Project numbers already looked up, by project id.
    pub numbers: HashMap<String, String>,
    /// GraphQL query signatures read from the console's scripts this run,
    /// by operation name (see [`Console::signatures`]).
    pub signatures: HashMap<String, String>,
}

/// An API answer from the page: the HTTP status and the JSON body (secret
/// fields removed), `Null` when the body was empty or not JSON.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub status: u16,
    pub body: Value,
}

impl Console {
    /// Open a tab on the console as `account`, on `project`'s Google Auth
    /// Platform overview (whose own requests the page script learns the
    /// console's API key from), and require that it is signed in: exit 3 when
    /// Google shows its sign-in page instead.
    pub fn open(running: Running, account: &str, project: Option<&str>) -> Result<Console, CliError> {
        let mut tab = Tab::open(running.port())?;
        let url = match project {
            Some(p) => console_url("/auth/overview", Some(p), account),
            None => console_url("/welcome", None, account),
        };
        tab.navigate(&url, LOAD)?;
        let href = tab.address()?.unwrap_or_default();
        if !is_console(&href) {
            return Err(signed_out(account, &running.profile.name));
        }
        Ok(Console {
            tab,
            running,
            account: account.to_string(),
            numbers: HashMap::new(),
            signatures: HashMap::new(),
        })
    }

    /// The current query signatures of the GraphQL operations `names`, read
    /// from the console's own scripts in the page. Those found are kept for
    /// the rest of the run; an operation the scripts no longer carry is
    /// absent.
    pub fn signatures(&mut self, names: &[&str]) -> Result<(), CliError> {
        let expr = format!("({SIGNATURES_JS})({})", json!(names));
        let v = self.tab.eval(&expr, Duration::from_secs(60))?;
        if let Some(found) = v.get("found").and_then(Value::as_object) {
            for (k, sig) in found {
                if let Some(sig) = sig.as_str() {
                    self.signatures.insert(k.clone(), sig.to_string());
                }
            }
        }
        Ok(())
    }

    /// Make one of the console's API requests from the page.
    pub fn call(&mut self, method: &str, url: &str, body: Option<&Value>) -> Result<Answer, CliError> {
        let request = json!({ "method": method, "url": url, "body": body });
        let expr = format!("({CALL_JS})({request})");
        let v = self.tab.eval(&expr, CALL)?;
        if v.get("signedOut").and_then(Value::as_bool) == Some(true) {
            return Err(signed_out(&self.account, &self.running.profile.name));
        }
        if let Some(e) = v.get("error").and_then(Value::as_str) {
            return Err(CliError::Upstream(format!("the console's request failed: {e}")));
        }
        Ok(Answer {
            status: v.get("status").and_then(Value::as_u64).unwrap_or(0) as u16,
            body: v.get("body").cloned().unwrap_or(Value::Null),
        })
    }
}

/// `https://console.cloud.google.com<path>?project=<id>&authuser=<email>`.
pub fn console_url(path: &str, project: Option<&str>, account: &str) -> String {
    let mut url = format!("{CONSOLE}{path}?");
    if let Some(p) = project {
        url.push_str(&format!("project={}&", encode(p)));
    }
    url.push_str(&format!("authuser={}", encode(account)));
    url
}

/// Whether the page is the console itself, not Google's sign-in.
pub fn is_console(href: &str) -> bool {
    href.starts_with(&format!("{CONSOLE}/"))
}

fn signed_out(account: &str, profile: &str) -> CliError {
    CliError::Auth(format!("{account} is not signed in to profile {profile}'s Chrome"))
        .because(SIGNED_OUT)
        .with_remedy(format!(
            "run `gconsole auth login --profile {profile} --account {account}`"
        ))
}

/// Percent-encode a query value.
pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'@' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The page script one request runs. It takes `{method, url, body}`; finds
/// the session cookie and makes the `SAPISIDHASH` for the page's origin; adds
/// the account (`X-Goog-AuthUser`) and the console's API key, both read from
/// the page itself; and returns `{status, body}` with every key matching
/// /secret/i removed at any depth, or `{signedOut: true}`, or `{error}`.
const CALL_JS: &str = include_str!("call.js");

/// The page script that reads GraphQL query signatures out of the console's
/// scripts. It takes a list of operation names and returns `{found: {name:
/// signature}, scripts}`.
const SIGNATURES_JS: &str = include_str!("signatures.js");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(
            console_url("/auth/audience", Some("demo-project-1"), "owner@example.com"),
            "https://console.cloud.google.com/auth/audience?project=demo-project-1&authuser=owner@example.com"
        );
        assert_eq!(encode("a b&c=d"), "a%20b%26c%3Dd");
        assert!(is_console("https://console.cloud.google.com/welcome?authuser=x"));
        assert!(!is_console(
            "https://accounts.google.com/v3/signin/identifier?continue=https://console.cloud.google.com/"
        ));
        assert!(!is_console("https://console.cloud.google.com.evil.example/"));
    }
}
