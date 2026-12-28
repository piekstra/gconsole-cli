//! gconsole: the Google Cloud console settings that have no public API.
//! Unofficial; not affiliated with or endorsed by Google.

use std::time::Duration;

use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::Shell;
use pk_cli_config::profile::command::{run_without_adopt, ProfilesWithoutAdopt};
use pk_cli_config::profile::ProfileArg;
use pk_cli_config::ConfigStore;
use pk_cli_core::info::{AuthInfo, CliInfo};
use pk_cli_core::{output, CliError, CommonArgs};
use pk_cli_selfupdate::{SelfUpdateArgs, Updater};

use gconsole::commands::{self, Ctx};
use gconsole::config::{project_id, Config, ProfileConfig};
use gconsole::host::Host;

mod setup;
use setup::*;

const BIN: &str = "gconsole";
const REPO: &str = "piekstra/gconsole-cli";

/// Google Cloud console settings that have no public API (Google Auth
/// Platform: test users, audience and publishing status, data access
/// scopes, branding, and OAuth clients' JavaScript origins and redirect
/// URIs), through a Chrome profile its owner signs in to. Unofficial; not
/// affiliated with or endorsed by Google.
#[derive(Parser, Debug)]
#[command(name = BIN, version, long_version = pk_cli_core::version!(), about, long_about = None)]
struct Cli {
    #[command(flatten)]
    common: CommonArgs,

    #[command(flatten)]
    profile: ProfileArg,

    /// The Google account to act as (`authuser`); defaults to the one
    /// recorded for the profile at sign-in.
    #[arg(short, long, global = true, value_name = "EMAIL")]
    account: Option<String>,

    /// Override the config file location.
    #[arg(long, global = true, value_name = "PATH")]
    config: Option<std::path::PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Sign the profile in (the owner, in a Chrome window), check it, or
    /// remove it.
    #[command(subcommand)]
    Auth(AuthCmd),
    /// Start, stop or inspect the profile's Chrome.
    #[command(subcommand)]
    Browser(BrowserCmd),
    /// The profiles, one per Google account: list, add, rename, remove, leftovers.
    /// `--profile` picks one for a command.
    #[command(subcommand)]
    Profiles(ProfilesWithoutAdopt),
    /// Create a Cloud project.
    #[command(subcommand)]
    Project(ProjectCmd),
    /// Enable a Google API.
    #[command(subcommand)]
    Api(ApiCmd),
    /// Set up the consent screen.
    #[command(subcommand)]
    Consent(ConsentCmd),
    /// The app's audience: user type, publishing status, test-user cap.
    #[command(subcommand)]
    Audience(AudienceCmd),
    /// The accounts that may sign in while the app is in Testing.
    #[command(subcommand, name = "test-users")]
    TestUsers(TestUsersCmd),
    /// The OAuth scopes the app declares (Data access).
    #[command(subcommand)]
    Scopes(ScopesCmd),
    /// The consent screen's branding: app name, support email, links,
    /// authorized domains.
    #[command(subcommand)]
    Branding(BrandingCmd),
    /// The project's OAuth clients: ids, JavaScript origins, redirect URIs.
    /// Never a secret.
    #[command(subcommand)]
    Clients(ClientsCmd),
    /// Non-secret settings.
    #[command(subcommand)]
    Config(ConfigCmd),
    /// Update to the latest release from GitHub.
    SelfUpdate(SelfUpdateArgs),
    /// Print a shell completion script.
    Completions { shell: Shell },
    /// Machine-readable capability discovery (cli-info/v1).
    Info,
}

#[derive(Subcommand, Debug)]
enum AuthCmd {
    /// Open the profile's Chrome window for the owner to sign in, and report
    /// signed in once the console loads. Reads only the page's address.
    Login(LoginArgs),
    /// Whether the profile is signed in (auth-status/v1). Loads the console
    /// in the background unless --offline.
    Status {
        /// Report the configuration only; start no browser.
        #[arg(long)]
        offline: bool,
    },
    /// Stop the profile's Chrome and remove its folder, which signs it out;
    /// --forget also clears its settings.
    Logout {
        /// Also clear the profile's settings (account, project, dir, port); the profile
        /// stays added until `profiles remove`.
        #[arg(long)]
        forget: bool,
        /// Skip the confirmation prompt (required when non-interactive).
        #[arg(long)]
        force: bool,
    },
}

#[derive(clap::Args, Debug)]
struct LoginArgs {
    /// Use this folder for the profile (for example one made by gcc.sh),
    /// and record it.
    #[arg(long, value_name = "PATH")]
    dir: Option<std::path::PathBuf>,
    /// How many minutes to wait for the owner to finish signing in.
    #[arg(long, default_value_t = 10, value_name = "MINUTES")]
    wait: u64,
    /// Leave Chrome running afterwards (its DevTools port stays open).
    #[arg(long)]
    keep_open: bool,
}

#[derive(Subcommand, Debug)]
enum BrowserCmd {
    /// Start the profile's Chrome and leave it running, with no window.
    Start {
        /// With a window, for a step the owner does in it. It is meant to open
        /// behind the others, but macOS can bring it forward: ask first.
        #[arg(long)]
        window: bool,
        /// Gone: `browser front` brings the window forward.
        #[arg(long, hide = true)]
        focus: bool,
    },
    /// Bring the running window forward. Only once the owner has said they
    /// are ready to act in it: it takes the keyboard.
    Front,
    /// Stop every Chrome running on the profile.
    Stop,
    /// What runs on the profile and its port (browser-status/v1).
    Status,
}

#[derive(clap::Args, Debug)]
struct ProjectArg {
    /// The Cloud project id; the profile's `project` setting when not given.
    #[arg(long, value_name = "ID", value_parser = project_id)]
    project: Option<String>,
}

#[derive(clap::Args, Debug)]
struct WriteArgs {
    /// Show what would change, and change nothing.
    #[arg(long)]
    dry_run: bool,
    /// Skip the confirmation prompt (required when non-interactive).
    #[arg(long)]
    force: bool,
}

#[derive(Subcommand, Debug)]
enum AudienceCmd {
    /// User type, publishing status, test-user count and cap (audience/v1).
    Show(ProjectArg),
    /// Publish the app (Testing to In production). The owner's decision:
    /// refused without --owner-approved.
    Publish(PublishArgs),
    /// Return the app to Testing. The owner's decision: refused without
    /// --owner-approved.
    Unpublish(PublishArgs),
}

#[derive(clap::Args, Debug)]
struct PublishArgs {
    #[command(flatten)]
    project: ProjectArg,
    /// The project's owner has decided this change. Never pass it on
    /// inference.
    #[arg(long)]
    owner_approved: bool,
    #[command(flatten)]
    write: WriteArgs,
}

#[derive(Subcommand, Debug)]
enum TestUsersCmd {
    /// The test users (test-user-list/v1).
    #[command(visible_alias = "ls")]
    List(ProjectArg),
    /// Add test users, then read them back.
    Add(EmailsArgs),
    /// Remove test users, then read them back.
    #[command(visible_alias = "rm")]
    Remove(EmailsArgs),
}

#[derive(clap::Args, Debug)]
struct EmailsArgs {
    #[command(flatten)]
    project: ProjectArg,
    /// Google account addresses.
    #[arg(required = true, value_name = "EMAIL")]
    emails: Vec<String>,
    #[command(flatten)]
    write: WriteArgs,
}

#[derive(Subcommand, Debug)]
enum ScopesCmd {
    /// Add scope URLs and verify the list (console-setup/v1).
    Add(Items),
    /// The scopes the app declares (scope-list/v1).
    #[command(visible_alias = "ls")]
    List(ProjectArg),
}

#[derive(Subcommand, Debug)]
enum BrandingCmd {
    /// App name, support email, home page, privacy policy, terms, authorized
    /// domains (branding/v1).
    Show(ProjectArg),
    /// Change the app name, support email, links or authorized domains, then
    /// read the branding back (branding-change/v1).
    Set(BrandingSetArgs),
}

#[derive(clap::Args, Debug)]
struct BrandingSetArgs {
    #[command(flatten)]
    project: ProjectArg,
    /// The app name the consent screen shows.
    #[arg(long, value_name = "NAME")]
    app_name: Option<String>,
    /// The user support email: the signed-in account or a Google Group it
    /// manages.
    #[arg(long, value_name = "EMAIL")]
    support_email: Option<String>,
    /// The application home page (https://). An empty value clears it.
    #[arg(long, value_name = "URL")]
    home_page: Option<String>,
    /// The privacy policy link (https://). An empty value clears it.
    #[arg(long, value_name = "URL")]
    privacy_policy: Option<String>,
    /// The terms of service link (https://). An empty value clears it.
    #[arg(long, value_name = "URL")]
    terms: Option<String>,
    /// Add authorized domains (`example.com`); those there already stay.
    #[arg(long = "authorized-domain", value_name = "DOMAIN", num_args = 1.., action = clap::ArgAction::Append)]
    authorized_domains: Vec<String>,
    /// Remove authorized domains.
    #[arg(long = "remove-authorized-domain", value_name = "DOMAIN", num_args = 1.., action = clap::ArgAction::Append)]
    remove_authorized_domains: Vec<String>,
    #[command(flatten)]
    write: WriteArgs,
}

#[derive(Subcommand, Debug)]
enum ClientsCmd {
    /// Create a Web or Desktop client without retrieving its secret (console-setup/v1).
    Create(NewClient),
    /// The project's OAuth clients (oauth-client-list/v1).
    #[command(visible_alias = "ls")]
    List(ProjectArg),
    /// One client: id, type, origins, redirect URIs (oauth-client/v1).
    Show(ClientArg),
    /// A Web client's authorized JavaScript origins.
    #[command(subcommand)]
    Origins(UrisCmd),
    /// A Web client's authorized redirect URIs.
    #[command(subcommand)]
    Redirects(UrisCmd),
}

#[derive(clap::Args, Debug)]
struct ClientArg {
    #[command(flatten)]
    project: ProjectArg,
    /// The client id (`…apps.googleusercontent.com`), or a unique part of it
    /// or of the client's name.
    #[arg(value_name = "CLIENT")]
    client: String,
}

#[derive(Subcommand, Debug)]
enum UrisCmd {
    /// Add, then read the client back.
    Add(UrisArgs),
    /// Remove, then read the client back.
    #[command(visible_alias = "rm")]
    Remove(UrisArgs),
}

#[derive(clap::Args, Debug)]
struct UrisArgs {
    #[command(flatten)]
    client: ClientArg,
    /// Origins (`https://app.example.com`) or redirect URIs.
    #[arg(required = true, value_name = "URI")]
    uris: Vec<String>,
    #[command(flatten)]
    write: WriteArgs,
}

#[derive(Subcommand, Debug)]
enum ConfigCmd {
    /// Print the resolved config file path.
    Path,
    /// Show a profile's settings (--profile), or the whole file.
    Show,
    /// Set one of the profile's keys (account, project, dir, port).
    Set { key: String, value: String },
    /// Remove one of the profile's keys.
    Unset { key: String },
}

fn main() {
    let cli = Cli::parse();
    gconsole::chrome::install_interrupt_handler();
    if let Err(e) = run(&cli) {
        std::process::exit(output::fail(&e, cli.common.json));
    }
}

fn run(cli: &Cli) -> Result<(), CliError> {
    let store = ConfigStore::new(BIN).with_override(cli.config.clone());
    let json = cli.common.json;
    let free = match &cli.command {
        Command::SelfUpdate(_) => Some("self-update"),
        Command::Completions { .. } => Some("completions"),
        Command::Info => Some("info"),
        _ => None,
    };
    if let (Some(_), Some(command)) = (&cli.profile.profile, free) {
        return Err(CliError::Usage(format!(
            "`{BIN} {command}` acts on no profile, so it takes no --profile"
        )));
    }
    // A profile of 0.2 or earlier whose name cli-common does not take would leave the config
    // unreadable: it is renamed first, folder kept, and said, also with --quiet, since
    // every caller must then pass the new name. `config path|show` only read: they rename
    // nothing and say what the next command will.
    match &cli.command {
        Command::Completions { .. } | Command::Info | Command::SelfUpdate(_) => {}
        Command::Config(ConfigCmd::Path | ConfigCmd::Show) => {
            for (old, new) in gconsole::config::old_names(&store)? {
                eprintln!(
                    "profile `{old}` is renamed `{new}` by the next command that uses the \
                     config: gconsole takes lowercase names only; its Chrome folder and sign-in \
                     stay"
                );
            }
        }
        _ => {
            for (old, new) in gconsole::config::rename_old_names(&store)? {
                eprintln!(
                    "profile `{old}` is now `{new}`: gconsole takes lowercase names only; its \
                     Chrome folder and sign-in stay"
                );
            }
        }
    }
    match &cli.command {
        Command::Config(cmd) => return config_cmd(cli, cmd, &store),
        Command::SelfUpdate(args) => {
            return Updater {
                repo: REPO.into(),
                binary: BIN.into(),
                target: env!("BUILD_TARGET").into(),
                current: env!("CARGO_PKG_VERSION").into(),
            }
            .run(args, json, cli.common.quiet)
        }
        Command::Completions { shell } => {
            clap_complete::generate(*shell, &mut Cli::command(), BIN, &mut std::io::stdout());
            return Ok(());
        }
        Command::Info => {
            let info = CliInfo::new(
                BIN,
                env!("CARGO_PKG_VERSION"),
                &format!("https://github.com/{REPO}"),
                AuthInfo {
                    required: true,
                    method: "browser-session".into(),
                    login_hint: Some(format!("{BIN} --profile <NAME> auth login --account <EMAIL>")),
                },
                &[
                    "project",
                    "api",
                    "consent",
                    "audience",
                    "test-users",
                    "scopes",
                    "branding",
                    "clients",
                    "browser",
                    "profiles",
                ],
            )
            .with_build(pk_cli_core::build_info!());
            output::json(&serde_json::to_value(&info).expect("CliInfo serializes to JSON"));
            return Ok(());
        }
        _ => {}
    }

    if let Command::Profiles(cmd) = &cli.command {
        return profiles(cli, cmd, &store);
    }
    let account = cli.account.clone().filter(|a| !a.is_empty());
    if let Some(a) = &account {
        gconsole::config::check_email(a)?;
    }
    let cfg: Config = store.load()?;
    // First, before Chrome or Google: every command from here on uses a sign-in.
    let profile_name = cli.profile.require_without_adopt(&cfg.profiles, BIN)?;
    let mut ctx = Ctx {
        common: &cli.common,
        store: &store,
        profile_name,
        account_flag: account,
        cfg,
    };
    let ctx = &mut ctx;
    let project = |p: &ProjectArg| ctx_project(ctx, p);

    match &cli.command {
        Command::Auth(AuthCmd::Login(a)) => {
            commands::auth::login(ctx, a.dir.as_deref(), Duration::from_secs(a.wait * 60), a.keep_open)
        }
        Command::Auth(AuthCmd::Status { offline }) => commands::auth::status(ctx, *offline),
        Command::Auth(AuthCmd::Logout { forget, force }) => commands::auth::logout(ctx, *forget, *force),
        Command::Browser(BrowserCmd::Start { window, focus }) => commands::browser::start(ctx, *window, *focus),
        Command::Browser(BrowserCmd::Front) => commands::browser::front(ctx),
        Command::Browser(BrowserCmd::Stop) => commands::browser::stop(ctx),
        Command::Browser(BrowserCmd::Status) => commands::browser::status(ctx),
        Command::Project(ProjectCmd::Create { name, write, reconcile }) => {
            setup::run(ctx, None, Step::Project(name, *reconcile), write)
        }
        Command::Api(ApiCmd::Enable(a)) => setup::run(ctx, Some(&project(&a.project)?), Step::Api(&a.items), &a.write),
        Command::Consent(ConsentCmd::Create(a)) => {
            setup::run(ctx, Some(&project(&a.project)?), Step::Consent(a), &a.write)
        }
        Command::Scopes(ScopesCmd::Add(a)) => {
            setup::run(ctx, Some(&project(&a.project)?), Step::Scopes(&a.items), &a.write)
        }
        Command::Clients(ClientsCmd::Create(a)) => {
            setup::run(ctx, Some(&project(&a.project)?), Step::Client(a), &a.write)
        }
        Command::Audience(AudienceCmd::Show(p)) => commands::audience::show(ctx, &project(p)?),
        Command::Audience(AudienceCmd::Publish(a)) => commands::audience::set_status(
            ctx,
            &project(&a.project)?,
            true,
            a.owner_approved,
            a.write.dry_run,
            a.write.force,
        ),
        Command::Audience(AudienceCmd::Unpublish(a)) => commands::audience::set_status(
            ctx,
            &project(&a.project)?,
            false,
            a.owner_approved,
            a.write.dry_run,
            a.write.force,
        ),
        Command::TestUsers(TestUsersCmd::List(p)) => commands::test_users::list(ctx, &project(p)?),
        Command::TestUsers(TestUsersCmd::Add(a)) => commands::test_users::change(
            ctx,
            &project(&a.project)?,
            &a.emails,
            true,
            a.write.dry_run,
            a.write.force,
        ),
        Command::TestUsers(TestUsersCmd::Remove(a)) => commands::test_users::change(
            ctx,
            &project(&a.project)?,
            &a.emails,
            false,
            a.write.dry_run,
            a.write.force,
        ),
        Command::Scopes(ScopesCmd::List(p)) => commands::audience::scopes(ctx, &project(p)?),
        Command::Branding(BrandingCmd::Show(p)) => commands::branding::show(ctx, &project(p)?),
        Command::Branding(BrandingCmd::Set(a)) => commands::branding::set(
            ctx,
            &project(&a.project)?,
            &commands::branding::Request {
                app_name: a.app_name.clone(),
                support_email: a.support_email.clone(),
                home_page: a.home_page.clone(),
                privacy_policy: a.privacy_policy.clone(),
                terms_of_service: a.terms.clone(),
                add_domains: a.authorized_domains.clone(),
                remove_domains: a.remove_authorized_domains.clone(),
            },
            a.write.dry_run,
            a.write.force,
        ),
        Command::Clients(ClientsCmd::List(p)) => commands::clients::list(ctx, &project(p)?),
        Command::Clients(ClientsCmd::Show(c)) => commands::clients::show(ctx, &project(&c.project)?, &c.client),
        Command::Clients(ClientsCmd::Origins(cmd)) => uris(ctx, cmd, commands::clients::Field::Origins),
        Command::Clients(ClientsCmd::Redirects(cmd)) => uris(ctx, cmd, commands::clients::Field::Redirects),
        Command::Config(_)
        | Command::SelfUpdate(_)
        | Command::Completions { .. }
        | Command::Info
        | Command::Profiles(_) => unreachable!(),
    }
}

fn uris(ctx: &Ctx, cmd: &UrisCmd, field: commands::clients::Field) -> Result<(), CliError> {
    let (a, add) = match cmd {
        UrisCmd::Add(a) => (a, true),
        UrisCmd::Remove(a) => (a, false),
    };
    commands::clients::change(
        ctx,
        &ctx_project(ctx, &a.client.project)?,
        &a.client.client,
        field,
        &a.uris,
        add,
        a.write.dry_run,
        a.write.force,
    )
}

/// The project a command acts on: `--project`, else the profile's `project` setting.
fn ctx_project(ctx: &Ctx, p: &ProjectArg) -> Result<String, CliError> {
    if let Some(project) = &p.project {
        return Ok(project.clone());
    }
    let settings = ctx.cfg.settings(&ctx.profile_name)?;
    settings.project.ok_or_else(|| {
        CliError::Usage(format!(
            "name the Cloud project with --project <ID>, or set one for the profile with \
             `{BIN} --profile {} config set project <ID>`",
            ctx.profile_name
        ))
    })
}

/// `profiles …`, over the shared command. `add` takes over a Chrome folder of the new
/// name that nothing names, so a sign-in made there is kept.
fn profiles(cli: &Cli, cmd: &ProfilesWithoutAdopt, store: &ConfigStore) -> Result<(), CliError> {
    if cli.profile.profile.is_some() {
        return Err(CliError::Usage(format!(
            "`{BIN} profiles` acts on no profile, so it takes no --profile"
        )));
    }
    let host = Host::new(store);
    run_without_adopt(cmd, &host, &cli.common)?;
    if !cli.common.quiet {
        for (name, dir) in host.taken.borrow().iter() {
            eprintln!(
                "profile {name} uses the Chrome folder {}, which no profile named: a sign-in \
                 made there is kept",
                dir.display()
            );
        }
    }
    Ok(())
}

fn config_cmd(cli: &Cli, cmd: &ConfigCmd, store: &ConfigStore) -> Result<(), CliError> {
    let json = cli.common.json;
    match cmd {
        ConfigCmd::Path => {
            if cli.profile.profile.is_some() {
                return Err(CliError::Usage(format!(
                    "`{BIN} config path` acts on no profile, so it takes no --profile"
                )));
            }
            let path = store.path()?;
            output::emit(json, "config-path", serde_json::json!({ "path": path }), |v| {
                println!("{}", v["path"].as_str().unwrap_or_default());
            });
            Ok(())
        }
        ConfigCmd::Show => {
            // With a name of 0.2 or earlier in it the file does not read as profiles yet: shown as it is,
            // the whole file or the one profile, under its name in the file or its new one.
            let old = gconsole::config::old_names(store)?;
            if !old.is_empty() {
                let raw: serde_json::Value = store.load()?;
                let Some(given) = &cli.profile.profile else {
                    output::emit_one(json, "config", raw);
                    return Ok(());
                };
                let (in_file, next) = old
                    .iter()
                    .find(|(was, now)| was == given || now == given)
                    .map_or((given.as_str(), given.as_str()), |(was, now)| {
                        (was.as_str(), now.as_str())
                    });
                let entry = raw["profiles"].get(in_file).cloned().ok_or_else(|| {
                    let names: Vec<&String> = raw["profiles"]
                        .as_object()
                        .map(|m| m.keys().collect())
                        .unwrap_or_default();
                    CliError::Usage(format!(
                        "no profile `{given}` in the config; profiles there: {}",
                        names.iter().map(|n| n.as_str()).collect::<Vec<_>>().join(", ")
                    ))
                })?;
                // The shape of the normal path: `profile` is the name to pass from now on.
                let mut v = serde_json::json!({ "profile": next });
                // Said only of a profile that is renamed: another one is shown as ever.
                let renamed = (in_file != next).then(|| {
                    format!(
                        "profile `{in_file}` is renamed `{next}` by the next command that uses \
                         the config"
                    )
                });
                let with = |what: String| match &renamed {
                    Some(r) => format!("{r}; {what}"),
                    None => what,
                };
                // The folder of a profile with a storage name is under that name.
                let storage = entry
                    .get(pk_cli_config::profile::STORAGE_KEY)
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(in_file)
                    .to_string();
                match serde_json::from_value::<ProfileConfig>(entry) {
                    Ok(settings) => {
                        v["settings"] = serde_json::to_value(&settings).map_err(|e| CliError::Other(e.to_string()))?;
                        let root = gconsole::profile::default_root()?;
                        let dir = settings.dir.clone().unwrap_or_else(|| root.join(&storage));
                        match gconsole::profile::Profile::resolve(next, &dir, settings.port) {
                            Ok(p) => {
                                v["computed"] = serde_json::json!({ "dir": p.dir, "port": p.port });
                                if let Some(r) = &renamed {
                                    v["note"] = serde_json::json!(r);
                                }
                            }
                            Err(e) => v["problem"] = serde_json::json!(with(e.message().to_string())),
                        }
                    }
                    Err(e) => {
                        v["settings"] = serde_json::json!({});
                        v["problem"] = serde_json::json!(with(format!("its settings do not read: {e}")));
                    }
                }
                output::emit_one(json, "config-profile", v);
                return Ok(());
            }
            let cfg: Config = store.load()?;
            let value = match &cli.profile.profile {
                None => serde_json::to_value(&cfg).map_err(|e| CliError::Other(e.to_string()))?,
                Some(_) => {
                    // One profile's: a shape of its own, `config-profile/v1`.
                    let name = cli.profile.require_without_adopt(&cfg.profiles, BIN)?;
                    let settings = cfg.settings(&name)?;
                    let stored = serde_json::to_value(&settings).map_err(|e| CliError::Other(e.to_string()))?;
                    let mut v = serde_json::json!({ "profile": name.as_str(), "settings": stored });
                    // Not settings: what the folder and port come to, or why they do not.
                    match cfg.profile(&name) {
                        Ok(p) => v["computed"] = serde_json::json!({ "dir": p.dir, "port": p.port }),
                        Err(e) => v["problem"] = serde_json::json!(e.message()),
                    }
                    output::emit_one(json, "config-profile", v);
                    return Ok(());
                }
            };
            output::emit_one(json, "config", value);
            Ok(())
        }
        ConfigCmd::Set { key, value } => change(cli, store, key, Some(value)),
        ConfigCmd::Unset { key } => change(cli, store, key, None),
    }
}

/// `config set` and `config unset` of the profile's key: one locked read, change and write.
fn change(cli: &Cli, store: &ConfigStore, key: &str, value: Option<&String>) -> Result<(), CliError> {
    if key.starts_with("profiles.") {
        let verb = if value.is_some() { "set" } else { "unset" };
        return Err(gconsole::config::unknown_key(verb, key));
    }
    store.update(|cfg: &mut Config| {
        let name = cli.profile.require_without_adopt(&cfg.profiles, BIN)?;
        let mut settings: ProfileConfig = cfg.settings(&name)?;
        match value {
            Some(v) => settings.set(name.as_str(), key, v)?,
            None => settings.unset(key)?,
        }
        cfg.profiles.set_settings(&name, &settings)
    })?;
    if !cli.common.quiet {
        eprintln!("{} {key}", if value.is_some() { "set" } else { "unset" });
    }
    Ok(())
}
