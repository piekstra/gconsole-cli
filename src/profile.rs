//! Where a Google account's Chrome profile lives, and the DevTools port it
//! gets.
//!
//! One profile per Google account, kept between runs so the owner signs in
//! once. The rules are the google-cloud-console skill's (`gcc.sh`), so a
//! profile made by either is usable by the other:
//!
//! - never in a temporary folder (`/tmp`, `/var/folders`, `$TMPDIR`), which
//!   macOS empties;
//! - no whitespace in the path, so a Chrome process is matched by its exact
//!   `--user-data-dir=` argument in `ps`;
//! - owner-only (`0700`), never a symlink;
//! - a DevTools port derived from the path: `9400 + cksum(path) % 500`, the
//!   POSIX `cksum` of the canonical path, so two accounts' browsers never
//!   share a port and `gcc.sh` picks the same one.

use std::fs;
use std::path::{Path, PathBuf};

use pk_cli_core::CliError;

/// The lowest port a profile can get.
pub const PORT_BASE: u16 = 9400;
/// How many ports profiles spread over.
pub const PORT_SPAN: u32 = 500;

/// A profile resolved for use: its name, folder and port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub dir: PathBuf,
    pub port: u16,
}

impl Profile {
    /// Resolve `dir` for profile `name`, checking the folder rules. The
    /// folder need not exist yet; [`Profile::ensure`] creates it.
    pub fn resolve(name: &str, dir: &Path, port: Option<u16>) -> Result<Profile, CliError> {
        check_name(name)?;
        let dir = canonical(dir)?;
        check_dir(&dir)?;
        let port = port.unwrap_or_else(|| port_for(&dir));
        Ok(Profile {
            name: name.to_string(),
            dir,
            port,
        })
    }

    /// Create the folder owner-only if it is missing, and refuse one that is
    /// a symlink, another user's, or readable by others.
    pub fn ensure(&self) -> Result<(), CliError> {
        if !self.dir.exists() {
            create_private_dir(&self.dir)?;
        }
        check_existing(&self.dir)
    }

    /// Whether the folder exists (a sign-in may have happened there).
    pub fn exists(&self) -> bool {
        self.dir.is_dir()
    }
}

/// `${XDG_DATA_HOME:-~/.local/share}/gconsole/profiles`: a data folder, not
/// a cache, since the profile holds the owner's sign-in. Not macOS's
/// `Application Support`, whose path has a space.
pub fn default_root() -> Result<PathBuf, CliError> {
    let base = match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => home()?.join(".local").join("share"),
    };
    Ok(base.join("gconsole").join("profiles"))
}

fn home() -> Result<PathBuf, CliError> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| CliError::Other("HOME is not set".into()))
}

/// A profile name: letters, digits, `.`, `_` and `-`, at most 64, not
/// starting with a dot.
pub fn check_name(name: &str) -> Result<(), CliError> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if ok {
        Ok(())
    } else {
        Err(CliError::Usage(format!(
            "profile name {name:?}: use letters, digits, '.', '_' and '-' (at most 64, not starting with '.')"
        )))
    }
}

/// The absolute path with symlinks resolved as far as it exists, as zsh's
/// `:A` does, so the port matches `gcc.sh`'s for the same folder.
fn canonical(dir: &Path) -> Result<PathBuf, CliError> {
    let abs = if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| CliError::Other(format!("reading the current folder: {e}")))?
            .join(dir)
    };
    // Resolve the longest existing ancestor, then append the rest.
    let mut existing = abs.as_path();
    let mut rest = Vec::new();
    loop {
        if let Ok(real) = fs::canonicalize(existing) {
            let mut out = real;
            for part in rest.iter().rev() {
                out.push(part);
            }
            return Ok(out);
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                existing = parent;
            }
            _ => return Ok(abs),
        }
    }
}

/// The folder rules that need no filesystem access beyond resolving temp
/// folders.
pub fn check_dir(dir: &Path) -> Result<(), CliError> {
    let text = dir.to_string_lossy();
    if text.chars().any(char::is_whitespace) {
        return Err(CliError::Usage(format!(
            "profile folder {text}: use a path without spaces, so its Chrome can be told apart in ps"
        )));
    }
    for temp in temp_roots() {
        if dir.starts_with(&temp) {
            return Err(CliError::Usage(format!(
                "profile folder {text}: keep it out of temporary folders ({}), which macOS empties",
                temp.display()
            )));
        }
    }
    Ok(())
}

/// Folders macOS (or the system) empties.
fn temp_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = ["/tmp", "/private/tmp", "/var/folders", "/private/var/folders"]
        .iter()
        .map(PathBuf::from)
        .collect();
    let mut extra = vec![std::env::temp_dir()];
    if let Some(t) = std::env::var_os("TMPDIR").filter(|v| !v.is_empty()) {
        extra.push(PathBuf::from(t));
    }
    for t in extra {
        if let Ok(real) = fs::canonicalize(&t) {
            roots.push(real);
        }
        roots.push(t);
    }
    // `/` would refuse everything; a TMPDIR of `/` is not a temp root.
    roots.retain(|r| r.parent().is_some());
    roots
}

fn create_private_dir(dir: &Path) -> Result<(), CliError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|e| CliError::Other(format!("creating {}: {e}", dir.display())))?;
        // `mode` is masked by the umask, and parents get it too; set the
        // profile's own mode exactly.
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(|e| CliError::Other(format!("setting {} to 0700: {e}", dir.display())))
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir).map_err(|e| CliError::Other(format!("creating {}: {e}", dir.display())))
    }
}

fn check_existing(dir: &Path) -> Result<(), CliError> {
    let meta = fs::symlink_metadata(dir).map_err(|e| CliError::Other(format!("reading {}: {e}", dir.display())))?;
    if meta.file_type().is_symlink() {
        return Err(CliError::Usage(format!(
            "profile folder {} is a symlink: name the real folder",
            dir.display()
        )));
    }
    if !meta.is_dir() {
        return Err(CliError::Usage(format!(
            "profile folder {} is not a folder",
            dir.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: getuid has no preconditions and cannot fail.
        let uid = unsafe { libc::getuid() };
        if meta.uid() != uid {
            return Err(CliError::Usage(format!(
                "profile folder {} belongs to another user",
                dir.display()
            )));
        }
        if meta.mode() & 0o077 != 0 {
            return Err(CliError::Usage(format!(
                "profile folder {} is readable by others (mode {:o}): run chmod 700 on it",
                dir.display(),
                meta.mode() & 0o777
            )));
        }
    }
    Ok(())
}

/// `9400 + cksum(path) % 500`, as `gcc.sh` computes it.
pub fn port_for(dir: &Path) -> u16 {
    let sum = cksum(dir.to_string_lossy().as_bytes());
    PORT_BASE + (sum % PORT_SPAN) as u16
}

/// The POSIX `cksum` CRC: polynomial 0x04C11DB7, most significant bit first,
/// the data then its length in bytes (least significant byte first, no
/// trailing zero bytes), complemented.
pub fn cksum(data: &[u8]) -> u32 {
    fn feed(crc: u32, byte: u8) -> u32 {
        let mut crc = crc ^ (u32::from(byte) << 24);
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04C1_1DB7
            } else {
                crc << 1
            };
        }
        crc
    }
    let mut crc = data.iter().fold(0u32, |c, &b| feed(c, b));
    let mut len = data.len();
    while len > 0 {
        crc = feed(crc, (len & 0xff) as u8);
        len >>= 8;
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cksum_matches_posix() {
        // `printf '%s' <input> | cksum` on macOS.
        assert_eq!(cksum(b""), 4_294_967_295);
        assert_eq!(cksum(b"a"), 1_220_704_766);
        assert_eq!(cksum(b"/x"), 1_029_371_383);
        assert_eq!(
            cksum(b"/Users/someone/.local/share/gconsole/profiles/test"),
            4_106_267_234
        );
    }

    #[test]
    fn port_is_gcc_sh_formula() {
        let p = Path::new("/Users/someone/.local/share/gconsole/profiles/test");
        assert_eq!(port_for(p), 9400 + (4_106_267_234u32 % 500) as u16);
    }

    #[test]
    fn names() {
        for ok in ["test", "household", "a.b_c-1"] {
            assert!(check_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", ".hidden", "a b", "a/b", &"x".repeat(65)] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn refuses_temp_and_spaces() {
        assert!(check_dir(Path::new("/tmp/p")).is_err());
        assert!(check_dir(Path::new("/private/var/folders/xy/p")).is_err());
        assert!(check_dir(&std::env::temp_dir().join("p")).is_err());
        assert!(check_dir(Path::new("/Users/someone/Library/Application Support/p")).is_err());
        assert!(check_dir(Path::new("/Users/someone/.local/share/gconsole/profiles/p")).is_ok());
    }

    #[test]
    fn canonical_appends_missing_parts() {
        let base = fs::canonicalize(env!("CARGO_MANIFEST_DIR")).unwrap();
        let p = canonical(&base.join("no-such-dir").join("child")).unwrap();
        assert_eq!(p, base.join("no-such-dir").join("child"));
    }
}
