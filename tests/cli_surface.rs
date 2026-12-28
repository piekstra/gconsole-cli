//! Black-box tests of the binary's surface, offline: no test starts Chrome
//! (GCONSOLE_CHROME names no binary) or reaches Google, and each runs with
//! its own config and data folders.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use assert_cmd::Command;
use predicates::prelude::*;

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// A fresh folder under target/ for one test's config and data, with no profile.
fn empty_sandbox() -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("surface-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// [`empty_sandbox`] with the profile `p`, signed in nowhere.
fn sandbox() -> PathBuf {
    let dir = empty_sandbox();
    gconsole(&dir).args(["profiles", "add", "p"]).assert().success();
    dir
}

/// A profile name the tests pass; nothing is signed in to it.
const P: [&str; 2] = ["--profile", "p"];

fn gconsole(dir: &Path) -> Command {
    let mut c = Command::cargo_bin("gconsole").unwrap();
    c.env("HOME", dir.join("home"))
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("GCONSOLE_CHROME", "/nonexistent/chrome")
        .env_remove("GCONSOLE_PROFILE")
        .env_remove("GCONSOLE_ACCOUNT")
        .env_remove("GCONSOLE_PROJECT")
        .env_remove("NO_COLOR");
    c
}

const COMMANDS: &[&[&str]] = &[
    &["project", "create"],
    &["api", "enable"],
    &["consent", "create"],
    &["scopes", "add"],
    &["clients", "create"],
    &["auth", "login"],
    &["auth", "status"],
    &["auth", "logout"],
    &["browser", "start"],
    &["browser", "front"],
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
        .args(P)
        .args(["config", "set", "account", "owner@example.com"])
        .assert()
        .success();
    let out = gconsole(&dir)
        .args(P)
        .args(["config", "show", "--json"])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["schema"], "config-profile/v1", "{v}");
    assert_eq!(v["settings"]["account"], "owner@example.com", "{v}");
    assert_eq!(v["profile"], "p");
    assert!(v["computed"]["port"].is_u64(), "{v}");
    let out = gconsole(&dir).args(["config", "show", "--json"]).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["profiles"]["p"]["account"], "owner@example.com", "{v}");
    gconsole(&dir)
        .args(P)
        .args(["config", "unset", "account"])
        .assert()
        .success();
    // A key of 0.1 names the form that replaced it.
    let out = gconsole(&dir)
        .args(["config", "set", "profiles.p.account", "owner@example.com", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let out = gconsole(&dir)
        .args(P)
        .args(["config", "set", "profiles.p.account", "owner@example.com", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("gconsole --profile p config set account"), "{said}");
    for (args, way) in [
        (
            &["config", "unset", "profiles.p.account"][..],
            "gconsole --profile p config unset account",
        ),
        (&["config", "unset", "profiles.p"], "gconsole profiles remove p"),
    ] {
        let out = gconsole(&dir).args(args).arg("--json").output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(said.contains(way), "{said}");
    }
}

#[test]
fn a_start_never_takes_the_focus() {
    let dir = sandbox();
    gconsole(&dir)
        .args(P)
        .args(["browser", "start", "--focus"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("browser front"));
}

#[test]
fn there_is_no_default_profile() {
    let dir = empty_sandbox();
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
    assert!(String::from_utf8_lossy(&out.stdout).contains("profiles add"));
    // A profile not added is not one, also for auth login.
    let out = gconsole(&dir)
        .args([
            "--profile",
            "household",
            "--account",
            "owner@example.com",
            "auth",
            "login",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    // A lone configured profile is still not picked: it is listed.
    gconsole(&dir).args(["profiles", "add", "household"]).assert().success();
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
        &["project", "create", "--name", "Demo"],
        &["api", "enable", "drive.googleapis.com"],
        &[
            "consent",
            "create",
            "--app-name",
            "Demo",
            "--email",
            "owner@example.com",
        ],
        &["scopes", "add", "openid"],
        &["clients", "create", "--type", "web", "--name", "Demo"],
        &["auth", "login"],
        &["auth", "logout", "--force"],
        &["browser", "status"],
        &["browser", "stop"],
        &["config", "set", "account", "owner@example.com"],
    ] {
        let out = gconsole(&dir).args(args).arg("--json").output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let m = v["error"]["message"].as_str().unwrap_or_default();
        assert!(m.contains("--profile") && m.contains("household"), "{args:?}: {m}");
    }
    // No variable names a profile, an account or a project.
    for (var, value) in [
        ("GCONSOLE_PROFILE", "household"),
        ("GCONSOLE_ACCOUNT", "owner@example.com"),
        ("GCONSOLE_PROJECT", "demo-project-1"),
    ] {
        let out = gconsole(&dir)
            .env(var, value)
            .args(["browser", "status", "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{var}");
    }
    let out = gconsole(&dir)
        .env("GCONSOLE_PROJECT", "demo-project-1")
        .args(["--profile", "household", "audience", "show", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stdout).contains("--project"));
    // Commands that use no sign-in need no profile, and take none.
    for args in [
        &["profiles", "list"][..],
        &["config", "show"],
        &["config", "path"],
        &["info"],
    ] {
        gconsole(&dir).args(args).assert().success();
    }
    for args in [&["profiles", "list"][..], &["config", "path"], &["info"]] {
        gconsole(&dir)
            .args(["--profile", "household"])
            .args(args)
            .assert()
            .code(2);
    }
}

/// The project a command acts on: `--project`, else the profile's setting; neither is
/// exit 2 before Chrome.
#[test]
fn the_project_comes_from_the_flag_or_the_profile() {
    let dir = sandbox();
    let out = gconsole(&dir)
        .args(P)
        .args(["scopes", "list", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stdout).contains("config set project"));
    // `branding set` too, before Chrome or Google.
    let out = gconsole(&dir)
        .args(P)
        .args(["branding", "set", "--app-name", "Demo", "--force", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stdout).contains("config set project"));
    let out = gconsole(&dir)
        .args([
            "branding",
            "set",
            "--project",
            "demo-project-1",
            "--app-name",
            "Demo",
            "--force",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stdout).contains("--profile"));
    gconsole(&dir)
        .args(P)
        .args(["config", "set", "project", "demo-project-1"])
        .assert()
        .success();
    // Past the project: no sign-in now.
    let out = gconsole(&dir)
        .args(P)
        .args(["scopes", "list", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
}

fn root(dir: &Path) -> PathBuf {
    dir.join("data/gconsole/profiles")
}

/// A Chrome folder that looks signed in.
fn chrome_folder(path: &Path) {
    std::fs::create_dir_all(path).unwrap();
    std::fs::write(path.join("Local State"), "{}").unwrap();
}

/// A folder under the root that no profile names is kept by every command but
/// `profiles leftovers --remove`; `profiles add` of its name takes it over, sign-in kept.
#[test]
fn an_unnamed_chrome_folder_is_kept_or_taken_over() {
    let dir = empty_sandbox();
    chrome_folder(&root(&dir).join("onlyondisk"));
    chrome_folder(&root(&dir).join("brand"));
    gconsole(&dir).args(["profiles", "add", "other"]).assert().success();
    gconsole(&dir)
        .args(["profiles", "remove", "other", "--force"])
        .assert()
        .success();
    let out = gconsole(&dir)
        .args(["profiles", "leftovers", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let said = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(said.contains("onlyondisk") && said.contains("brand"), "{said}");
    assert!(root(&dir).join("onlyondisk").is_dir() && root(&dir).join("brand").is_dir());

    // `profiles add brand` takes the folder over and says so.
    let out = gconsole(&dir).args(["profiles", "add", "brand"]).output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("is kept"));
    let out = gconsole(&dir)
        .args(["--profile", "brand", "auth", "status", "--offline", "--json"])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["browser_profile"], true, "{v}");
    assert!(v["dir"].as_str().unwrap().ends_with("/brand"), "{v}");
    let out = gconsole(&dir)
        .args(["profiles", "leftovers", "--json"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(!said.contains("\"brand\""), "{said}");

    // Only `leftovers --remove` deletes one.
    gconsole(&dir)
        .args(["profiles", "leftovers", "--remove", "onlyondisk", "--force"])
        .assert()
        .success();
    assert!(!root(&dir).join("onlyondisk").exists());
}

/// A rename moves no folder; a removal deletes the profile's own.
#[test]
fn a_rename_keeps_the_folder_and_a_removal_deletes_it() {
    let dir = sandbox();
    let folder = |name: &str| {
        let out = gconsole(&dir)
            .args(["--profile", name, "auth", "status", "--offline", "--json"])
            .output()
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        PathBuf::from(v["dir"].as_str().unwrap())
    };
    let before = folder("p");
    chrome_folder(&before);
    gconsole(&dir).args(["profiles", "rename", "p", "q"]).assert().success();
    assert_eq!(folder("q"), before);
    gconsole(&dir)
        .args(["profiles", "remove", "q", "--force"])
        .assert()
        .success();
    assert!(!before.exists());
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

/// A 0.1 profile whose name cli-common does not take is renamed to its lowercase form on
/// the first run, keeping its folder and sign-in, and the config reads for every command.
#[test]
fn a_0_1_name_with_capitals_or_a_dot_is_renamed_and_keeps_its_folder() {
    let dir = empty_sandbox();
    let config = dir.join("config/gconsole");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("config.json"),
        r#"{"profiles":{"Household":{"account":"owner@example.com"},"me.work":{"port":"not a port"},"plain":{"account":"other@example.com"}}}"#,
    )
    .unwrap();
    chrome_folder(&root(&dir).join("Household"));
    // Commands that only read the config rename nothing and say what the next one will.
    let before = std::fs::read_to_string(config.join("config.json")).unwrap();
    for args in [&["config", "show", "--json"][..], &["config", "path"]] {
        let out = gconsole(&dir).args(args).arg("--quiet").output().unwrap();
        assert!(out.status.success(), "{args:?}");
        let said = String::from_utf8_lossy(&out.stderr).to_string();
        assert!(
            said.contains("`Household` is renamed `household` by the next command"),
            "{said}"
        );
    }
    let out = gconsole(&dir).args(["config", "show", "--json"]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("Household"));
    // One profile, by its name in the file or its new one, from the file as it is.
    for name in ["Household", "household"] {
        let out = gconsole(&dir)
            .args(["--profile", name, "config", "show", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{name}: {}", String::from_utf8_lossy(&out.stdout));
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["schema"], "config-profile/v1", "{v}");
        // The normal path's shape, with the name to pass from now on.
        assert_eq!(v["profile"], "household", "{v}");
        assert_eq!(v["settings"]["account"], "owner@example.com", "{v}");
        assert!(v["computed"]["dir"].as_str().unwrap().ends_with("/Household"), "{v}");
        assert!(v["computed"]["port"].is_u64(), "{v}");
        assert!(v["note"].as_str().unwrap().contains("renamed `household`"), "{v}");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains("renamed `household` by the next command"), "{said}");
    }
    // An ordinary profile beside them is shown as ever, with no rename said of it.
    let out = gconsole(&dir)
        .args(["--profile", "plain", "config", "show", "--json"])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["profile"], "plain", "{v}");
    assert_eq!(v["settings"]["account"], "other@example.com", "{v}");
    assert!(v["computed"]["dir"].as_str().unwrap().ends_with("/plain"), "{v}");
    assert!(v.get("note").is_none() && v.get("problem").is_none(), "{v}");
    // Settings that do not read are the problem, in the same shape.
    let out = gconsole(&dir)
        .args(["--profile", "me-work", "config", "show", "--json"])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["schema"], "config-profile/v1", "{v}");
    assert_eq!(v["profile"], "me-work", "{v}");
    assert!(v["problem"].as_str().unwrap().contains("do not read"), "{v}");
    assert_eq!(std::fs::read_to_string(config.join("config.json")).unwrap(), before);
    // The note stays with --quiet: every caller must pass the new name.
    let out = gconsole(&dir)
        .args(["--quiet", "profiles", "list", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(said.contains("`Household` is now `household`"), "{said}");
    assert!(said.contains("`me.work` is now `me-work`"), "{said}");
    let list = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(list.contains("household") && list.contains("me-work"), "{list}");
    let out = gconsole(&dir)
        .args(["--profile", "household", "auth", "status", "--offline", "--json"])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["dir"].as_str().unwrap().ends_with("/Household"), "{v}");
    assert_eq!(v["browser_profile"], true, "{v}");
    assert_eq!(v["username"], "owner@example.com", "{v}");
    // Said once: the next run reads the config as it is.
    let out = gconsole(&dir).args(["profiles", "list"]).output().unwrap();
    assert!(!String::from_utf8_lossy(&out.stderr).contains("is now"));
}

/// A folder a profile names stays its own even when it fails its checks: leftovers
/// neither lists nor removes it.
#[cfg(unix)]
#[test]
fn a_profiles_folder_that_fails_its_checks_is_no_leftover() {
    use std::os::unix::fs::PermissionsExt;
    let dir = sandbox();
    let loose = root(&dir).join("loose");
    chrome_folder(&loose);
    std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o700)).unwrap();
    gconsole(&dir)
        .args(P)
        .args(["config", "set", "dir", loose.to_str().unwrap()])
        .assert()
        .success();
    std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = gconsole(&dir)
        .args(["profiles", "leftovers", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("loose"));
    gconsole(&dir)
        .args(["profiles", "leftovers", "--remove", "loose", "--force"])
        .assert()
        .failure();
    assert!(loose.join("Local State").exists());
}

#[test]
fn setup_gates_before_chrome() {
    let dir = sandbox();
    for args in [
        "project create --name Demo",
        "consent create --project demo-project --app-name Demo --email owner@example.com",
        "clients create --project demo-project --type desktop --name Demo",
        "api enable --project demo-project drive.googleapis.com",
        "scopes add --project demo-project openid",
    ] {
        for (flag, code) in [("--json", 6), ("--dry-run", 3), ("--force", 3)] {
            let out = gconsole(&dir)
                .args(P)
                .args(args.split_whitespace())
                .arg(flag)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(code), "{args} {flag}");
        }
    }
}

#[test]
fn reconciliation_and_preview_are_exclusive() {
    let dir = sandbox();
    for args in [
        "project create --name Demo",
        "clients create --name Demo --type web --project demo-project",
    ] {
        gconsole(&dir)
            .args(P)
            .args(args.split_whitespace())
            .args(["--dry-run", "--reconcile"])
            .assert()
            .code(2)
            .stderr(predicate::str::contains("cannot be used with"));
    }
}
