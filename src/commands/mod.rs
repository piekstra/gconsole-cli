//! The commands, one module per noun. Each takes the [`Ctx`] the binary
//! builds from its flags and config.

pub mod audience;
pub mod auth;
pub mod branding;
pub mod browser;
pub mod clients;
pub mod test_users;

use pk_cli_config::ConfigStore;
use pk_cli_core::{CliError, CommonArgs};

use crate::chrome::Running;
use crate::config::Config;
use crate::console::Console;
use crate::profile::Profile;

/// What every command gets: the global flags, the config and which profile
/// and account they name.
pub struct Ctx<'a> {
    pub common: &'a CommonArgs,
    pub store: &'a ConfigStore,
    pub cfg: Config,
    pub profile_name: String,
    pub account_flag: Option<String>,
}

impl Ctx<'_> {
    pub fn profile(&self) -> Result<Profile, CliError> {
        self.cfg.profile(&self.profile_name)
    }

    /// The account to act as: `--account`, else the one recorded at sign-in.
    pub fn account(&self) -> Result<String, CliError> {
        self.account_flag
            .clone()
            .or_else(|| self.cfg.account(&self.profile_name))
            .ok_or_else(|| {
                CliError::Auth(format!(
                    "no Google account recorded for profile {p}: run `gconsole auth login --profile {p} --account <email>`",
                    p = self.profile_name
                ))
            })
    }

    /// The signed-in console for this profile and account: Chrome started
    /// in the background if it is not running (and stopped when the
    /// returned value drops), a new tab on the project's Google Auth
    /// Platform page (or the console's welcome page without a project).
    pub fn console(&self, project: Option<&str>) -> Result<Console, CliError> {
        let account = self.account()?;
        let profile = self.profile()?;
        if !profile.exists() {
            return Err(CliError::Auth(format!(
                "profile {p} has no browser folder yet: run `gconsole auth login --profile {p} --account {account}`",
                p = profile.name
            )));
        }
        let running = Running::ensure(&profile)?;
        Console::open(running, &account, project)
    }

    pub fn note(&self, line: &str) {
        if !self.common.quiet {
            eprintln!("{line}");
        }
    }
}
