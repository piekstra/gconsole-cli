//! Non-secret settings: each profile's Google account, folder and port.
//! There is no default profile: every command that uses a sign-in names one. Kept in
//! `${XDG_CONFIG_HOME:-~/.config}/gconsole/config.json` (pk-cli-config).

use std::collections::BTreeMap;
use std::path::PathBuf;

use pk_cli_core::CliError;
use serde::{Deserialize, Serialize};

use crate::profile::{self, Profile};

/// The keys `config set` takes.
pub const KEYS: &str = "profiles.<name>.account, profiles.<name>.dir, profiles.<name>.port";

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub profiles: BTreeMap<String, ProfileConfig>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileConfig {
    /// The Google account signed in there, sent as `authuser=<email>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The profile's folder, when not the default one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<PathBuf>,
    /// The DevTools port, when not the one derived from the folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

impl Config {
    /// The profile named by `--profile` (or `GCONSOLE_PROFILE`). There is
    /// no default, and a lone profile is never picked: without one this is
    /// a usage error listing the profiles there are.
    pub fn require_profile(&self, flag: Option<&str>) -> Result<String, CliError> {
        if let Some(name) = flag {
            profile::check_name(name)?;
            return Ok(name.to_string());
        }
        let known = self.known_profiles();
        Err(CliError::Usage(if known.is_empty() {
            "name a profile with --profile <NAME> (or GCONSOLE_PROFILE); none exists yet: \
             `gconsole auth login --profile <NAME> --account <email>` makes one"
                .to_string()
        } else {
            format!(
                "name a profile with --profile <NAME> (or GCONSOLE_PROFILE); there is no default. Profiles: {}",
                known.join(", ")
            )
        }))
    }

    /// The configured profiles, plus any profile folder under the default
    /// root that the config does not name, sorted.
    pub fn known_profiles(&self) -> Vec<String> {
        let mut names: Vec<String> = self.profiles.keys().cloned().collect();
        if let Ok(root) = profile::default_root() {
            if let Ok(entries) = std::fs::read_dir(root) {
                for e in entries.flatten() {
                    let n = e.file_name().to_string_lossy().to_string();
                    if e.path().is_dir() && profile::check_name(&n).is_ok() && !names.contains(&n) {
                        names.push(n);
                    }
                }
            }
        }
        names.sort();
        names
    }

    /// Resolve profile `name`: its folder (configured, or the default root's
    /// `<name>`), and its port.
    pub fn profile(&self, name: &str) -> Result<Profile, CliError> {
        profile::check_name(name)?;
        let entry = self.profiles.get(name);
        let dir = match entry.and_then(|p| p.dir.clone()) {
            Some(d) => d,
            None => profile::default_root()?.join(name),
        };
        Profile::resolve(name, &dir, entry.and_then(|p| p.port))
    }

    /// The account recorded for profile `name`.
    pub fn account(&self, name: &str) -> Option<String> {
        self.profiles.get(name).and_then(|p| p.account.clone())
    }

    /// `config set <key> <value>`.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), CliError> {
        let (name, field) = split_profile_key(key)?;
        let entry = self.profiles.entry(name.to_string()).or_default();
        match field {
            "account" => {
                check_email(value)?;
                entry.account = Some(value.to_string());
            }
            "dir" => {
                let p = Profile::resolve(name, &PathBuf::from(value), None)?;
                entry.dir = Some(p.dir);
            }
            "port" => {
                let port: u16 = value
                    .parse()
                    .ok()
                    .filter(|p| *p >= 1024)
                    .ok_or_else(|| CliError::Usage(format!("port {value:?}: give a number from 1024 to 65535")))?;
                entry.port = Some(port);
            }
            _ => return Err(unknown_key(key)),
        }
        Ok(())
    }

    /// `config unset <key>`.
    pub fn unset(&mut self, key: &str) -> Result<(), CliError> {
        if let Some(name) = key.strip_prefix("profiles.").filter(|n| !n.contains('.')) {
            self.profiles.remove(name);
            return Ok(());
        }
        let (name, field) = split_profile_key(key)?;
        if let Some(entry) = self.profiles.get_mut(name) {
            match field {
                "account" => entry.account = None,
                "dir" => entry.dir = None,
                "port" => entry.port = None,
                _ => return Err(unknown_key(key)),
            }
            if *entry == ProfileConfig::default() {
                self.profiles.remove(name);
            }
        }
        Ok(())
    }
}

fn split_profile_key(key: &str) -> Result<(&str, &str), CliError> {
    let rest = key.strip_prefix("profiles.").ok_or_else(|| unknown_key(key))?;
    let (name, field) = rest.rsplit_once('.').ok_or_else(|| unknown_key(key))?;
    profile::check_name(name)?;
    Ok((name, field))
}

fn unknown_key(key: &str) -> CliError {
    CliError::Usage(format!("unknown config key {key:?}; keys: {KEYS}"))
}

/// A Google account address: one `@`, a dot in the domain, no spaces.
pub fn check_email(value: &str) -> Result<(), CliError> {
    let ok = match value.split_once('@') {
        Some((local, domain)) => {
            !local.is_empty()
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
                && !domain.contains('@')
                && !value
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';'))
        }
        None => false,
    };
    if ok {
        Ok(())
    } else {
        Err(CliError::Usage(format!("{value:?} is not an email address")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_and_unset() {
        let mut c = Config::default();
        assert!(c.set("default_profile", "household").is_err());
        c.set("profiles.household.account", "owner@example.com").unwrap();
        c.set("profiles.household.port", "9555").unwrap();
        assert_eq!(c.require_profile(Some("other")).unwrap(), "other");
        assert_eq!(c.account("household").as_deref(), Some("owner@example.com"));
        assert_eq!(c.profile("household").unwrap().port, 9555);
        c.unset("profiles.household.port").unwrap();
        c.unset("profiles.household.account").unwrap();
        assert!(c.profiles.is_empty());
        assert!(c.set("profiles.household.secret", "x").is_err());
        assert!(c.set("nope", "x").is_err());
        assert!(c.set("profiles.household.port", "80").is_err());
        assert!(c.set("profiles.household.dir", "/tmp/p").is_err());
    }

    #[test]
    fn a_lone_profile_is_never_picked() {
        let mut c = Config::default();
        c.set("profiles.household.account", "owner@example.com").unwrap();
        match c.require_profile(None) {
            Err(CliError::Usage(m)) => assert!(m.contains("household") && m.contains("--profile"), "{m}"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(c.require_profile(Some("../x")), Err(CliError::Usage(_))));
    }

    #[test]
    fn an_old_default_profile_key_is_ignored() {
        let c: Config = serde_json::from_str(r#"{"default_profile":"household","profiles":{"household":{}}}"#).unwrap();
        assert!(c.require_profile(None).is_err());
        assert!(!serde_json::to_string(&c).unwrap().contains("default_profile"));
    }

    #[test]
    fn emails() {
        for ok in ["owner@example.com", "a.b+c@sub.example.org"] {
            assert!(check_email(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "owner",
            "@example.com",
            "owner@example",
            "a b@example.com",
            "a@b@example.com",
            "a@.example.com",
        ] {
            assert!(check_email(bad).is_err(), "{bad}");
        }
    }
}
