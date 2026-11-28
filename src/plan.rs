//! What a write changes, worked out before it is sent: the values to add or
//! remove against what the console holds now, and the checks on the values
//! themselves (addresses, origins, redirect URIs).

use pk_cli_core::CliError;
use serde::Serialize;

/// A list change: what the list becomes, and what of the request was
/// already true.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    /// Values this write adds (or, for a removal, removes).
    pub changes: Vec<String>,
    /// Values asked for that need nothing: already there for an add, already
    /// absent for a removal.
    pub unchanged: Vec<String>,
    /// The whole list after the write.
    #[serde(skip)]
    pub result: Vec<String>,
}

impl Plan {
    pub fn is_noop(&self) -> bool {
        self.changes.is_empty()
    }
}

/// Plan adding (`add`) or removing `items` against `current`. Values are
/// compared by `key` (lowercase for addresses), and the list keeps its
/// order, additions at the end.
pub fn plan(current: &[String], items: &[String], add: bool, key: fn(&str) -> String) -> Plan {
    let mut result: Vec<String> = current.to_vec();
    let mut changes = Vec::new();
    let mut unchanged = Vec::new();
    let has = |list: &[String], v: &str| list.iter().any(|c| key(c) == key(v));
    for item in items {
        if has(&changes, item) || has(&unchanged, item) {
            continue;
        }
        let present = has(&result, item);
        match (add, present) {
            (true, false) => {
                result.push(item.clone());
                changes.push(item.clone());
            }
            (false, true) => {
                result.retain(|c| key(c) != key(item));
                changes.push(item.clone());
            }
            _ => unchanged.push(item.clone()),
        }
    }
    Plan {
        changes,
        unchanged,
        result,
    }
}

pub fn lowercase(s: &str) -> String {
    s.to_ascii_lowercase()
}

pub fn exact(s: &str) -> String {
    s.to_string()
}

/// An authorized JavaScript origin: `https://host[:port]`, or `http://`
/// for localhost and loopback addresses; no path, query, fragment or
/// wildcard, and no trailing `/`.
pub fn check_origin(origin: &str) -> Result<(), CliError> {
    let bad = |why: &str| Err(CliError::Usage(format!("origin {origin:?}: {why}")));
    let Some((scheme, rest)) = origin.split_once("://") else {
        return bad("give the scheme and host, e.g. https://app.example.com");
    };
    if rest.ends_with('/') {
        return bad("drop the trailing '/': an origin is the scheme and host only");
    }
    if rest.is_empty() || rest.contains(['/', '?', '#', '*', ' ', '@']) {
        return bad("an origin is the scheme and host only: no path, query, wildcard or user");
    }
    let host = host_of(rest);
    check_scheme(scheme, host).map_err(|why| CliError::Usage(format!("origin {origin:?}: {why}")))
}

/// An authorized redirect URI: absolute, `https://` (or `http://` for
/// localhost and loopback addresses), with a host, no fragment and no
/// wildcard.
pub fn check_redirect(uri: &str) -> Result<(), CliError> {
    let bad = |why: &str| Err(CliError::Usage(format!("redirect URI {uri:?}: {why}")));
    let Some((scheme, rest)) = uri.split_once("://") else {
        return bad("give an absolute URI, e.g. https://app.example.com/callback");
    };
    if uri.contains('#') {
        return bad("a redirect URI cannot have a fragment (#)");
    }
    if uri.contains('*') || uri.contains(char::is_whitespace) {
        return bad("a redirect URI cannot have a wildcard or spaces");
    }
    let authority = rest.split(['/', '?']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return bad("give a host, and no user part");
    }
    check_scheme(scheme, host_of(authority)).map_err(|why| CliError::Usage(format!("redirect URI {uri:?}: {why}")))
}

fn host_of(authority: &str) -> &str {
    if let Some(rest) = authority.strip_prefix('[') {
        return rest.split(']').next().unwrap_or("");
    }
    authority.rsplit_once(':').map_or(authority, |(h, port)| {
        if port.chars().all(|c| c.is_ascii_digit()) {
            h
        } else {
            authority
        }
    })
}

fn check_scheme(scheme: &str, host: &str) -> Result<(), String> {
    let local = host.eq_ignore_ascii_case("localhost") || host.starts_with("127.") || host == "::1";
    match scheme {
        "https" => Ok(()),
        "http" if local => Ok(()),
        "http" => Err("use https; plain http is allowed only for localhost".into()),
        _ => Err("use an https:// address".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn add_and_remove() {
        let current = v(&["a@example.com", "b@example.com"]);
        let p = plan(
            &current,
            &v(&["B@example.com", "c@example.com", "c@example.com"]),
            true,
            lowercase,
        );
        assert_eq!(p.changes, v(&["c@example.com"]));
        assert_eq!(p.unchanged, v(&["B@example.com"]));
        assert_eq!(p.result, v(&["a@example.com", "b@example.com", "c@example.com"]));

        let p = plan(&current, &v(&["A@example.com", "z@example.com"]), false, lowercase);
        assert_eq!(p.changes, v(&["A@example.com"]));
        assert_eq!(p.unchanged, v(&["z@example.com"]));
        assert_eq!(p.result, v(&["b@example.com"]));

        let p = plan(&current, &v(&["a@example.com"]), true, lowercase);
        assert!(p.is_noop());
    }

    #[test]
    fn exact_keys_keep_case() {
        let current = v(&["https://app.example.com/Callback"]);
        let p = plan(&current, &v(&["https://app.example.com/callback"]), true, exact);
        assert_eq!(p.changes.len(), 1);
    }

    #[test]
    fn origins() {
        for ok in [
            "https://app.example.com",
            "https://app.example.com:8443",
            "http://localhost:3000",
            "http://127.0.0.1:8080",
        ] {
            assert!(check_origin(ok).is_ok(), "{ok}");
        }
        for bad in [
            "app.example.com",
            "https://app.example.com/",
            "https://app.example.com/path",
            "https://*.example.com",
            "http://app.example.com",
            "ftp://app.example.com",
            "https://",
        ] {
            assert!(check_origin(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn redirects() {
        for ok in [
            "https://app.example.com/oauth/callback",
            "https://app.example.com",
            "http://localhost:8765/callback",
            "https://app.example.com/cb?x=1",
        ] {
            assert!(check_redirect(ok).is_ok(), "{ok}");
        }
        for bad in [
            "/callback",
            "https://app.example.com/cb#frag",
            "https://*.example.com/cb",
            "http://app.example.com/cb",
            "https:///cb",
        ] {
            assert!(check_redirect(bad).is_err(), "{bad}");
        }
    }
}
