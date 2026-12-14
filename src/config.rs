//! Non-secret settings: each profile's Google account, Cloud project, folder and port, in
//! the profile's settings (`profiles.<name>.*`, cli-common's `Profiles`). There is no
//! default profile and no variable picks one: every command that uses a sign-in names it
//! with `--profile`. Kept in `${XDG_CONFIG_HOME:-~/.config}/gconsole/config.json`
//! (pk-cli-config).

use std::path::PathBuf;

use pk_cli_config::profile::{ProfileName, Profiles, StoredProfile, NEWER_KEY};
use pk_cli_config::ConfigStore;
use pk_cli_core::CliError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::profile::{self, Profile};

/// The keys `--profile <NAME> config set` takes.
pub const KEYS: &str = "account, project, dir, port";

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    /// The profiles, one per Google account; every command that uses a sign-in names one.
    #[serde(default, skip_serializing_if = "Profiles::is_empty")]
    pub profiles: Profiles,
}

/// One profile's settings.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileConfig {
    /// The Google account signed in there, sent as `authuser=<email>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The Cloud project a command acts on when it is given no `--project`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// The profile's folder, when not the default one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<PathBuf>,
    /// The DevTools port, when not the one derived from the folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

impl ProfileConfig {
    /// `--profile <NAME> config set <key> <value>`, checked.
    pub fn set(&mut self, name: &str, key: &str, value: &str) -> Result<(), CliError> {
        match key {
            "account" => {
                check_email(value)?;
                self.account = Some(value.to_string());
            }
            "project" => self.project = Some(project_id(value).map_err(CliError::Usage)?),
            "dir" => {
                let p = Profile::resolve(name, &PathBuf::from(value), None)?;
                self.dir = Some(p.dir);
            }
            "port" => {
                let port: u16 = value
                    .parse()
                    .ok()
                    .filter(|p| *p >= 1024)
                    .ok_or_else(|| CliError::Usage(format!("port {value:?}: give a number from 1024 to 65535")))?;
                self.port = Some(port);
            }
            _ => return Err(unknown_key("set", key)),
        }
        Ok(())
    }

    /// `--profile <NAME> config unset <key>`.
    pub fn unset(&mut self, key: &str) -> Result<(), CliError> {
        match key {
            "account" => self.account = None,
            "project" => self.project = None,
            "dir" => self.dir = None,
            "port" => self.port = None,
            _ => return Err(unknown_key("unset", key)),
        }
        Ok(())
    }
}

impl Config {
    /// `name`'s settings.
    pub fn settings(&self, name: &ProfileName) -> Result<ProfileConfig, CliError> {
        self.profiles.settings(name)
    }

    /// Resolve profile `name`: its folder and its port.
    pub fn profile(&self, name: &ProfileName) -> Result<Profile, CliError> {
        let stored = self.profiles.stored(name)?;
        profile_of(&stored, &self.settings(name)?)
    }

    /// Every folder a profile names: see [`folders`].
    pub fn used_folders(&self) -> Result<Vec<PathBuf>, CliError> {
        folders(&self.profiles)
    }
}

/// The folder each of `profiles` names, by its `dir` setting or its storage name, whether
/// or not the folder passes its checks: a folder a profile names is never a leftover. A
/// profile whose entry does not read is an error, since what it names is unknown.
pub fn folders(profiles: &Profiles) -> Result<Vec<PathBuf>, CliError> {
    let root = profile::default_root()?;
    let mut used = Vec::new();
    for name in profiles.names() {
        let stored = profiles.stored(name)?;
        let settings: ProfileConfig = profiles.settings(name)?;
        used.push(match settings.dir {
            Some(d) => d,
            None => root.join(stored.storage().as_str()),
        });
    }
    Ok(used)
}

/// gconsole 0.2 and earlier took profile names cli-common does not (capitals, `.`), and a config
/// with one would not read at all. Each such profile is renamed, in one locked write,
/// to its name in lower case with every other character a `-`, and keeps its folder
/// (`dir`). Returns `(old, new)` for each. A name whose new form is taken or no name is
/// an error naming the profile and what to do.
pub fn rename_old_names(store: &ConfigStore) -> Result<Vec<(String, String)>, CliError> {
    if old_names(store)?.is_empty() {
        return Ok(Vec::new());
    }
    let root = profile::default_root()?;
    let path = store.path()?;
    let mut renamed = Vec::new();
    store.update(|v: &mut Value| {
        renamed.clear();
        let Some(map) = v.get_mut("profiles").and_then(Value::as_object_mut) else {
            return Ok(());
        };
        let names: Vec<String> = map.keys().cloned().collect();
        for old in names {
            if ProfileName::parse(&old).is_ok() || old == NEWER_KEY {
                continue;
            }
            let new = alias_of(&old);
            if ProfileName::parse(&new).is_err() || map.contains_key(&new) {
                return Err(CliError::Usage(format!(
                    "profile `{old}` of gconsole 0.2 or earlier has a name gconsole no longer takes, and \
                     `{new}` is taken or no name either: rename it in {} to 1 to 32 lowercase \
                     letters, digits, `-` or `_`, and give it `\"dir\": \"{}\"` to keep its folder",
                    path.display(),
                    root.join(&old).display()
                )));
            }
            let mut entry = map.remove(&old).unwrap_or_default();
            if !entry.is_object() {
                entry = Value::Object(Default::default());
            }
            if entry.get("dir").is_none() {
                entry["dir"] = Value::String(root.join(&old).to_string_lossy().to_string());
            }
            map.insert(new.clone(), entry);
            renamed.push((old, new));
        }
        Ok(())
    })?;
    Ok(renamed)
}

/// What [`rename_old_names`] would rename, `(old, new)`, without writing: for a command
/// that only reads the config.
pub fn old_names(store: &ConfigStore) -> Result<Vec<(String, String)>, CliError> {
    let raw: Value = store.load()?;
    Ok(raw
        .get("profiles")
        .and_then(Value::as_object)
        .map(|m| {
            m.keys()
                .filter(|k| ProfileName::parse(k).is_err() && *k != NEWER_KEY)
                .map(|k| (k.clone(), alias_of(k)))
                .collect()
        })
        .unwrap_or_default())
}

/// `name` in lower case, every character but a letter, digit, `-` or `_` a `-`.
fn alias_of(name: &str) -> String {
    name.chars()
        .map(|c| match c.to_ascii_lowercase() {
            c @ ('a'..='z' | '0'..='9' | '-' | '_') => c,
            _ => '-',
        })
        .collect()
}

/// The folder and port of `stored` with `settings`: the `dir` setting, else the default
/// root's folder named after its storage name, which a rename does not change. A profile
/// from before storage names has its name there, so its folder stays `<root>/<name>`.
pub fn profile_of(stored: &StoredProfile, settings: &ProfileConfig) -> Result<Profile, CliError> {
    let dir = match &settings.dir {
        Some(d) => d.clone(),
        None => profile::default_root()?.join(stored.storage().as_str()),
    };
    Profile::resolve(stored.name().as_str(), &dir, settings.port)
}

/// A Cloud project id: 6 to 30 lowercase letters, digits and hyphens, starting with a
/// letter and not ending with a hyphen.
pub fn project_id(s: &str) -> Result<String, String> {
    let ok = (6..=30).contains(&s.len())
        && s.starts_with(|c: char| c.is_ascii_lowercase())
        && !s.ends_with('-')
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(s.to_string())
    } else {
        Err("a project id is 6 to 30 lowercase letters, digits and hyphens, starting with a letter (the id, not the name or number)".into())
    }
}

/// The refusal of a key of 0.2 and earlier by `config <verb>`: per-profile keys take `--profile`
/// now, and a whole profile is `profiles remove`'s.
pub fn unknown_key(verb: &str, key: &str) -> CliError {
    if let Some(rest) = key.strip_prefix("profiles.") {
        let way = match (rest.rsplit_once('.'), verb) {
            (Some((name, field)), "set") => {
                format!("gconsole --profile {name} config set {field} <VALUE>")
            }
            (Some((name, field)), _) => format!("gconsole --profile {name} config unset {field}"),
            (None, _) => format!("gconsole profiles remove {rest}"),
        };
        return CliError::Usage(format!("`{key}` is no longer a key: run `{way}`"));
    }
    CliError::Usage(format!(
        "unknown config key {key:?}; keys: {KEYS}, with --profile <NAME>"
    ))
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
        let mut c = ProfileConfig::default();
        c.set("household", "account", "owner@example.com").unwrap();
        c.set("household", "port", "9555").unwrap();
        c.set("household", "project", "sample-project-1").unwrap();
        assert_eq!(c.account.as_deref(), Some("owner@example.com"));
        assert_eq!(c.port, Some(9555));
        c.unset("port").unwrap();
        c.unset("account").unwrap();
        c.unset("project").unwrap();
        assert_eq!(c, ProfileConfig::default());
        assert!(c.set("household", "secret", "x").is_err());
        assert!(c.set("household", "port", "80").is_err());
        assert!(c.set("household", "project", "Not A Project").is_err());
        assert!(c.set("household", "dir", "/tmp/p").is_err());
    }

    #[test]
    fn a_key_of_0_1_names_the_new_form() {
        let mut c = ProfileConfig::default();
        let e = c
            .set("household", "profiles.household.account", "owner@example.com")
            .unwrap_err();
        assert!(
            e.to_string()
                .contains("gconsole --profile household config set account <VALUE>"),
            "{e}"
        );
        let e = c.unset("profiles.household.account").unwrap_err();
        assert!(
            e.to_string()
                .contains("gconsole --profile household config unset account"),
            "{e}"
        );
        let e = c.unset("profiles.household").unwrap_err();
        assert!(e.to_string().contains("gconsole profiles remove household"), "{e}");
    }

    #[test]
    fn a_config_of_0_1_reads_as_profiles() {
        let c: Config = serde_json::from_str(
            r#"{"default_profile":"household","profiles":{"household":{"account":"owner@example.com","port":9555}}}"#,
        )
        .unwrap();
        let name = ProfileName::parse("household").unwrap();
        let s = c.settings(&name).unwrap();
        assert_eq!(s.account.as_deref(), Some("owner@example.com"));
        assert_eq!(s.port, Some(9555));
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
