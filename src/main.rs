//! gconsole: the Google Cloud console settings that have no public API.
//! Unofficial; not affiliated with or endorsed by Google.

use std::time::Duration;

use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::Shell;
use pk_cli_config::ConfigStore;
use pk_cli_core::info::{AuthInfo, CliInfo};
use pk_cli_core::{output, CliError, CommonArgs};
use pk_cli_selfupdate::{SelfUpdateArgs, Updater};

use gconsole::commands::{self, Ctx};
use gconsole::config::{self, Config};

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

    /// The Chrome profile (one per Google account) to use. Required by every
    /// command that uses a sign-in; there is no default.
    #[arg(long, global = true, env = "GCONSOLE_PROFILE", value_name = "NAME")]
    profile: Option<String>,

    /// The Google account to act as (`authuser`); defaults to the one
    /// recorded for the profile at sign-in.
    #[arg(short, long, global = true, env = "GCONSOLE_ACCOUNT", value_name = "EMAIL")]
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
    /// List the configured profiles.
    #[command(subcommand)]
    Profiles(ProfilesCmd),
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
    /// --forget also removes its configuration.
    Logout {
        /// Also remove the profile's account and folder from the config.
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
    /// Start the profile's Chrome and leave it running.
    Start {
        /// Bring the window forward.
        #[arg(long)]
        focus: bool,
    },
    /// Stop every Chrome running on the profile.
    Stop,
    /// What runs on the profile and its port (browser-status/v1).
    Status,
}

#[derive(Subcommand, Debug)]
enum ProfilesCmd {
    /// The configured profiles, their accounts, folders and ports.
    #[command(visible_alias = "ls")]
    List,
}

#[derive(clap::Args, Debug)]
struct ProjectArg {
    /// The Cloud project id.
    #[arg(long, env = "GCONSOLE_PROJECT", value_name = "ID", value_parser = project_id)]
    project: String,
}

/// A Cloud project id: 6 to 30 lowercase letters, digits and hyphens,
/// starting with a letter and not ending with a hyphen.
fn project_id(s: &str) -> Result<String, String> {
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
    /// Show the effective configuration.
    Show,
    /// Set a config key.
    Set { key: String, value: String },
    /// Remove a config key.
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
    match &cli.command {
        Command::Config(cmd) => return config_cmd(json, cmd, &store),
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
                    login_hint: Some(format!("{BIN} auth login --profile <name> --account <email>")),
                },
                &[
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

    // An empty GCONSOLE_ACCOUNT or GCONSOLE_PROFILE counts as unset.
    let account = cli.account.clone().filter(|a| !a.is_empty());
    let profile = cli.profile.as_deref().filter(|p| !p.is_empty());
    if let Some(a) = &account {
        config::check_email(a)?;
    }
    let cfg: Config = store.load()?;
    if let Command::Profiles(ProfilesCmd::List) = &cli.command {
        return commands::browser::profiles(json, &cfg);
    }
    let profile_name = cfg.require_profile(profile)?;
    let mut ctx = Ctx {
        common: &cli.common,
        store: &store,
        profile_name,
        account_flag: account,
        cfg,
    };

    match &cli.command {
        Command::Auth(AuthCmd::Login(a)) => commands::auth::login(
            &mut ctx,
            a.dir.as_deref(),
            Duration::from_secs(a.wait * 60),
            a.keep_open,
        ),
        Command::Auth(AuthCmd::Status { offline }) => commands::auth::status(&ctx, *offline),
        Command::Auth(AuthCmd::Logout { forget, force }) => commands::auth::logout(&mut ctx, *forget, *force),
        Command::Browser(BrowserCmd::Start { focus }) => commands::browser::start(&ctx, *focus),
        Command::Browser(BrowserCmd::Stop) => commands::browser::stop(&ctx),
        Command::Browser(BrowserCmd::Status) => commands::browser::status(&ctx),
        Command::Audience(AudienceCmd::Show(p)) => commands::audience::show(&ctx, &p.project),
        Command::Audience(AudienceCmd::Publish(a)) => commands::audience::set_status(
            &ctx,
            &a.project.project,
            true,
            a.owner_approved,
            a.write.dry_run,
            a.write.force,
        ),
        Command::Audience(AudienceCmd::Unpublish(a)) => commands::audience::set_status(
            &ctx,
            &a.project.project,
            false,
            a.owner_approved,
            a.write.dry_run,
            a.write.force,
        ),
        Command::TestUsers(TestUsersCmd::List(p)) => commands::test_users::list(&ctx, &p.project),
        Command::TestUsers(TestUsersCmd::Add(a)) => commands::test_users::change(
            &ctx,
            &a.project.project,
            &a.emails,
            true,
            a.write.dry_run,
            a.write.force,
        ),
        Command::TestUsers(TestUsersCmd::Remove(a)) => commands::test_users::change(
            &ctx,
            &a.project.project,
            &a.emails,
            false,
            a.write.dry_run,
            a.write.force,
        ),
        Command::Scopes(ScopesCmd::List(p)) => commands::audience::scopes(&ctx, &p.project),
        Command::Branding(BrandingCmd::Show(p)) => commands::branding::show(&ctx, &p.project),
        Command::Branding(BrandingCmd::Set(a)) => commands::branding::set(
            &ctx,
            &a.project.project,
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
        Command::Clients(ClientsCmd::List(p)) => commands::clients::list(&ctx, &p.project),
        Command::Clients(ClientsCmd::Show(c)) => commands::clients::show(&ctx, &c.project.project, &c.client),
        Command::Clients(ClientsCmd::Origins(cmd)) => uris(&ctx, cmd, commands::clients::Field::Origins),
        Command::Clients(ClientsCmd::Redirects(cmd)) => uris(&ctx, cmd, commands::clients::Field::Redirects),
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
        &a.client.project.project,
        &a.client.client,
        field,
        &a.uris,
        add,
        a.write.dry_run,
        a.write.force,
    )
}

fn config_cmd(json: bool, cmd: &ConfigCmd, store: &ConfigStore) -> Result<(), CliError> {
    match cmd {
        ConfigCmd::Path => {
            let path = store.path()?;
            output::emit(json, "config-path", serde_json::json!({ "path": path }), |v| {
                println!("{}", v["path"].as_str().unwrap_or_default());
            });
            Ok(())
        }
        ConfigCmd::Show => {
            let cfg: Config = store.load()?;
            let value = serde_json::to_value(&cfg).map_err(|e| CliError::Other(e.to_string()))?;
            output::emit_one(json, "config", value);
            Ok(())
        }
        ConfigCmd::Set { key, value } => {
            let mut cfg: Config = store.load()?;
            cfg.set(key, value)?;
            store.save(&cfg)?;
            eprintln!("set {key}");
            Ok(())
        }
        ConfigCmd::Unset { key } => {
            let mut cfg: Config = store.load()?;
            cfg.unset(key)?;
            store.save(&cfg)?;
            eprintln!("unset {key}");
            Ok(())
        }
    }
}
