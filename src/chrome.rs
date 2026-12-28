//! The profile's Chrome: found by its exact `--user-data-dir=` argument,
//! started with a loopback DevTools port, and stopped.
//!
//! With no window (`--headless=new`), so that no command takes the keyboard
//! from whoever is typing. This mode reads the profile's saved sign-in; the
//! older headless mode did not. A window opens only for a step the owner does
//! in it ([`Show::Window`]). Real Chrome and not Playwright's Chromium, which
//! Google often refuses to sign in.
//!
//! The DevTools port has no authentication: while it is open, any process on
//! this machine can drive the signed-in account. So a command that starts
//! Chrome stops it when it is done ([`Running`]), Ctrl-C included, and only
//! `browser start` or `auth login --keep-open` leave it running.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use pk_cli_core::CliError;
use serde_json::json;

use crate::cdp::{self, Cdp};
use crate::profile::Profile;

/// How long a start waits for the debug port.
const START_TIMEOUT: Duration = Duration::from_secs(30);
/// How long Chrome gets to finish starting before its first window opens.
const SETTLE: Duration = Duration::from_millis(1500);
/// How long a stop waits for Chrome to quit by itself, and again after
/// SIGTERM.
const QUIT_TIMEOUT: Duration = Duration::from_secs(5);

/// Whether Chrome shows a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    /// None: for everything the CLI does itself.
    Nothing,
    /// One, meant to open behind the owner's others, for a step they do in it.
    /// macOS can still bring it forward as it opens.
    Window,
}

/// What is on the profile's port and in its folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// This profile's Chrome listens on the profile's port.
    Ours,
    /// No Chrome runs on this profile, and the port is free.
    Stopped,
    /// Something other than this profile's Chrome holds the port.
    PortTaken,
    /// This profile's Chrome runs, on another port (`Some`) or with none.
    ElsewhereOpen(Option<u16>),
}

/// The Chrome binary: `GCONSOLE_CHROME`, else Google Chrome where it is
/// usually installed.
pub fn binary() -> Result<PathBuf, CliError> {
    if let Some(p) = std::env::var_os("GCONSOLE_CHROME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(p));
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "macos") {
        let app = "Google Chrome.app/Contents/MacOS/Google Chrome";
        candidates.push(Path::new("/Applications").join(app));
        if let Some(home) = std::env::var_os("HOME") {
            candidates.push(Path::new(&home).join("Applications").join(app));
        }
    } else {
        for dir in std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
            .unwrap_or_default()
        {
            for name in ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"] {
                candidates.push(dir.join(name));
            }
        }
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| CliError::Other("Google Chrome is not installed (or set GCONSOLE_CHROME to its binary)".into()))
}

/// The pids of Chrome processes started on exactly this profile: an
/// argument equal to `--user-data-dir=<dir>`, so a profile whose path only
/// begins with this one is not matched.
pub fn profile_pids(dir: &Path) -> Vec<u32> {
    let out = match Command::new("ps")
        .args(["-axo", "pid=,command="])
        .stderr(Stdio::null())
        .output()
    {
        Ok(o) => o,
        Err(_) => return Vec::new(),
    };
    pids_in_ps(&String::from_utf8_lossy(&out.stdout), dir)
}

/// [`profile_pids`] over `ps -axo pid=,command=` output.
pub fn pids_in_ps(ps: &str, dir: &Path) -> Vec<u32> {
    let want = format!("--user-data-dir={}", dir.display());
    let own = std::process::id();
    ps.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let pid: u32 = words.next()?.parse().ok()?;
            (pid != own && words.any(|w| w == want)).then_some(pid)
        })
        .collect()
}

/// The pid listening on `port` on this machine, if any.
fn listener_pid(port: u16) -> Option<u32> {
    let out = Command::new("lsof")
        .args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-t"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).lines().next()?.trim().parse().ok()
}

/// The `--remote-debugging-port=` one of `pids` was started with.
fn debug_port_of(pids: &[u32]) -> Option<u16> {
    let list = pids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
    let out = Command::new("ps").args(["-o", "command=", "-p", &list]).output().ok()?;
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .find_map(|w| w.strip_prefix("--remote-debugging-port=")?.parse().ok())
}

/// What runs on the profile and its port now.
pub fn state(profile: &Profile) -> State {
    let pids = profile_pids(&profile.dir);
    match listener_pid(profile.port) {
        Some(pid) if pids.contains(&pid) => State::Ours,
        Some(_) => State::PortTaken,
        None if pids.is_empty() => State::Stopped,
        None => State::ElsewhereOpen(debug_port_of(&pids)),
    }
}

/// The error for a state a command cannot use.
fn unusable(profile: &Profile, state: &State) -> CliError {
    match state {
        State::PortTaken => CliError::Other(format!(
            "port {} is held by something other than profile {}'s Chrome",
            profile.port, profile.name
        )),
        State::ElsewhereOpen(Some(p)) => CliError::Other(format!(
            "profile {n}'s Chrome is already running on port {p}: close it (gconsole browser stop --profile {n}), then try again",
            n = profile.name
        )),
        State::ElsewhereOpen(None) => CliError::Other(format!(
            "profile {n}'s Chrome is open without a DevTools port: close that window (or run gconsole browser stop --profile {n}), then try again",
            n = profile.name
        )),
        State::Ours | State::Stopped => CliError::Other("unexpected Chrome state".into()),
    }
}

/// The profile whose Chrome this process started, for the Ctrl-C handler.
static STARTED: Mutex<Option<PathBuf>> = Mutex::new(None);

// The interrupt handler exits without unwinding. Hold the setup tab here
// so both paths close the same target, even in a browser we did not start.
// The helper owns a browser connection. A signal sent only to the parent
// must wait for the command loop to kill and reap it before exit.
static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static HELPER: Mutex<()> = Mutex::new(());

pub fn helper_guard() -> Result<std::sync::MutexGuard<'static, ()>, CliError> {
    let guard = HELPER.lock().map_err(|_| CliError::Other("setup unavailable".into()))?;
    if interrupted() {
        return Err(CliError::Other("interrupted".into()));
    }
    Ok(guard)
}
pub fn interrupted() -> bool {
    CANCEL.load(std::sync::atomic::Ordering::SeqCst)
}

static SETUP_TAB: Mutex<Option<crate::page::Tab>> = Mutex::new(None);

pub struct SetupTab(());

impl SetupTab {
    pub fn register(tab: crate::page::Tab) -> Result<Self, CliError> {
        let mut slot = SETUP_TAB
            .lock()
            .map_err(|_| CliError::Other("setup cleanup unavailable".into()))?;
        if slot.is_some() {
            return Err(CliError::Other("setup is already running".into()));
        }
        *slot = Some(tab);
        Ok(Self(()))
    }
}

pub(crate) fn close_setup<T>(slot: &Mutex<Option<T>>) {
    // Hold the mutex until Drop finishes, so a concurrent interrupt
    // cannot exit while the close request is still in flight.
    let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    drop(guard.take());
}

impl Drop for SetupTab {
    fn drop(&mut self) {
        close_setup(&SETUP_TAB)
    }
}

/// Stop Chrome on Ctrl-C, SIGTERM or SIGHUP (a closed terminal) if this process
/// started it, then exit 130. Without a window nobody would see it still run.
pub fn install_interrupt_handler() {
    let _ = ctrlc::set_handler(|| {
        CANCEL.store(true, std::sync::atomic::Ordering::SeqCst);
        let _guard = HELPER.lock().unwrap_or_else(|e| e.into_inner());
        close_setup(&SETUP_TAB);
        if let Ok(guard) = STARTED.lock() {
            if let Some(dir) = guard.as_ref() {
                signal_all(&profile_pids(dir), Signal::Term);
                // The owner's tabs go back once nothing writes there any more.
                if wait_gone(dir, QUIT_TIMEOUT) {
                    if let Err(e) = put_tabs_back(dir) {
                        eprintln!("warning: {e}");
                    }
                }
            }
        }
        eprintln!("interrupted");
        std::process::exit(130);
    });
}

/// Start the profile's Chrome, behind the owner's other windows. Only
/// [`front`] brings it forward.
pub fn start(profile: &Profile, show: Show) -> Result<(), CliError> {
    match state(profile) {
        State::Ours => return Ok(()),
        State::Stopped => {}
        other => return Err(unusable(profile, &other)),
    }
    profile.ensure()?;
    let bin = binary()?;
    set_tabs_aside(&profile.dir)?;
    // A start that fails half way leaves no Chrome behind, and the tabs in place.
    launch(profile, &bin, show).inspect_err(|_| {
        if let Err(e) = stop(profile) {
            eprintln!("warning: {e}");
        }
    })
}

fn chrome_args(profile: &Profile, show: Show) -> Vec<String> {
    let mut args = vec![
        format!("--user-data-dir={}", profile.dir.display()),
        format!("--remote-debugging-port={}", profile.port),
        "--remote-debugging-address=127.0.0.1".to_string(),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        // Chrome shows its own first window as the active one: it starts with
        // none, and `first_window` opens one in the background.
        "--no-startup-window".to_string(),
    ];
    if show == Show::Nothing {
        args.push("--headless=new".into());
        // The console folds its menus away in a narrow page.
        args.push("--window-size=1400,1000".into());
    }
    args
}

fn launch(profile: &Profile, bin: &Path, show: Show) -> Result<(), CliError> {
    spawn(bin, &chrome_args(profile, show), show)?;
    let deadline = Instant::now() + START_TIMEOUT;
    while Instant::now() < deadline {
        if cdp::version(profile.port).is_some() && state(profile) == State::Ours {
            // The port answers before Chrome has finished starting; a window
            // opened that early can come forward.
            if show == Show::Window {
                std::thread::sleep(SETTLE);
            }
            return first_window(profile.port);
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    Err(CliError::Upstream(format!(
        "Chrome did not open its DevTools port {} within {}s",
        profile.port,
        START_TIMEOUT.as_secs()
    )))
}

/// Where a profile that restores its last tabs keeps them. Chrome has no flag
/// that opens a prepared profile without them. Seen in Chrome 159; where a
/// version keeps them elsewhere, nothing is moved.
const TABS: &str = "Default/Sessions";
const ASIDE: &str = "Default/Sessions.set-aside";

/// Restored tabs come to the front with the first window, so they wait aside
/// while Chrome works. One already aside is the owner's, from a run that was cut
/// short: then the tabs in place are only gconsole's own.
fn set_tabs_aside(dir: &Path) -> Result<(), CliError> {
    let (tabs, aside) = (dir.join(TABS), dir.join(ASIDE));
    if !tabs.exists() {
        return Ok(());
    }
    if aside.exists() {
        std::fs::remove_dir_all(&tabs)
    } else {
        std::fs::rename(&tabs, &aside)
    }
    .map_err(|e| CliError::Other(format!("setting the profile's saved tabs aside: {e}")))
}

/// Put the owner's tabs back once Chrome has quit.
fn put_tabs_back(dir: &Path) -> Result<(), CliError> {
    let (tabs, aside) = (dir.join(TABS), dir.join(ASIDE));
    if !aside.exists() {
        return Ok(());
    }
    let removed = match std::fs::remove_dir_all(&tabs) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    removed
        .and_then(|()| std::fs::rename(&aside, &tabs))
        .map_err(|e| CliError::Other(format!("putting the profile's saved tabs back: {e}")))
}

/// The window the commands' tabs open in, behind the owner's.
fn first_window(port: u16) -> Result<(), CliError> {
    Cdp::connect(port)?.call(
        None,
        "Target.createTarget",
        json!({"url": "about:blank", "background": true, "newWindow": true}),
        Duration::from_secs(10),
    )?;
    Ok(())
}

/// Launch Chrome detached from this process, so it outlives a command that
/// keeps it open. One with a window goes through `open -n -g` on macOS, which
/// does not ask for it to come forward.
fn spawn(bin: &Path, args: &[String], show: Show) -> Result<(), CliError> {
    let bundle = bin
        .ancestors()
        .find(|p| show == Show::Window && p.extension().is_some_and(|e| e == "app"));
    let mut cmd = match bundle {
        Some(app) if cfg!(target_os = "macos") => {
            let mut c = Command::new("open");
            c.args(["-n", "-g"]);
            c.arg("-a").arg(app).arg("--args").args(args);
            c
        }
        _ => {
            let mut c = Command::new(bin);
            c.args(args);
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                // SAFETY: setsid is async-signal-safe and touches no memory of
                // this process.
                unsafe {
                    c.pre_exec(|| {
                        libc::setsid();
                        Ok(())
                    });
                }
            }
            c
        }
    };
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = cmd
        .spawn()
        .map_err(|e| CliError::Other(format!("starting Chrome ({}): {e}", bin.display())))?;
    if bundle.is_some() && cfg!(target_os = "macos") {
        // `open` returns once Launch Services has the request.
        let _ = child.wait();
    }
    Ok(())
}

/// Bring the profile's window forward, on the tab the owner has to act in: the
/// one gconsole opened, not the blank one Chrome starts with. The only way
/// forward, for an owner who has said they are ready.
pub fn front(profile: &Profile) -> Result<(), CliError> {
    let pids = profile_pids(&profile.dir);
    if is_headless(&pids) {
        return Err(no_window(profile));
    }
    let state = state(profile);
    if state == State::Ours {
        let mut cdp = Cdp::connect(profile.port)?;
        let targets = cdp.call(None, "Target.getTargets", json!({}), Duration::from_secs(5))?;
        if let Some(id) = tab_to_act_in(&targets) {
            cdp.call(
                None,
                "Target.activateTarget",
                json!({ "targetId": id }),
                Duration::from_secs(5),
            )?;
        }
    }
    let pid = pids.iter().copied().find(|p| is_browser(*p)).ok_or_else(|| {
        CliError::Other(format!(
            "profile {n}'s Chrome is not running: gconsole --profile {n} browser start",
            n = profile.name
        ))
    })?;
    if !cfg!(target_os = "macos") {
        return Err(CliError::Other(
            "bringing the window forward works on macOS only: click it".into(),
        ));
    }
    let script = format!(
        "ObjC.import('AppKit'); $.NSRunningApplication.runningApplicationWithProcessIdentifier({pid}).activateWithOptions(3)"
    );
    let out = Command::new("osascript")
        .args(["-l", "JavaScript", "-e", &script])
        .stderr(Stdio::null())
        .output()
        .map_err(|e| CliError::Other(format!("osascript: {e}")))?;
    if String::from_utf8_lossy(&out.stdout).trim() != "true" {
        return Err(CliError::Other(
            "macOS did not bring the window forward: click it".into(),
        ));
    }
    Ok(())
}

/// The first page that is on a site, in Chrome's order (last used first).
fn tab_to_act_in(targets: &serde_json::Value) -> Option<String> {
    targets["targetInfos"]
        .as_array()?
        .iter()
        .find(|t| t["type"] == "page" && t["url"].as_str().is_some_and(|u| u.starts_with("https://")))?["targetId"]
        .as_str()
        .map(str::to_string)
}

/// Whether the Chrome of these pids runs without a window.
fn is_headless(pids: &[u32]) -> bool {
    pids.iter().any(|p| has_headless_flag(&command_of(*p)))
}

fn has_headless_flag(command: &str) -> bool {
    command
        .split_whitespace()
        .any(|w| w == "--headless" || w.starts_with("--headless="))
}

fn no_window(profile: &Profile) -> CliError {
    CliError::Other(format!(
        "profile {n}'s Chrome runs without a window: gconsole --profile {n} browser stop, then browser start --window",
        n = profile.name
    ))
}

fn command_of(pid: u32) -> String {
    Command::new("ps")
        .args(["-ww", "-o", "command=", "-p", &pid.to_string()])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// Whether `pid` is the browser itself and not one of its helpers.
fn is_browser(pid: u32) -> bool {
    let command = command_of(pid);
    !command.is_empty() && !command.contains(" --type=")
}

/// Stop every Chrome of this profile, on whatever port it runs: ask it to
/// quit over the debug port (so it writes its cookies), then SIGTERM, then
/// SIGKILL. Returns whether anything was running.
pub fn stop(profile: &Profile) -> Result<bool, CliError> {
    // `quit` answers only once no Chrome of the profile is left.
    let stopped = quit(profile)?;
    put_tabs_back(&profile.dir)?;
    Ok(stopped)
}

fn quit(profile: &Profile) -> Result<bool, CliError> {
    let pids = profile_pids(&profile.dir);
    if pids.is_empty() {
        return Ok(false);
    }
    if state(profile) == State::Ours {
        if let Ok(mut cdp) = Cdp::connect(profile.port) {
            let _ = cdp.call(None, "Browser.close", json!({}), Duration::from_secs(2));
        }
        if wait_gone(&profile.dir, QUIT_TIMEOUT) {
            return Ok(true);
        }
    }
    signal_all(&profile_pids(&profile.dir), Signal::Term);
    if wait_gone(&profile.dir, QUIT_TIMEOUT) {
        return Ok(true);
    }
    signal_all(&profile_pids(&profile.dir), Signal::Kill);
    if wait_gone(&profile.dir, QUIT_TIMEOUT) {
        return Ok(true);
    }
    let left = profile_pids(&profile.dir);
    Err(CliError::Other(format!(
        "profile {}'s Chrome is still running (pids {left:?})",
        profile.name
    )))
}

fn wait_gone(dir: &Path, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if profile_pids(dir).is_empty() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

enum Signal {
    Term,
    Kill,
}

fn signal_all(pids: &[u32], signal: Signal) {
    #[cfg(unix)]
    for &pid in pids {
        let sig = match signal {
            Signal::Term => libc::SIGTERM,
            Signal::Kill => libc::SIGKILL,
        };
        // SAFETY: kill has no memory preconditions; a pid that has exited
        // only makes it fail.
        unsafe {
            libc::kill(pid as libc::pid_t, sig);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (pids, signal);
    }
}

/// The profile's Chrome for one command: started here (and stopped on drop)
/// when it was not running, or the one already running, which is left
/// alone.
pub struct Running {
    pub profile: Profile,
    started_here: bool,
    keep: bool,
}

impl Running {
    /// Use the profile's running Chrome, or start one. A step that needs a window
    /// refuses a running Chrome that has none.
    pub fn ensure(profile: &Profile, show: Show) -> Result<Running, CliError> {
        let s = state(profile);
        let started_here = match s {
            State::Ours if show == Show::Window && is_headless(&profile_pids(&profile.dir)) => {
                return Err(no_window(profile))
            }
            State::Ours => {
                // Nobody sees one that a killed command left behind.
                if is_headless(&profile_pids(&profile.dir)) {
                    eprintln!(
                        "note: profile {n}'s Chrome was already running without a window, with its DevTools port open, and stays running: `gconsole --profile {n} browser stop` ends it",
                        n = profile.name
                    );
                }
                false
            }
            State::Stopped => {
                if let Ok(mut g) = STARTED.lock() {
                    *g = Some(profile.dir.clone());
                }
                start(profile, show)?;
                true
            }
            other => return Err(unusable(profile, &other)),
        };
        Ok(Running {
            profile: profile.clone(),
            started_here,
            keep: false,
        })
    }

    /// Leave Chrome running when this guard drops.
    pub fn keep_open(&mut self) {
        self.keep = true;
        if let Ok(mut g) = STARTED.lock() {
            *g = None;
        }
    }

    pub fn started_here(&self) -> bool {
        self.started_here
    }

    pub fn port(&self) -> u16 {
        self.profile.port
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.started_here && !self.keep {
            if let Err(e) = stop(&self.profile) {
                eprintln!("warning: {e}");
            }
            if let Ok(mut g) = STARTED.lock() {
                *g = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_shows_the_tab_with_a_site() {
        let targets = json!({"targetInfos": [
            {"type": "page", "targetId": "A", "url": "about:blank"},
            {"type": "iframe", "targetId": "B", "url": "https://example.com/frame"},
            {"type": "page", "targetId": "C", "url": "https://accounts.google.com/v3/signin"},
        ]});
        assert_eq!(tab_to_act_in(&targets).as_deref(), Some("C"));
        assert_eq!(tab_to_act_in(&json!({"targetInfos": []})), None);
    }

    #[test]
    fn saved_tabs_wait_aside_and_come_back() {
        let dir = std::env::temp_dir().join(format!("gconsole-tabs-{}", std::process::id()));
        let tabs = dir.join(TABS);
        let write = |text: &str| {
            std::fs::create_dir_all(&tabs).unwrap();
            std::fs::write(tabs.join("Session_1"), text).unwrap();
        };
        let read = || std::fs::read_to_string(tabs.join("Session_1")).unwrap();
        write("owner");
        set_tabs_aside(&dir).unwrap();
        assert!(!tabs.exists());
        // A run cut short leaves gconsole's own tabs: the owner's stay aside.
        write("gconsole");
        set_tabs_aside(&dir).unwrap();
        write("gconsole");
        put_tabs_back(&dir).unwrap();
        assert_eq!(read(), "owner");
        put_tabs_back(&dir).unwrap();
        assert_eq!(read(), "owner");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_window_only_where_the_owner_acts() {
        let dir = Path::new("/Users/someone/.local/share/gconsole/profiles/demo");
        let profile = Profile::resolve("demo", dir, None).unwrap();
        let headless = |show| chrome_args(&profile, show).iter().any(|a| a == "--headless=new");
        assert!(headless(Show::Nothing));
        assert!(!headless(Show::Window));
        // Even then Chrome starts with none: its own first window comes forward.
        for show in [Show::Nothing, Show::Window] {
            assert!(chrome_args(&profile, show).iter().any(|a| a == "--no-startup-window"));
        }
    }

    #[test]
    fn a_window_is_told_from_none() {
        let chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
        assert!(has_headless_flag(&format!(
            "{chrome} --no-startup-window --headless=new"
        )));
        assert!(has_headless_flag(&format!("{chrome} --headless")));
        assert!(!has_headless_flag(&format!("{chrome} --no-startup-window")));
        assert!(!has_headless_flag(&format!(
            "{chrome} --user-data-dir=/tmp/x--headless=new"
        )));
        assert!(!has_headless_flag(""));
    }

    #[test]
    fn ps_match_is_exact() {
        let dir = Path::new("/Users/someone/.local/share/gconsole/profiles/test");
        let ps = "\
  101 /Applications/Google Chrome.app/Contents/MacOS/Google Chrome --user-data-dir=/Users/someone/.local/share/gconsole/profiles/test --remote-debugging-port=9478
  102 /Applications/Google Chrome.app/Contents/Frameworks/Helper --type=renderer --user-data-dir=/Users/someone/.local/share/gconsole/profiles/test
  103 /Applications/Google Chrome.app/Contents/MacOS/Google Chrome --user-data-dir=/Users/someone/.local/share/gconsole/profiles/test2
  104 awk --user-data-dir=/Users/someone/.local/share/gconsole/profiles/testing
  105 /usr/bin/other
";
        assert_eq!(pids_in_ps(ps, dir), vec![101, 102]);
    }
}
