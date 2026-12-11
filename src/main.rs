//! `pommier` — App Store Connect from any terminal: versions, the Asset
//! Library showcase, and the guard on version numbers.
//!
//! ```text
//!   main ──► commands ──► domain::port::AppStore ◄── asc::Asc ──► Apple
//!                │              ▲
//!                └──► ui        └── domain (typed, no I/O)
//! ```
//!
//! L'interface suit la charte de cocker — voir `ui.rs`.

mod asc;
mod commands;
mod config;
mod domain;
mod errors;
mod ui;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{CommandFactory, Parser, Subcommand};

use commands::assets::PushRequest;
use commands::{Context, Outcome, PlatformArg, failure_json};
use config::Config;
use ui::{Failure, Tone, command, paint};

#[derive(Parser)]
#[command(name = "pommier", version, about = "App Store Connect from any terminal")]
struct Cli {
    /// Bundle id of the app (overrides POMMIER_APP and the config file)
    #[arg(long, value_name = "BUNDLE_ID", global = true)]
    app: Option<String>,

    /// Print one JSON object on stdout instead of human output (stable from 1.0)
    #[arg(long, global = true)]
    json: bool,

    /// Print only results, no progress
    #[arg(short, long, global = true)]
    quiet: bool,

    /// Show every call to Apple (method, path, status, time) and the details the old scripts printed
    #[arg(short, long, global = true)]
    verbose: bool,

    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// Set everything up: find your API key, ask the issuer, pick the app
    Login {
        /// The .p8 to import [default: the only AuthKey_*.p8 found, or ask]
        #[arg(long, value_name = "FILE")]
        key: Option<PathBuf>,
        /// The issuer id [default: a UUID in the clipboard, or ask]
        #[arg(long, value_name = "UUID")]
        issuer: Option<String>,
    },
    /// List the app's versions, newest first, with the locales of live ones
    #[command(visible_alias = "ls")]
    Versions {
        #[arg(short, long, value_enum)]
        platform: Option<PlatformArg>,
        /// How many versions to show
        #[arg(short = 'n', long, default_value_t = 10)]
        limit: usize,
    },
    /// Is this version number still free? Exit 0 free, 3 taken, 1 unknown
    Available {
        /// The public version number, e.g. 1.0.11
        number: String,
        #[arg(short, long, value_enum, default_value = "ios")]
        platform: PlatformArg,
    },
    /// The showcase images of the Asset Library, and where they are placed
    Assets {
        #[command(subcommand)]
        action: Option<AssetsAction>,
    },
    /// Builds: wait until Apple has processed one
    Build {
        #[command(subcommand)]
        action: BuildAction,
    },
    /// Deliver a build to a beta group and request beta review
    Beta {
        /// Build number (CFBundleVersion), e.g. 261209.1830
        build: String,
        /// Beta group name, exactly as in App Store Connect
        #[arg(short, long, env = "POMMIER_BETA_GROUP")]
        group: String,
        /// What testers read — only the first paragraph is kept (a commit message works)
        #[arg(long)]
        notes: Option<String>,
        /// Locale for the notes if the build has none yet [default: the app's primary locale]
        #[arg(short, long)]
        locale: Option<String>,
        /// Read everything, say what would be written, write nothing
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        wait: WaitArgs,
    },
    /// Submit a build to App Store review (version, contact, what's new, submission)
    Submit {
        /// Build number (CFBundleVersion)
        build: String,
        /// The store file (JSON) with the review contact and what's new
        #[arg(short, long, value_name = "FILE")]
        file: PathBuf,
        /// An Asset Library image to join to the same submission, by file name (repeatable)
        #[arg(long = "asset", value_name = "FILE_NAME")]
        assets: Vec<String>,
        /// Read everything, say what would be written, write nothing
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        wait: WaitArgs,
    },
    /// App Store product page: texts, app info, content rights, screenshots
    Listing {
        #[command(subcommand)]
        action: ListingAction,
    },
    /// In-app event of a release: the "Major Update" card in App Store search
    Event {
        #[command(subcommand)]
        action: EventAction,
    },
    /// Accessibility label and URL — only flags Apple names, never guessed
    Accessibility {
        /// Public accessibility page; set only if it answers 200
        #[arg(long)]
        url: Option<String>,
        /// A feature the app fully supports, e.g. dark-interface (repeatable)
        #[arg(long = "supports", value_name = "FEATURE")]
        supports: Vec<String>,
    },
    /// Beta and App Store review status: builds, versions, submissions (read-only)
    Review {
        #[arg(short, long, value_enum, default_value = "ios")]
        platform: PlatformArg,
        /// How many builds to show
        #[arg(short = 'n', long, default_value_t = 8)]
        limit: usize,
        /// Show the review contact's name, e-mail and phone — on a terminal only, never in CI logs
        #[arg(long)]
        show_contact: bool,
    },
    /// Read any API path, raw JSON — GET only, like `gh api`
    Api {
        /// e.g. apps/123/appStoreVersions (v1/ is added if missing)
        path: String,
        /// A query parameter, key=value (repeatable), like `gh api -f`
        #[arg(short = 'f', long = "field", value_name = "KEY=VALUE")]
        query: Vec<String>,
    },
    /// Show or set the API key, the issuer id and the app
    Config {
        #[command(subcommand)]
        action: Option<ConfigAction>,
    },
    /// Print a completion script — `pommier completions zsh`, or `kiro --install`
    Completions {
        shell: CompletionTarget,
        /// kiro only: write the spec to ~/.fig/autocomplete/build/pommier.js
        #[arg(long)]
        install: bool,
    },
}

/// Les shells de `clap_complete`, plus **Kiro** (l'autocomplétion d'Amazon,
/// héritière de Fig), qui lit une spec JavaScript et non un script de shell.
#[derive(Clone, Copy, clap::ValueEnum)]
enum CompletionTarget {
    Bash,
    Zsh,
    Fish,
    Elvish,
    Powershell,
    Kiro,
}

/// Les options communes aux commandes qui attendent un build.
#[derive(clap::Args)]
struct WaitArgs {
    #[arg(short, long, value_enum, default_value = "ios")]
    platform: PlatformArg,
    /// Give up after this many minutes
    #[arg(long, value_name = "MINUTES", default_value_t = commands::build::DEFAULT_WAIT_MINUTES)]
    timeout: u64,
    /// The build is known to be at Apple: check once, do not wait
    #[arg(long)]
    no_wait: bool,
}

impl WaitArgs {
    fn wait(&self) -> commands::build::Wait {
        commands::build::Wait { minutes: self.timeout, named: self.no_wait }
    }
}

#[derive(Subcommand)]
enum BuildAction {
    /// Wait until the build is VALID (exit 1 if Apple rejects it or time runs out)
    Wait {
        build: String,
        #[command(flatten)]
        wait: WaitArgs,
    },
}

#[derive(Subcommand)]
enum ListingAction {
    /// Write the product page from a store file
    Push {
        /// The store file (JSON)
        #[arg(short, long, value_name = "FILE")]
        file: PathBuf,
        /// The public version number the page describes, e.g. 1.0.11
        #[arg(long, value_name = "NUMBER")]
        version: String,
        #[arg(short, long, value_enum, default_value = "ios")]
        platform: PlatformArg,
        /// Also replace the screenshots listed in the store file
        #[arg(long)]
        screenshots: bool,
        /// Locale that receives the screenshots [default: the app's primary locale]
        #[arg(long, value_name = "CODE")]
        screenshots_locale: Option<String>,
        /// Read everything, say what would be written, write nothing
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum EventAction {
    /// Create or update the event of a version from an event file
    #[command(after_help = "\
The event file (JSON) — only `locales` is required, {version} is replaced:

  {
    \"reference_name\": \"Major update {version}\",
    \"badge\": \"MAJOR_UPDATE\",
    \"when\": \"minor\",                 minor: x.y.0 only · always: every version
    \"deep_link\": \"myapp://whats-new\",
    \"primary_locale\": \"fr-FR\",
    \"starts_in_days\": 3,
    \"duration_days\": 14,              31 at most
    \"territories\": [\"FRA\"],           omitted: every territory
    \"locales\": {
      \"fr-FR\": {
        \"name\": \"Version {version}\",        30 characters
        \"short_description\": \"…\",           50
        \"long_description\": \"…\",            120
        \"card\": \"event/card.png\",           1920×1080
        \"details\": \"event/details.png\"      1080×1920
      }
    }
  }

The event is found again by its reference name: running twice never
creates two. Without --submit it waits in the open submission, and
`pommier submit` sends it with the version.")]
    Push {
        /// The event file (JSON)
        #[arg(short, long, value_name = "FILE")]
        file: PathBuf,
        /// The version the event announces, e.g. 1.2.0
        #[arg(long, value_name = "NUMBER")]
        version: String,
        #[arg(short, long, value_enum, default_value = "ios")]
        platform: PlatformArg,
        /// First day of the event [default: today + starts_in_days]
        #[arg(long, value_name = "YYYY-MM-DD")]
        start: Option<String>,
        /// Send the review submission now instead of waiting for the version
        #[arg(long, conflicts_with = "no_review")]
        submit: bool,
        /// Prepare the event only: touch no review submission
        #[arg(long)]
        no_review: bool,
        /// Read everything, say what would be written, write nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Delete the event of a version — only while it is still editable
    Delete {
        /// The event file (JSON): it gives the reference name
        #[arg(short, long, value_name = "FILE")]
        file: PathBuf,
        /// The version the event announces, e.g. 1.2.0
        #[arg(long, value_name = "NUMBER")]
        version: String,
        /// Say what would be deleted, delete nothing
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum AssetsAction {
    /// List the library's images and the version a placement would target
    #[command(visible_alias = "st")]
    Status {
        #[arg(short, long, value_enum, default_value = "ios")]
        platform: PlatformArg,
    },
    /// Upload images, place them on named locales, optionally submit them
    Push {
        /// Product page header image (3840×1646)
        #[arg(long, value_name = "FILE")]
        header: Option<PathBuf>,
        /// Search results image (3840×2560)
        #[arg(long, value_name = "FILE")]
        search: Option<PathBuf>,
        /// Upload to the library without placing it (repeatable)
        #[arg(long, value_name = "FILE")]
        extra: Vec<PathBuf>,
        /// Locale to place on (repeatable) [default: the app's primary locale]
        #[arg(short, long, value_name = "CODE", conflicts_with = "all_locales")]
        locale: Vec<String>,
        /// Place on every localization of the editable version
        #[arg(long)]
        all_locales: bool,
        #[arg(short, long, value_enum, default_value = "ios")]
        platform: PlatformArg,
        /// Upload only; set no placement (no editable version needed)
        #[arg(long, conflicts_with_all = ["locale", "all_locales"])]
        upload_only: bool,
        /// Send new images to App Review afterwards
        #[arg(long)]
        submit: bool,
        /// Show what would be done; change nothing
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum ConfigAction {
    /// Show each value and where it comes from
    Show,
    /// Import an API key (.p8): verified, then copied with mode 0600
    Key {
        file: PathBuf,
        /// Needed only if the file is not named AuthKey_<KEY_ID>.p8
        #[arg(long, value_name = "KEY_ID")]
        key_id: Option<String>,
    },
    /// Set the key id alone
    KeyId { key_id: String },
    /// Set the issuer id (a UUID, under Users and Access → Integrations)
    Issuer { issuer_id: String },
    /// Set the default app
    App { bundle_id: String },
    /// Sign a token and ask Apple whether it accepts it
    Check,
    /// Remove the config file (keeps the imported keys)
    Reset,
}

fn main() -> ExitCode {
    // `pommier versions | head -1` : `head` ferme le tuyau, l'écriture
    // suivante reçoit EPIPE. Les outils Unix meurent alors en silence ;
    // Rust ignore SIGPIPE par défaut, et `println!` panique. On rend à
    // SIGPIPE son comportement Unix.
    //
    // SAFETY : appelé une seule fois, avant tout fil d'exécution ; SIG_DFL
    // est une disposition valide pour SIGPIPE.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    // L'aide générale est la nôtre (`help`), groupée par intention ; celle
    // des sous-commandes reste celle de clap.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || matches!(args.as_slice(), [a] if a == "-h" || a == "--help" || a == "help") {
        help();
        return ExitCode::SUCCESS;
    }

    let cli = Cli::parse();
    let json = cli.json;
    match run(cli) {
        Ok(outcome) => ExitCode::from(outcome.code()),
        Err(failure) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&failure_json(&failure)).unwrap_or_default());
            } else {
                failure.print();
            }
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<Outcome, Failure> {
    let home = std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| Failure::new("HOME is not set"))?;
    let mut ctx = Context {
        app_flag: cli.app,
        json: cli.json,
        quiet: cli.quiet,
        verbose: cli.verbose,
        config: Config::load(Config::default_dir(&home))?,
    };

    // La spec Kiro suit le binaire, s'il y en a une (voir `kiro.rs`).
    if !matches!(cli.action, Some(Action::Completions { .. })) {
        commands::kiro::refresh_if_stale(&mut Cli::command(), &home);
    }

    match cli.action {
        // `pommier` seul est intercepté par `main` (aide) ; ce bras ne sert
        // qu'à `pommier --json` ou `pommier -q` sans commande.
        None => {
            help();
            Ok(Outcome::Done)
        }
        Some(Action::Login { key, issuer }) => {
            commands::login::run(&mut ctx, &home, commands::login::LoginFlags { key, issuer })
        }
        Some(Action::Versions { platform, limit }) => commands::versions::run(&ctx, platform.map(Into::into), limit),
        Some(Action::Available { number, platform }) => commands::available::run(&ctx, &number, platform.into()),
        Some(Action::Assets { action }) => {
            match action.unwrap_or(AssetsAction::Status { platform: PlatformArg::Ios }) {
                AssetsAction::Status { platform } => commands::assets::status(&ctx, platform.into()),
                AssetsAction::Push {
                    header,
                    search,
                    extra,
                    locale,
                    all_locales,
                    platform,
                    upload_only,
                    submit,
                    dry_run,
                } => {
                    let request = PushRequest {
                        header,
                        search,
                        extra,
                        locales: locale,
                        all_locales,
                        platform: platform.into(),
                        upload_only,
                        submit,
                        dry_run,
                    };
                    commands::assets::push(&ctx, request)
                }
            }
        }
        Some(Action::Build { action: BuildAction::Wait { build, wait } }) => {
            commands::build::run(&ctx, &build, wait.platform.into(), wait.wait())
        }
        Some(Action::Beta { build, group, notes, locale, dry_run, wait }) => commands::beta::run(
            &ctx,
            commands::beta::BetaRequest {
                number: build,
                group,
                notes,
                locale,
                platform: wait.platform.into(),
                wait: wait.wait(),
                dry_run,
            },
        ),
        Some(Action::Submit { build, file, assets, dry_run, wait }) => commands::submit::run(
            &ctx,
            commands::submit::SubmitRequest {
                number: build,
                file,
                platform: wait.platform.into(),
                wait: wait.wait(),
                assets,
                dry_run,
            },
        ),
        Some(Action::Listing {
            action: ListingAction::Push { file, version, platform, screenshots, screenshots_locale, dry_run },
        }) => commands::listing::run(
            &ctx,
            commands::listing::ListingRequest {
                file,
                version,
                platform: platform.into(),
                screenshots,
                screenshots_locale,
                dry_run,
            },
        ),
        Some(Action::Event {
            action: EventAction::Push { file, version, platform, start, submit, no_review, dry_run },
        }) => commands::event::run(
            &ctx,
            commands::event::EventRequest {
                file,
                version,
                platform: platform.into(),
                start,
                submit,
                no_review,
                dry_run,
            },
        ),
        Some(Action::Event { action: EventAction::Delete { file, version, dry_run } }) => {
            commands::event::delete(&ctx, commands::event::DeleteRequest { file, version, dry_run })
        }
        Some(Action::Accessibility { url, supports }) => {
            commands::accessibility::run(&ctx, commands::accessibility::AccessibilityRequest { url, supports })
        }
        Some(Action::Api { path, query }) => commands::api::run(&ctx, &path, &query),
        Some(Action::Review { platform, limit, show_contact }) => {
            commands::review::run(&ctx, platform.into(), limit, show_contact)
        }
        Some(Action::Config { action }) => {
            match action.unwrap_or(ConfigAction::Show) {
                ConfigAction::Show => config::show(&ctx.config)?,
                ConfigAction::Key { file, key_id } => config::import_key(&mut ctx.config, &file, key_id)?,
                ConfigAction::KeyId { key_id } => config::set_key_id(&mut ctx.config, key_id)?,
                ConfigAction::Issuer { issuer_id } => config::set_issuer(&mut ctx.config, issuer_id)?,
                ConfigAction::App { bundle_id } => config::set_app(&mut ctx.config, bundle_id)?,
                ConfigAction::Check => return commands::check::run(&ctx),
                ConfigAction::Reset => config::reset(&ctx.config)?,
            }
            Ok(Outcome::Done)
        }
        Some(Action::Completions { shell, install }) => {
            let shell = match shell {
                CompletionTarget::Kiro => return commands::kiro::run(&mut Cli::command(), install, &home),
                CompletionTarget::Bash => clap_complete::Shell::Bash,
                CompletionTarget::Zsh => clap_complete::Shell::Zsh,
                CompletionTarget::Fish => clap_complete::Shell::Fish,
                CompletionTarget::Elvish => clap_complete::Shell::Elvish,
                CompletionTarget::Powershell => clap_complete::Shell::PowerShell,
            };
            if install {
                return Err(Failure::new("--install is for kiro only")
                    .hint("for a shell, Homebrew installs the script; or: pommier completions zsh > _pommier")
                    .code("usage"));
            }
            clap_complete::generate(shell, &mut Cli::command(), "pommier", &mut std::io::stdout());
            Ok(Outcome::Done)
        }
    }
}

/// L'aide générale, à la manière de `cocker --help` : une bannière, puis les
/// commandes **groupées par intention**, pas par ordre alphabétique.
fn help() {
    let title = |t: &str| paint(t, Tone::Bold);
    let cmd = |c: &str, d: &str| format!("    {}  {d}", paint(&format!("{c:<18}"), Tone::Progress));
    let example = |c: &str, d: &str| format!("    $ {}  {d}", paint(&format!("{c:<38}"), Tone::Progress));

    let banner = r"
                                 _
 _ __   ___  _ __ ___  _ __ ___ (_) ___ _ __
| '_ \ / _ \| '_ ` _ \| '_ ` _ \| |/ _ \ '__|
| |_) | (_) | | | | | | | | | | | |  __/ |
| .__/ \___/|_| |_| |_|_| |_| |_|_|\___|_|
|_|";
    println!("{}", paint(banner, Tone::Accent));
    println!("  App Store Connect from any terminal · v{}", env!("CARGO_PKG_VERSION"));
    println!("  versions, the Asset Library showcase, and the guard on version numbers");
    println!();
    println!("  {}", title("USAGE"));
    println!("    $ pommier <command> [options]");
    println!("    $ pommier <command> -h   command-specific help");
    println!();
    println!("  {}", title("GET STARTED"));
    println!("{}", example("pommier login", "Find your API key, check it with Apple, pick the app"));
    println!("{}", example("pommier versions", "See the app's versions and their locales"));
    println!("{}", example("pommier assets status", "See the showcase images and their placements"));
    println!();
    println!("  {}", title("VERSIONS"));
    println!("{}", cmd("versions, ls", "Newest first, with the locales of live versions"));
    println!("{}", cmd("available <number>", "Is this number still free? (exit 3 if taken)"));
    println!();
    println!("  {}", title("DELIVERY"));
    println!("{}", cmd("build wait <n>", "Wait until Apple has processed a build"));
    println!("{}", cmd("beta <n>", "Attach to a beta group, request beta review"));
    println!("{}", cmd("submit <n>", "Version, contact, what's new, App Store review"));
    println!("{}", cmd("review", "Beta and App Store review status (read-only)"));
    println!();
    println!("  {}", title("PRODUCT PAGE"));
    println!("{}", cmd("listing push", "Texts, app info, rights, screenshots — from a file"));
    println!("{}", cmd("accessibility", "Accessibility label and URL"));
    println!("{}", cmd("event push", "In-app event of a release — from a file"));
    println!("{}", cmd("event delete", "Delete that event while it is still editable"));
    println!();
    println!("  {}", title("ASSET LIBRARY"));
    println!("{}", cmd("assets status", "Images, states, and where a placement would go"));
    println!("{}", cmd("assets push", "Upload, place on named locales, --submit for review"));
    println!();
    println!("  {}", title("RAW"));
    println!("{}", cmd("api <path>", "GET any API path, raw JSON (-f key=value)"));
    println!();
    println!("  {}", title("CONFIGURATION"));
    println!("{}", cmd("config", "Show each value and where it comes from"));
    println!("{}", cmd("config key <.p8>", "Import an API key, verified first"));
    println!("{}", cmd("config issuer", "Set the issuer id"));
    println!("{}", cmd("config app", "Set the default app"));
    println!("{}", cmd("config check", "Sign a token and ask Apple"));
    println!("{}", cmd("config reset", "Remove the config file (keeps the keys)"));
    println!();
    println!("  {}", title("SHELL INTEGRATION"));
    println!("{}", cmd("completions", "Print a completion script — bash, zsh, fish"));
    println!("{}", cmd("completions kiro", "The Kiro (Amazon) spec — --install puts it in place"));
    println!();
    println!("  {}", title("OPTIONS"));
    println!("{}", cmd("--app <bundle id>", "Which app (env POMMIER_APP, or config app)"));
    println!("{}", cmd("--json", "One JSON object on stdout — for scripts and CI"));
    println!("{}", cmd("-q, --quiet", "Results only, no progress"));
    println!("{}", cmd("-v, --verbose", "Every call to Apple, timed, plus every detail"));
    println!("{}", cmd("-V, --version", "Print the version"));
    println!();
    println!("  {}", title("ENVIRONMENT (CI)"));
    println!("    ASC_KEY_ID · ASC_ISSUER_ID · ASC_PRIVATE_KEY (the .p8 content) · POMMIER_APP");
    println!();
    println!("  Run {} for command-specific help.", command("pommier <command> -h"));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Toute la grammaire, vérifiée d'un coup. `clap` ne contrôle ses
    /// conflits (deux options `-q`…) qu'au lancement de la sous-commande
    /// concernée : sans cette épreuve, `pommier api` paniquait chez
    /// l'utilisateur, le 10 décembre 2026, et nulle part avant.
    #[test]
    fn the_whole_command_line_is_consistent() {
        Cli::command().debug_assert();
    }
}
