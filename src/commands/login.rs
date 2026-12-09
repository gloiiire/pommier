//! `pommier login` — tout poser d'une traite, comme `gh auth login`.
//!
//! ```text
//!   1. la clé      cherchée sur le disque (AuthKey_*.p8), choisie par numéro
//!   2. le key id   lu dans le nom du fichier — rien à taper
//!   3. l'issuer    le seul à saisir ; repris du presse-papiers s'il y est
//!   4. la preuve   un jeton signé, accepté par Apple
//!   5. l'app       la liste qu'Apple rend pour cette clé, choisie par numéro
//! ```
//!
//! Chaque étape réemploie `config` : `login` n'écrit rien que `config key`,
//! `config issuer` et `config app` n'écriraient pas eux-mêmes.

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use super::{Context, Outcome};
use crate::asc::Asc;
use crate::asc::client::Client;
use crate::config;
use crate::domain::port::AppStore;
use crate::ui::{Failure, Icon, Tone, line, paint, sub_line};

/// Où Apple et ses outils rangent les clés (`altool`, `notarytool`, Xcode
/// cherchent dans les `private_keys`), et où un humain les dépose.
fn search_roots(home: &Path) -> Vec<(PathBuf, usize)> {
    let icloud = home.join("Library/Mobile Documents/com~apple~CloudDocs");
    vec![
        (home.join("Downloads"), 1),
        (home.join("Desktop"), 1),
        (home.join("Documents"), 2),
        (icloud.clone(), 1),
        (icloud.join(".secrets"), 2),
        (home.join(".appstoreconnect/private_keys"), 1),
        (home.join(".private_keys"), 1),
        (home.join("private_keys"), 1),
    ]
}

/// Les `AuthKey_<KEY_ID>.p8` trouvés, le plus récent d'abord. Seuls les
/// **noms** sont lus ici ; le contenu ne l'est qu'une fois la clé choisie.
pub fn find_keys(home: &Path) -> Vec<PathBuf> {
    let mut found: Vec<(SystemTime, PathBuf)> = Vec::new();
    for (root, depth) in search_roots(home) {
        walk(&root, depth, &mut found);
    }
    found.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    let mut paths: Vec<PathBuf> = Vec::new();
    for (_, p) in found {
        if !paths.contains(&p) {
            paths.push(p);
        }
    }
    paths
}

fn walk(dir: &Path, depth: usize, found: &mut Vec<(SystemTime, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() && depth > 1 {
            walk(&path, depth - 1, found);
        } else if meta.is_file() && config::key_id_from_name(&path).is_some() {
            found.push((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), path));
        }
    }
}

/// Une question sur stderr, une réponse lue sur stdin.
fn ask(question: &str) -> Result<String, Failure> {
    eprint!(" {} {question} ", paint("?", Tone::Progress));
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut answer)
        .map_err(|e| Failure::new("Cannot read your answer").reason(e.to_string()))?;
    Ok(answer.trim().to_owned())
}

/// Un choix par numéro, `default` si l'on valide sans rien taper.
fn choose(question: &str, count: usize, default: usize) -> Result<usize, Failure> {
    loop {
        let answer = ask(&format!("{question} [{}]", default + 1))?;
        if answer.is_empty() {
            return Ok(default);
        }
        match answer.parse::<usize>() {
            Ok(n) if (1..=count).contains(&n) => return Ok(n - 1),
            _ => eprintln!("   type a number between 1 and {count}"),
        }
    }
}

/// Un UUID dans le presse-papiers est très probablement l'issuer qu'on
/// vient de copier depuis App Store Connect.
fn issuer_from_clipboard() -> Option<String> {
    let out = Command::new("pbpaste").output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?.trim().to_ascii_lowercase();
    config::is_issuer(&text).then_some(text)
}

const API_KEYS_PAGE: &str = "https://appstoreconnect.apple.com/access/integrations/api";

/// Ce que `login` sait déjà sans demander : les drapeaux de la ligne de
/// commande. Sans terminal (`!` dans Claude Code, un script), ce sont eux qui
/// tranchent ce qu'une question aurait tranché.
pub struct LoginFlags {
    pub key: Option<PathBuf>,
    pub issuer: Option<String>,
}

fn numbered(items: &[String]) {
    for (i, item) in items.iter().enumerate() {
        eprintln!("   {}  {item}", paint(&format!("{:>2}", i + 1), Tone::Progress));
    }
}

/// La clé : le drapeau, sinon **la seule** trouvée, sinon une question — ou,
/// sans terminal, la liste des candidates et le drapeau à ajouter.
fn pick_key(ctx: &Context, home: &Path, flag: Option<PathBuf>, interactive: bool) -> Result<Option<PathBuf>, Failure> {
    if let Some(k) = flag {
        return Ok(Some(PathBuf::from(shellexpand_home(&k.display().to_string(), home))));
    }
    let keys = find_keys(home);
    match keys.as_slice() {
        [only] => {
            eprintln!("{}", line(Icon::Item, "Key", &only.display().to_string(), "Found", Some("the only one")));
            Ok(Some(only.clone()))
        }
        [] if ctx.config.private_key().ok().is_some_and(|(r, _)| r.value.is_some()) => {
            eprintln!("{}", line(Icon::Success, "Key", "already imported", "Kept", None));
            Ok(None)
        }
        [] => {
            eprintln!(
                "{}",
                line(
                    Icon::Warning,
                    "Key",
                    "none found",
                    "Searched",
                    Some("Downloads, Desktop, Documents, iCloud Drive, private_keys")
                )
            );
            eprintln!("{}", sub_line("get one", &format!("{API_KEYS_PAGE} → Team Keys → + (App Manager)")));
            let _ = Command::new("open").arg(API_KEYS_PAGE).status();
            if !interactive {
                return Err(Failure::new("No API key found")
                    .hint("download it from the page just opened, then: pommier login --key <AuthKey_XXXXXXXXXX.p8>")
                    .code("no-credentials"));
            }
            let typed = ask("Path to the downloaded AuthKey_XXXXXXXXXX.p8:")?;
            Ok(Some(PathBuf::from(shellexpand_home(&typed, home))))
        }
        several => {
            numbered(&several.iter().map(|k| k.display().to_string()).collect::<Vec<_>>());
            if !interactive {
                return Err(Failure::new(format!("{} API keys found — which one?", several.len()))
                    .hint("pommier login --key <one of the paths above>")
                    .code("usage"));
            }
            Ok(Some(several[choose("Which API key?", several.len(), 0)?].clone()))
        }
    }
}

/// L'issuer : le drapeau, sinon un UUID du presse-papiers, sinon celui déjà
/// enregistré, sinon une question.
fn pick_issuer(ctx: &Context, flag: Option<String>, interactive: bool) -> Result<String, Failure> {
    if let Some(i) = flag {
        return Ok(i.trim().to_ascii_lowercase());
    }
    let clipboard = issuer_from_clipboard();
    let current = ctx.config.issuer_id().value;
    if !interactive {
        if let Some(c) = clipboard {
            eprintln!("{}", line(Icon::Item, "Issuer", &c, "From clipboard", None));
            return Ok(c);
        }
        return current.ok_or_else(|| {
            Failure::new("No issuer id")
                .reason("it is not in the clipboard, and none is saved")
                .hint(format!("copy it from {API_KEYS_PAGE} (above the keys), then run login again — or pass --issuer"))
                .code("no-credentials")
        });
    }
    // Rien à proposer : on ouvre la page où il est écrit, plutôt que de
    // répéter une règle de format à quelqu'un qui ne sait pas où regarder.
    if clipboard.is_none() && current.is_none() {
        eprintln!("{}", sub_line("issuer", &format!("{API_KEYS_PAGE} — « Issuer ID », above the keys → Copy")));
        let _ = Command::new("open").arg(API_KEYS_PAGE).status();
    }
    loop {
        // Le presse-papiers est **relu à chaque tour** : cliquer « Copy » sur
        // la page puis Entrée suffit, sans rien coller.
        let suggestion = issuer_from_clipboard().or_else(|| current.clone());
        let prompt = match &suggestion {
            Some(s) => format!("Issuer id [{s}]:"),
            None => "Issuer id — click Copy on the page just opened, then press Enter:".into(),
        };
        let typed = ask(&prompt)?;
        let value = if typed.is_empty() { suggestion.clone().unwrap_or_default() } else { typed.to_ascii_lowercase() };
        if config::is_issuer(&value) {
            return Ok(value);
        }
        eprintln!("   an issuer id is a UUID: 8-4-4-4-12 hexadecimal digits");
    }
}

pub fn run(ctx: &mut Context, home: &Path, flags: LoginFlags) -> Result<Outcome, Failure> {
    let interactive = std::io::stdin().is_terminal();

    // ── 1-2. La clé
    if let Some(key) = pick_key(ctx, home, flags.key, interactive)? {
        config::import_key(&mut ctx.config, &key, None)?;
    }

    // ── 3. L'issuer
    let issuer = pick_issuer(ctx, flags.issuer, interactive)?;
    config::set_issuer(&mut ctx.config, issuer)?;

    // ── 4. La preuve, puis 5. l'app
    let store = Asc { client: Client::new(ctx.config.credentials()?) };
    let mut apps = store.apps()?;
    println!(
        "{}",
        line(Icon::Success, "Apple", "accepted", "Authorized", Some(&format!("{} app(s) visible", apps.len())))
    );
    apps.sort_by(|a, b| a.name.cmp(&b.name));
    let wanted = ctx.app_flag.clone();
    match (wanted, apps.len()) {
        (Some(bundle), _) => {
            if !apps.iter().any(|a| a.bundle_id == bundle) {
                return Err(crate::domain::Error::AppNotFound(bundle).into());
            }
            config::set_app(&mut ctx.config, bundle)?;
        }
        (None, 0) => println!("{}", sub_line("apps", "this key sees no app — create its record in App Store Connect")),
        (None, 1) => config::set_app(&mut ctx.config, apps[0].bundle_id.clone())?,
        (None, n) => {
            numbered(&apps.iter().map(|a| format!("{}  {}", a.name, a.bundle_id)).collect::<Vec<_>>());
            if interactive {
                let picked = choose("Default app?", n, 0)?;
                config::set_app(&mut ctx.config, apps[picked].bundle_id.clone())?;
            } else {
                println!(
                    "{}",
                    line(Icon::Warning, "App", "not chosen", "Pending", Some("pommier config app <bundle id above>"))
                );
            }
        }
    }
    println!();
    println!(" Ready. Try {}", paint("`pommier versions`", Tone::Progress));
    Ok(Outcome::Done)
}

/// `~/x` → `$HOME/x` : le shell ne développe pas `~` dans une réponse tapée.
fn shellexpand_home(typed: &str, home: &Path) -> String {
    let unquoted = typed.trim_matches(|c| c == '\'' || c == '"');
    match unquoted.strip_prefix("~/") {
        Some(rest) => home.join(rest).display().to_string(),
        None => unquoted.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_only_apple_named_keys_newest_first() {
        let home = std::env::temp_dir().join(format!("pommier-login-{}", std::process::id()));
        let downloads = home.join("Downloads");
        let _ = std::fs::create_dir_all(&downloads);
        let _ = std::fs::write(downloads.join("AuthKey_AAAAAAAAAA.p8"), "x");
        std::thread::sleep(std::time::Duration::from_millis(20));
        let _ = std::fs::write(downloads.join("AuthKey_BBBBBBBBBB.p8"), "x");
        let _ = std::fs::write(downloads.join("notes.p8"), "x");
        let found = find_keys(&home);
        let names: Vec<String> = found.iter().filter_map(|p| p.file_name()?.to_str().map(str::to_owned)).collect();
        assert_eq!(names, ["AuthKey_BBBBBBBBBB.p8", "AuthKey_AAAAAAAAAA.p8"]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn tilde_and_quotes_are_expanded() {
        let home = Path::new("/Users/x");
        assert_eq!(shellexpand_home("~/Downloads/k.p8", home), "/Users/x/Downloads/k.p8");
        assert_eq!(shellexpand_home("'/a b/k.p8'", home), "/a b/k.p8");
    }
}
