//! The commands, one module per noun. Each takes the [`Ctx`] the binary
//! builds from its flags and config.

pub mod audience;
pub mod auth;
pub mod branding;
pub mod browser;
pub mod clients;
pub mod test_users;

use pk_cli_config::profile::ProfileName;
use pk_cli_config::ConfigStore;
use pk_cli_core::{CliError, CommonArgs};

use crate::chrome::{Running, Show};
use crate::config::Config;
use crate::console::Console;
use crate::profile::Profile;

/// What every command gets: the global flags, the config and which profile
/// and account they name.
pub struct Ctx<'a> {
    pub common: &'a CommonArgs,
    pub store: &'a ConfigStore,
    pub cfg: Config,
    pub profile_name: ProfileName,
    pub account_flag: Option<String>,
}

impl Ctx<'_> {
    pub fn profile(&self) -> Result<Profile, CliError> {
        self.cfg.profile(&self.profile_name)
    }

    /// The account recorded for the profile at sign-in or by `config set account`.
    pub fn recorded_account(&self) -> Result<Option<String>, CliError> {
        Ok(self.cfg.settings(&self.profile_name)?.account)
    }

    /// The account to act as: `--account`, else the one recorded at sign-in.
    pub fn account(&self) -> Result<String, CliError> {
        let recorded = match &self.account_flag {
            Some(a) => return Ok(a.clone()),
            // Read only when --account names none.
            None => self.recorded_account()?,
        };
        recorded.ok_or_else(|| {
            CliError::Auth(format!(
                "no Google account recorded for profile {p}: run `gconsole --profile {p} auth login --account <email>`",
                p = self.profile_name
            ))
        })
    }

    /// The signed-in console for this profile and account: Chrome started
    /// in the background if it is not running (and stopped when the
    /// returned value drops), a new tab on the project's Google Auth
    /// Platform page (or the console's welcome page without a project).
    pub fn console(&self, project: Option<&str>) -> Result<Console, CliError> {
        self.console_showing(project, Show::Nothing)
    }

    /// [`Ctx::console`], with a window where the owner has a step to do in it.
    pub fn console_showing(&self, project: Option<&str>, show: Show) -> Result<Console, CliError> {
        let account = self.account()?;
        let profile = self.profile()?;
        if !profile.exists() {
            return Err(CliError::Auth(format!(
                "profile {p} has no browser folder yet: run `gconsole --profile {p} auth login --account {account}`",
                p = profile.name
            )));
        }
        let running = Running::ensure(&profile, show)?;
        Console::open(running, &account, project)
    }

    pub fn note(&self, line: &str) {
        if !self.common.quiet {
            eprintln!("{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `--account` names the account without the profile's settings being read; without
    /// it, settings that do not read are the error, not "no account recorded".
    #[test]
    fn the_flag_needs_no_settings() {
        let dir = std::env::temp_dir().join(format!("gconsole-account-{}", std::process::id()));
        let store = ConfigStore::new("gconsole").with_override(Some(dir.join("config.json")));
        let cfg: Config = serde_json::from_str(r#"{"profiles":{"p":{"port":"not a port"}}}"#).unwrap();
        let common = CommonArgs::default();
        let mut ctx = Ctx {
            common: &common,
            store: &store,
            cfg,
            profile_name: ProfileName::parse("p").unwrap(),
            account_flag: Some("owner@example.com".into()),
        };
        assert_eq!(ctx.account().unwrap(), "owner@example.com");
        ctx.account_flag = None;
        let e = ctx.account().unwrap_err();
        assert!(e.to_string().contains("settings of profile"), "{e}");
    }
}
