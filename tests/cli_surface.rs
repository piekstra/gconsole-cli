//! Black-box tests of the binary's surface, offline: no test starts Chrome
//! (GCONSOLE_CHROME names no binary) or reaches Google, and each runs with
//! its own config and data folders.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use assert_cmd::Command;
use predicates::prelude::*;

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// A fresh folder under target/ for one test's config and data.
fn sandbox() -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("surface-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A profile name the tests pass; nothing is signed in to it.
const P: [&str; 2] = ["--profile", "p"];

fn gconsole(dir: &Path) -> Command {
    let mut c = Command::cargo_bin("gconsole").unwrap();
    c.env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("GCONSOLE_CHROME", "/nonexistent/chrome")
        .env_remove("GCONSOLE_PROFILE")
        .env_remove("GCONSOLE_ACCOUNT")
        .env_remove("GCONSOLE_PROJECT")
        .env_remove("NO_COLOR");
    c
}

const COMMANDS: &[&[&str]] = &[
    &["auth", "login"],
    &["auth", "status"],
    &["auth", "logout"],
    &["browser", "start"],
    &["browser", "stop"],
    &["browser", "status"],
    &["profiles", "list"],
    &["audience", "show"],
    &["audience", "publish"],
    &["audience", "unpublish"],
    &["test-users", "list"],
    &["test-users", "add"],
    &["test-users", "remove"],
    &["scopes", "list"],
    &["branding", "show"],
    &["branding", "set"],
    &["clients", "list"],
    &["clients", "show"],
    &["clients", "origins", "add"],
    &["clients", "origins", "remove"],
    &["clients", "redirects", "add"],
    &["clients", "redirects", "remove"],
    &["config", "path"],
    &["config", "show"],
    &["config", "set"],
    &["config", "unset"],
    &["self-update"],
    &["completions"],
    &["info"],
];

#[test]
fn every_command_has_help() {
    let dir = sandbox();
    for c in COMMANDS {
        let mut args: Vec<&str> = c.to_vec();
        args.push("--help");
        gconsole(&dir).args(&args).assert().success();
    }
}

#[test]
fn info_is_cli_info() {
    let dir = sandbox();
    let out = gconsole(&dir).arg("info").output().unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["schema"], "cli-info/v1");
    assert_eq!(v["name"], "gconsole");
    assert_eq!(v["auth"]["method"], "browser-session");
    assert!(v["build"]["built_at"].is_string());
}

#[test]
fn version_names_the_build() {
    let dir = sandbox();
    gconsole(&dir)
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains("built"));
}

#[test]
fn completions_render() {
    let dir = sandbox();
    gconsole(&dir).args(["completions", "zsh"]).assert().success();
}

#[test]
fn no_color_is_accepted() {
    let dir = sandbox();
    gconsole(&dir)
        .env("NO_COLOR", "1")
        .args(["config", "path"])
        .assert()
        .success();
}

#[test]
fn commands_without_a_sign_in_exit_3() {
    let dir = sandbox();
    for args in [
        &["test-users", "list", "--project", "demo-project-1"][..],
        &["audience", "show", "--project", "demo-project-1"],
        &["clients", "list", "--project", "demo-project-1"],
    ] {
        let out = gconsole(&dir).args(P).args(args).arg("--json").output().unwrap();
        assert_eq!(out.status.code(), Some(3), "{args:?}");
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["error"]["code"], "auth", "{args:?}");
    }
}

#[test]
fn an_account_without_a_profile_folder_exits_3() {
    let dir = sandbox();
    let out = gconsole(&dir)
        .args(P)
        .args([
            "--account",
            "owner@example.com",
            "scopes",
            "list",
            "--project",
            "demo-project-1",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&out.stdout).contains("auth login"));
}

#[test]
fn publishing_needs_the_owners_word() {
    let dir = sandbox();
    for sub in ["publish", "unpublish"] {
        let out = gconsole(&dir)
            .args(P)
            .args(["audience", sub, "--project", "demo-project-1", "--force", "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(6), "{sub}");
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["error"]["reason"], "owner_decision");
    }
}

#[test]
fn writes_without_force_exit_6_before_any_work() {
    let dir = sandbox();
    let out = gconsole(&dir)
        .args(P)
        .args([
            "test-users",
            "add",
            "--project",
            "demo-project-1",
            "someone@example.com",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(6));
    let out = gconsole(&dir)
        .args(P)
        .args([
            "clients",
            "origins",
            "add",
            "--project",
            "demo-project-1",
            "1234-demo.apps.googleusercontent.com",
            "https://app.example.com",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(6));
    let out = gconsole(&dir)
        .args(P)
        .args([
            "branding",
            "set",
            "--project",
            "demo-project-1",
            "--home-page",
            "https://app.example.com/",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(6));
}

#[test]
fn bad_values_are_usage_errors() {
    let dir = sandbox();
    let cases: &[&[&str]] = &[
        &[
            "test-users",
            "add",
            "--project",
            "demo-project-1",
            "not-an-address",
            "--force",
        ],
        &[
            "clients",
            "origins",
            "add",
            "--project",
            "demo-project-1",
            "c",
            "https://app.example.com/path",
            "--force",
        ],
        &[
            "clients",
            "origins",
            "add",
            "--project",
            "demo-project-1",
            "c",
            "http://app.example.com",
            "--force",
        ],
        &[
            "clients",
            "redirects",
            "add",
            "--project",
            "demo-project-1",
            "c",
            "https://app.example.com/cb#x",
            "--force",
        ],
        &["branding", "set", "--project", "demo-project-1", "--force"],
        &[
            "branding",
            "set",
            "--project",
            "demo-project-1",
            "--home-page",
            "http://app.example.com/",
            "--force",
        ],
        &[
            "branding",
            "set",
            "--project",
            "demo-project-1",
            "--authorized-domain",
            "https://example.com",
            "--force",
        ],
        &[
            "branding",
            "set",
            "--project",
            "demo-project-1",
            "--support-email",
            "not-an-address",
            "--force",
        ],
        &["--account", "nope", "test-users", "list", "--project", "demo-project-1"],
        &["--profile", "../escape", "auth", "status", "--offline"],
        &["config", "set", "profiles.p.dir", "/tmp/profile"],
        &["config", "set", "unknown", "x"],
        &["audience", "show", "--project", "Demo Project"],
        &["audience", "show", "--project", "123456"],
        &["audience", "show", "--project", ""],
    ];
    for args in cases {
        // Each case names a profile, so the exit 2 is the bad value's.
        let mut c = gconsole(&dir);
        if !args.contains(&"--profile") {
            c.args(P);
        }
        let out = c.args(*args).arg("--json").output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
}

#[test]
fn offline_status_of_a_new_profile() {
    let dir = sandbox();
    let out = gconsole(&dir)
        .args(P)
        .args(["auth", "status", "--offline", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["schema"], "auth-status/v1");
    assert_eq!(v["authenticated"], false);
    assert_eq!(v["browser_profile"], false);
    assert_eq!(v["method"], "browser-session");
    assert_eq!(v["profile"], "p");
    let port = v["port"].as_u64().unwrap();
    assert!((9400..9900).contains(&port));
}

#[test]
fn config_round_trip() {
    let dir = sandbox();
    gconsole(&dir)
        .args(["config", "set", "profiles.household.account", "owner@example.com"])
        .assert()
        .success();
    let out = gconsole(&dir).args(["config", "show", "--json"]).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["profiles"]["household"]["account"], "owner@example.com");
    let out = gconsole(&dir).args(["profiles", "list", "--json"]).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["items"][0]["name"], "household");
    assert_eq!(v["items"][0].get("default"), None);
    gconsole(&dir)
        .args(["config", "unset", "profiles.household"])
        .assert()
        .success();
}

#[test]
fn there_is_no_default_profile() {
    let dir = sandbox();
    gconsole(&dir)
        .args(["config", "set", "default_profile", "household"])
        .assert()
        .code(2);
    // None yet: the error says how to make one.
    let out = gconsole(&dir)
        .args(["audience", "show", "--project", "demo-project-1", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stdout).contains("auth login --profile"));
    // A lone configured profile is still not picked: it is listed.
    gconsole(&dir)
        .args(["config", "set", "profiles.household.account", "owner@example.com"])
        .assert()
        .success();
    for args in [
        &["audience", "show", "--project", "demo-project-1"][..],
        &[
            "test-users",
            "add",
            "--project",
            "demo-project-1",
            "a@example.com",
            "--force",
        ],
        &["auth", "status", "--offline"],
        &["auth", "login"],
        &["auth", "logout", "--force"],
        &["browser", "status"],
        &["browser", "stop"],
    ] {
        let out = gconsole(&dir).args(args).arg("--json").output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let m = v["error"]["message"].as_str().unwrap_or_default();
        assert!(m.contains("--profile") && m.contains("household"), "{args:?}: {m}");
    }
    // A profile folder the config does not name is listed too.
    std::fs::create_dir_all(dir.join("data/gconsole/profiles/onlyondisk")).unwrap();
    let out = gconsole(&dir).args(["browser", "status", "--json"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let m = v["error"]["message"].as_str().unwrap_or_default();
    assert!(m.contains("household, onlyondisk"), "{m}");
    let out = gconsole(&dir).args(["profiles", "list", "--json"]).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["items"][1]["name"], "onlyondisk");
    // An empty GCONSOLE_PROFILE counts as unset.
    let out = gconsole(&dir)
        .env("GCONSOLE_PROFILE", "")
        .args(["browser", "status", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    // The env var names it as the flag does.
    gconsole(&dir)
        .env("GCONSOLE_PROFILE", "household")
        .args(["browser", "status", "--json"])
        .assert()
        .success();
    // Commands that use no sign-in need no profile.
    for args in [&["profiles", "list"][..], &["config", "show"], &["info"]] {
        gconsole(&dir).args(args).assert().success();
    }
}

#[test]
fn logout_of_nothing_needs_force_when_not_interactive() {
    let dir = sandbox();
    let out = gconsole(&dir)
        .args(P)
        .args(["auth", "logout", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(6));
    gconsole(&dir)
        .args(P)
        .args(["auth", "logout", "--force", "--json"])
        .assert()
        .success();
}

#[test]
fn browser_status_reads_without_starting() {
    let dir = sandbox();
    let out = gconsole(&dir)
        .args(P)
        .args(["browser", "status", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["state"], "stopped");
}
