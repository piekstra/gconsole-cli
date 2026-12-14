//! `gconsole profiles …` over cli-common's shared command: what a profile keeps is its
//! Chrome folder ([`config::profile_of`]), named after its storage name, so a rename moves
//! nothing.
//!
//! A Chrome folder under the default root that no profile names may hold a Google
//! session its owner signed in to by hand (`gcc.sh`): it is never deleted but by
//! `profiles leftovers --remove`, and `profiles add <NAME>` takes over `<root>/<NAME>`
//! when nothing names it ([`take_over`]).

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use pk_cli_config::profile::command::{update_in, Change, DropEntry, ProfileHost};
use pk_cli_config::profile::leftovers::{Leftover, Leftovers, LeftoversArgs};
use pk_cli_config::profile::{DefaultHelp, ProfileName, Profiles, StorageName, StoredProfile};
use pk_cli_config::ConfigStore;
use pk_cli_core::CliError;

use crate::chrome;
use crate::config::{self, Config, ProfileConfig};
use crate::profile::{self, Profile};

/// The binary's name.
pub const BIN: &str = "gconsole";

/// The profiles of a config file.
pub struct Host<'a> {
    pub store: &'a ConfigStore,
    /// The folders `profiles add` took over, by profile: what to say once it is done.
    pub taken: RefCell<Vec<(ProfileName, PathBuf)>>,
}

impl<'a> Host<'a> {
    pub fn new(store: &'a ConfigStore) -> Self {
        Host {
            store,
            taken: RefCell::default(),
        }
    }
}

impl ProfileHost for Host<'_> {
    type Help = DefaultHelp;

    fn bin(&self) -> &str {
        BIN
    }

    fn load(&self) -> Result<Profiles, CliError> {
        Ok(self.store.load::<Config>()?.profiles)
    }

    fn save(&self, profiles: &Profiles) -> Result<(), CliError> {
        self.update(&mut |now| {
            *now = profiles.clone();
            Ok(())
        })
    }

    /// One locked write: the change, and for a profile it adds, the take-over of the
    /// folder of its name ([`take_over`]), so no other run comes between the two.
    fn update(&self, change: Change<'_>) -> Result<(), CliError> {
        let root = profile::default_root()?;
        let mut with_take_over = |profiles: &mut Profiles| {
            self.taken.borrow_mut().clear();
            let before = profiles.clone();
            change(profiles)?;
            let storages: Vec<String> = before
                .names()
                .filter_map(|n| before.stored(n).ok())
                .map(|s| s.storage().as_str().to_string())
                .collect();
            let added: Vec<ProfileName> = profiles
                .names()
                .filter(|n| !before.contains(n))
                .filter(|n| {
                    // A rename keeps its storage name: only a new one is an add.
                    profiles
                        .stored(n)
                        .is_ok_and(|s| !storages.iter().any(|t| t == s.storage().as_str()))
                })
                .cloned()
                .collect();
            for name in added {
                if let Some(dir) = take_over(profiles, &root, &name)? {
                    self.taken.borrow_mut().push((name, dir));
                }
            }
            Ok(())
        };
        update_in(self.store, |cfg: &mut Config| &mut cfg.profiles, &mut with_take_over)
    }

    /// Stop the profile's Chrome and delete its folder, which signs it out; then drop it
    /// from the config. A folder already gone is no error, so a second run finishes one
    /// that stopped halfway.
    fn remove_data(&self, gone: &StoredProfile, drop_entry: DropEntry<'_>) -> Result<(), CliError> {
        let settings: ProfileConfig = self.store.load::<Config>()?.settings(gone.name())?;
        let folder = config::profile_of(gone, &settings)?;
        remove_folder(&folder)?;
        drop_entry()
    }

    fn leftovers(&self, _: &LeftoversArgs, found: &mut Leftovers) -> Result<(), CliError> {
        let used = self.store.load::<Config>()?.used_folders()?;
        for (name, _) in unnamed_folders(&profile::default_root()?, &used) {
            if let Ok(storage) = StorageName::parse(&name) {
                found.browser_profile(storage);
            }
        }
        Ok(())
    }

    fn remove_leftover(&self, left: &Leftover) -> Result<(), CliError> {
        let dir = profile::default_root()?.join(left.storage_name.as_str());
        let used = self.store.load::<Config>()?.used_folders()?;
        if used.iter().any(|u| same(u, &dir)) {
            return Err(CliError::Usage(format!(
                "{} is a profile's folder now; `gconsole profiles remove` removes it",
                dir.display()
            )));
        }
        remove_folder(&Profile::resolve(left.storage_name.as_str(), &dir, None)?)
    }
}

/// Stop the Chrome running on `folder` and delete the folder, when it is one.
fn remove_folder(folder: &Profile) -> Result<(), CliError> {
    chrome::stop(folder)?;
    if !folder.exists() {
        return Ok(());
    }
    check_is_chrome_profile(&folder.dir)?;
    std::fs::remove_dir_all(&folder.dir).map_err(|e| CliError::Other(format!("removing {}: {e}", folder.dir.display())))
}

/// The folders under `root` that none of `used` is, by name.
fn unnamed_folders(root: &Path, used: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
        .filter(|(n, p)| profile::check_name(n).is_ok() && !used.iter().any(|u| same(u, p)))
        .collect();
    out.sort();
    out
}

fn same(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    canon(a) == canon(b)
}

/// For `name`, just added: a Chrome folder `<root>/<name>` that no profile names becomes
/// its folder (`dir`), so a sign-in made there (by `gcc.sh`, or by gconsole 0.2 or earlier) is kept.
fn take_over(profiles: &mut Profiles, root: &Path, name: &ProfileName) -> Result<Option<PathBuf>, CliError> {
    let folder = root.join(name.as_str());
    if !folder.is_dir() {
        return Ok(None);
    }
    let used = config::folders(profiles)?;
    if used.iter().any(|u| same(u, &folder)) {
        return Ok(None);
    }
    let mut settings: ProfileConfig = profiles.settings(name)?;
    let dir = Profile::resolve(name.as_str(), &folder, None)?.dir;
    settings.dir = Some(dir.clone());
    profiles.set_settings(name, &settings)?;
    Ok(Some(dir))
}

/// Refuse to remove a folder that is not empty and holds no Chrome profile, in case the
/// config names the wrong one.
pub fn check_is_chrome_profile(dir: &Path) -> Result<(), CliError> {
    let empty = std::fs::read_dir(dir).map(|mut d| d.next().is_none()).unwrap_or(false);
    if empty || dir.join("Local State").is_file() {
        Ok(())
    } else {
        Err(CliError::Usage(format!(
            "{} does not look like a Chrome profile (no Local State): not removing it",
            dir.display()
        )))
    }
}
