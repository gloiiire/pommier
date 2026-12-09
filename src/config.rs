//! `pommier config` — où vivent la clé, l'issuer et l'app visée.
//!
//! Deux sources pour une même valeur, et on dit **toujours** laquelle
//! l'emporte — sinon « j'ai changé la clé et rien ne bouge » reste un
//! mystère (même règle que `vm config`) :
//!
//! ```text
//!   1. l'environnement   ASC_KEY_ID · ASC_ISSUER_ID · ASC_PRIVATE_KEY[_PATH] · POMMIER_APP
//!                        ← ce que lit la CI (secrets GitHub)
//!   2. le fichier        ~/.config/pommier/config.json
//!                        ← ce qu'écrit `pommier config`, sur ton Mac
//! ```
//!
//! **Pourquoi pas `~/.zshrc`, comme `vm` ?** Parce qu'une clé privée n'a rien
//! à faire dans un fichier que tout shell lit et que l'on partage parfois. Le
//! `.p8` est **copié** dans `~/.config/pommier/` en mode `0600` (lisible par
//! toi seul) : il survit au SSD débranché comme au dossier iCloud déplacé.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::asc::token::{self, Credentials};
use crate::ui::{Failure, Icon, command, line, sub_line};

/// Le contenu de `config.json`. Chaque champ est facultatif : on peut poser
/// l'issuer aujourd'hui et la clé demain.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct File {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issuer_id: Option<String>,
    /// Le chemin du `.p8` copié — jamais son contenu.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_file: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
}

/// D'où vient une valeur. Affiché tel quel par `pommier config`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Env(&'static str),
    File,
    Unset,
}

impl Source {
    fn label(self) -> String {
        match self {
            Source::Env(name) => format!("env {name}"),
            Source::File => "config file".into(),
            Source::Unset => "not set".into(),
        }
    }
}

/// Une valeur résolue, avec sa provenance.
pub struct Resolved<T> {
    pub value: Option<T>,
    pub source: Source,
}

pub struct Config {
    pub dir: PathBuf,
    pub file: File,
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

impl Config {
    /// `$XDG_CONFIG_HOME/pommier`, sinon `~/.config/pommier` — sur macOS
    /// comme sur Linux, pour qu'une seule doc vaille partout.
    pub fn default_dir(home: &Path) -> PathBuf {
        env("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config")).join("pommier")
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join("config.json")
    }

    /// Lire le fichier. **Absent n'est pas une erreur** (premier lancement,
    /// ou CI) ; illisible, si — on ne remplace pas en silence ce qu'on ne
    /// comprend pas.
    pub fn load(dir: PathBuf) -> Result<Config, Failure> {
        let path = dir.join("config.json");
        let file = match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| {
                Failure::new(format!("Cannot read {}", path.display()))
                    .reason(e.to_string())
                    .hint("fix the JSON by hand, or pommier config reset")
                    .code("bad-config")
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => File::default(),
            Err(e) => return Err(Failure::new(format!("Cannot read {}", path.display())).reason(e.to_string())),
        };
        Ok(Config { dir, file })
    }

    /// Écrire **atomiquement** et en `0600` : un fichier temporaire, puis un
    /// `rename`. Un `rename` sur le même volume est atomique — un lecteur voit
    /// l'ancien fichier ou le nouveau, jamais un fichier à moitié écrit.
    pub fn save(&self) -> Result<(), Failure> {
        let fail =
            |e: std::io::Error| Failure::new(format!("Cannot write {}", self.path().display())).reason(e.to_string());
        create_private_dir(&self.dir).map_err(fail)?;
        let text = serde_json::to_string_pretty(&self.file)
            .map_err(|e| Failure::new("Cannot serialize the configuration").reason(e.to_string()))?;
        let tmp = self.dir.join("config.json.tmp");
        write_private(&tmp, format!("{text}\n").as_bytes()).map_err(fail)?;
        fs::rename(&tmp, self.path()).map_err(fail)
    }

    // ── La résolution, valeur par valeur ─────────────────────────────────

    pub fn key_id(&self) -> Resolved<String> {
        resolve("ASC_KEY_ID", self.file.key_id.clone())
    }
    pub fn issuer_id(&self) -> Resolved<String> {
        resolve("ASC_ISSUER_ID", self.file.issuer_id.clone())
    }
    pub fn app(&self) -> Resolved<String> {
        resolve("POMMIER_APP", self.file.app.clone())
    }

    /// La clé : son contenu dans `ASC_PRIVATE_KEY` (CI), un chemin dans
    /// `ASC_PRIVATE_KEY_PATH`, ou le fichier importé par `config key`.
    /// Rend aussi le chemin lu, pour que `config` puisse le montrer.
    pub fn private_key(&self) -> Result<(Resolved<String>, Option<PathBuf>), Failure> {
        // `ASC_PRIVATE_KEY_BASE64` : le nom que la CI de Pinkha emploie déjà.
        for name in ["ASC_PRIVATE_KEY", "ASC_PRIVATE_KEY_BASE64"] {
            if let Some(content) = env(name) {
                let r = Resolved { value: Some(token::normalize_pem(&content)), source: Source::Env(name) };
                return Ok((r, None));
            }
        }
        let (path, source) = match (env("ASC_PRIVATE_KEY_PATH"), &self.file.key_file) {
            (Some(p), _) => (PathBuf::from(p), Source::Env("ASC_PRIVATE_KEY_PATH")),
            (None, Some(p)) => (p.clone(), Source::File),
            (None, None) => return Ok((Resolved { value: None, source: Source::Unset }, None)),
        };
        let content = fs::read_to_string(&path).map_err(|e| {
            Failure::new(format!("Cannot read the private key {}", path.display()))
                .reason(e.to_string())
                .hint("import it again: pommier config key <AuthKey_XXXXXXXXXX.p8>")
                .code("no-credentials")
        })?;
        Ok((Resolved { value: Some(content), source }, Some(path)))
    }

    /// Les trois secrets, ou une erreur qui nomme **celui** qui manque.
    pub fn credentials(&self) -> Result<Credentials, Failure> {
        let missing = |what: &str, var: &str, hint: &str| {
            Failure::new(format!("No {what} configured"))
                .reason(format!("neither {var} nor {} sets it", self.path().display()))
                .hint(hint.to_owned())
                .code("no-credentials")
        };
        let private_key =
            self.private_key()?.0.value.ok_or_else(|| {
                missing("private key", "ASC_PRIVATE_KEY", "pommier config key <AuthKey_XXXXXXXXXX.p8>")
            })?;
        let key_id =
            self.key_id().value.ok_or_else(|| missing("key id", "ASC_KEY_ID", "pommier config key-id <KEY_ID>"))?;
        let issuer_id = self
            .issuer_id()
            .value
            .ok_or_else(|| missing("issuer id", "ASC_ISSUER_ID", "pommier config issuer <ISSUER_ID>"))?;
        Ok(Credentials { key_id, issuer_id, private_key })
    }
}

fn resolve(name: &'static str, from_file: Option<String>) -> Resolved<String> {
    match (env(name), from_file) {
        (Some(v), _) => Resolved { value: Some(v), source: Source::Env(name) },
        (None, Some(v)) => Resolved { value: Some(v), source: Source::File },
        (None, None) => Resolved { value: None, source: Source::Unset },
    }
}

fn create_private_dir(d: &Path) -> std::io::Result<()> {
    fs::create_dir_all(d)?;
    fs::set_permissions(d, fs::Permissions::from_mode(0o700))
}

/// Créer un fichier en `0600` **dès sa création** — pas créé lisible puis
/// restreint, ce qui laisserait un instant où un autre compte pourrait le lire.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    f.write_all(bytes)?;
    // `mode` ne s'applique qu'à la création : on le repose si le fichier existait.
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

// ── Les validations ──────────────────────────────────────────────────────

/// `AuthKey_ABC123DEFG.p8` → `ABC123DEFG` : Apple nomme le fichier d'après
/// l'identifiant de la clé. On le lit plutôt que de le faire retaper.
pub fn key_id_from_name(path: &Path) -> Option<String> {
    let id = path.file_stem()?.to_str()?.strip_prefix("AuthKey_")?;
    is_key_id(id).then(|| id.to_owned())
}

/// Un identifiant de clé d'Apple : dix caractères, majuscules et chiffres.
pub fn is_key_id(s: &str) -> bool {
    s.len() == 10 && s.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// Un issuer : un UUID, `8-4-4-4-12` chiffres hexadécimaux.
pub fn is_issuer(s: &str) -> bool {
    let groups: Vec<&str> = s.split('-').collect();
    groups.len() == 5
        && groups.iter().zip([8, 4, 4, 4, 12]).all(|(g, n)| g.len() == n && g.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Un bundle id : `com.example.App` — au moins deux segments, sans espace.
pub fn is_bundle_id(s: &str) -> bool {
    s.contains('.')
        && s.split('.').all(|seg| !seg.is_empty() && seg.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

// ── Les actions de `pommier config` ──────────────────────────────────────

/// `pommier config` — chaque valeur, et d'où elle vient.
pub fn show(cfg: &Config) -> Result<(), Failure> {
    let row = |name: &str, r: Resolved<String>| {
        let (icon, value) = match &r.value {
            Some(v) => (Icon::Success, v.clone()),
            None => (Icon::Warning, "—".into()),
        };
        println!("{}", line(icon, name, &value, &r.source.label(), None));
    };
    row("Key id", cfg.key_id());
    row("Issuer", cfg.issuer_id());

    // La clé : jamais son contenu, seulement d'où elle vient.
    match cfg.private_key() {
        Ok((r, path)) if r.value.is_some() => {
            let shown = path.map(|p| p.display().to_string());
            println!("{}", line(Icon::Success, "Key", "present", &r.source.label(), shown.as_deref()));
        }
        Ok(_) => println!("{}", line(Icon::Warning, "Key", "—", "not set", None)),
        Err(e) => println!("{}", line(Icon::Failure, "Key", "unreadable", &e.what, None)),
    }
    row("App", cfg.app());
    println!("{}", sub_line("file", &cfg.path().display().to_string()));

    if cfg.credentials().is_err() {
        println!();
        println!(" Set what is missing, then {}:", command("pommier config check"));
        println!("   {}", command("pommier config key ~/Downloads/AuthKey_XXXXXXXXXX.p8"));
        println!("   {}", command("pommier config issuer <ISSUER_ID>"));
        println!("   {}", command("pommier config app com.example.App"));
        println!("   Both ids are in App Store Connect → Users and Access → Integrations → App Store Connect API.");
    }
    Ok(())
}

/// `pommier config key <fichier.p8>` — vérifier la clé, puis la copier en `0600`.
pub fn import_key(cfg: &mut Config, source: &Path, key_id: Option<String>) -> Result<(), Failure> {
    let content = fs::read_to_string(source)
        .map_err(|e| Failure::new(format!("Cannot read {}", source.display())).reason(e.to_string()))?;
    let key_id = match key_id.or_else(|| key_id_from_name(source)) {
        Some(k) if is_key_id(&k) => k,
        Some(k) => {
            return Err(Failure::new(format!("`{k}` is not an App Store Connect key id"))
                .reason("a key id is 10 characters, uppercase letters and digits")
                .hint("pommier config key <file.p8> --key-id ABC123DEFG"));
        }
        None => {
            return Err(Failure::new("Cannot tell the key id from the file name")
                .reason(format!("{} is not named AuthKey_<KEY_ID>.p8", source.display()))
                .hint("pass it: --key-id ABC123DEFG"));
        }
    };

    // **On signe avant d'écrire.** Un `.p8` tronqué ou d'un autre format doit
    // être refusé ici, pas au premier appel à Apple, trois jours plus tard.
    let trial = Credentials {
        key_id: key_id.clone(),
        issuer_id: "00000000-0000-0000-0000-000000000000".into(),
        private_key: content.clone(),
    };
    token::forge(&trial).map_err(|e| Failure::from(e).hint("download the key again from App Store Connect"))?;

    create_private_dir(&cfg.dir)
        .map_err(|e| Failure::new(format!("Cannot create {}", cfg.dir.display())).reason(e.to_string()))?;
    let target = cfg.dir.join(format!("AuthKey_{key_id}.p8"));
    write_private(&target, content.as_bytes())
        .map_err(|e| Failure::new(format!("Cannot write {}", target.display())).reason(e.to_string()))?;
    cfg.file.key_file = Some(target.clone());
    cfg.file.key_id = Some(key_id.clone());
    cfg.save()?;

    println!("{}", line(Icon::Success, "Key", &key_id, "Imported", Some(&target.display().to_string())));
    println!("{}", sub_line("mode", "0600 — readable by you only"));
    println!("{}", sub_line("next", &format!("you may delete {} — pommier keeps its own copy", source.display())));
    warn_if_env_wins(cfg.key_id().source);
    Ok(())
}

pub fn set_key_id(cfg: &mut Config, k: String) -> Result<(), Failure> {
    if !is_key_id(&k) {
        return Err(Failure::new(format!("`{k}` is not an App Store Connect key id"))
            .reason("a key id is 10 characters, uppercase letters and digits"));
    }
    cfg.file.key_id = Some(k.clone());
    cfg.save()?;
    println!("{}", line(Icon::Success, "Key id", &k, "Saved", None));
    warn_if_env_wins(cfg.key_id().source);
    Ok(())
}

pub fn set_issuer(cfg: &mut Config, i: String) -> Result<(), Failure> {
    let i = i.trim().to_ascii_lowercase();
    if !is_issuer(&i) {
        return Err(Failure::new(format!("`{i}` is not an issuer id"))
            .reason("an issuer id is a UUID: 8-4-4-4-12 hexadecimal digits")
            .hint("copy it from App Store Connect → Users and Access → Integrations"));
    }
    cfg.file.issuer_id = Some(i.clone());
    cfg.save()?;
    println!("{}", line(Icon::Success, "Issuer", &i, "Saved", None));
    warn_if_env_wins(cfg.issuer_id().source);
    Ok(())
}

pub fn set_app(cfg: &mut Config, a: String) -> Result<(), Failure> {
    if !is_bundle_id(&a) {
        return Err(Failure::new(format!("`{a}` is not a bundle id")).reason("a bundle id looks like com.example.App"));
    }
    cfg.file.app = Some(a.clone());
    cfg.save()?;
    println!("{}", line(Icon::Success, "App", &a, "Saved", None));
    warn_if_env_wins(cfg.app().source);
    Ok(())
}

/// `pommier config reset` — retire `config.json`. **Garde les clés** : Apple
/// ne laisse télécharger un `.p8` qu'une fois ; en effacer une en passant
/// serait irréparable.
pub fn reset(cfg: &Config) -> Result<(), Failure> {
    match fs::remove_file(cfg.path()) {
        Ok(()) => {
            println!("{}", line(Icon::Success, "Config", &cfg.path().display().to_string(), "Removed", None));
            println!("{}", sub_line("kept", &format!("the .p8 keys in {} — delete them by hand", cfg.dir.display())));
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!(" Nothing to reset — {} does not exist", cfg.path().display());
            Ok(())
        }
        Err(e) => Err(Failure::new(format!("Cannot remove {}", cfg.path().display())).reason(e.to_string())),
    }
}

/// Une valeur écrite dans le fichier ne sert à rien si l'environnement la
/// masque. On le dit tout de suite, plutôt qu'au prochain « rien ne bouge ».
fn warn_if_env_wins(source: Source) {
    if let Source::Env(name) = source {
        println!(
            "{}",
            line(Icon::Warning, "Env", name, "Overrides", Some("the environment wins over the config file — unset it"))
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_id_is_read_from_apple_s_file_name() {
        assert_eq!(key_id_from_name(Path::new("/x/AuthKey_ABC123DEFG.p8")).as_deref(), Some("ABC123DEFG"));
        assert_eq!(key_id_from_name(Path::new("/x/key.p8")), None);
        assert_eq!(key_id_from_name(Path::new("/x/AuthKey_abc.p8")), None);
    }

    #[test]
    fn valid_shapes() {
        assert!(is_issuer("69a6de7f-1234-47e3-e053-5b8c7c11a4d1"));
        assert!(!is_issuer("69a6de7f-1234-47e3-e053"));
        assert!(is_bundle_id("com.labibleont.ONT"));
        assert!(is_bundle_id("app.pinkha.Pinkha-iOS"));
        assert!(!is_bundle_id("ONT"));
        assert!(!is_bundle_id("com..ONT"));
    }

    #[test]
    fn the_file_is_written_0600_and_reads_back() {
        let dir = std::env::temp_dir().join(format!("pommier-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut cfg = Config::load(dir.clone()).expect("absent = vide");
        assert!(cfg.file.app.is_none());
        cfg.file.app = Some("com.example.App".into());
        cfg.save().expect("écriture");
        let mode = fs::metadata(cfg.path()).expect("métadonnées").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let again = Config::load(dir.clone()).expect("relecture");
        assert_eq!(again.file.app.as_deref(), Some("com.example.App"));
        let _ = fs::remove_dir_all(&dir);
    }
}
