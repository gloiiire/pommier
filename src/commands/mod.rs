//! Les **commandes** — l'orchestration : elles lisent les arguments, parlent
//! au port, et rendent compte à l'humain ou à la machine (`--json`).
//!
//! Ce qu'elles ne font pas : parler HTTP (c'est `asc/`), ni décider d'une
//! règle métier (c'est `domain/`). Une commande enchaîne des décisions déjà
//! prises ailleurs, et les **dit**.

pub mod accessibility;
pub mod api;
pub mod assets;
pub mod available;
pub mod beta;
pub mod build;
pub mod check;
pub mod event;
pub mod kiro;
pub mod listing;
pub mod login;
pub mod review;
pub mod submit;
pub mod versions;

use serde_json::{Value, json};

use crate::asc::Asc;
use crate::asc::client::Client;
use crate::config::Config;
use crate::domain::Platform;
use crate::ui::Failure;

/// Le code de sortie d'une commande qui a abouti. `Taken` (3) n'est pas une
/// panne : c'est une **réponse** (« ce numéro est pris »), et un workflow
/// doit pouvoir la distinguer d'un réseau tombé (1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Taken,
}

impl Outcome {
    pub fn code(self) -> u8 {
        match self {
            Outcome::Done => 0,
            Outcome::Taken => 3,
        }
    }
}

/// Ce que toutes les commandes partagent.
pub struct Context {
    /// `--app`, qui l'emporte sur `POMMIER_APP` et le fichier.
    pub app_flag: Option<String>,
    pub json: bool,
    pub quiet: bool,
    pub verbose: bool,
    pub config: Config,
}

impl Context {
    /// L'adaptateur App Store Connect, identifiants résolus.
    pub fn store(&self) -> Result<Asc, Failure> {
        let mut client = Client::new(self.config.credentials()?);
        client.verbose = self.verbose;
        Ok(Asc { client })
    }

    /// Le bundle visé : `--app`, sinon `POMMIER_APP`, sinon le fichier.
    pub fn bundle_id(&self) -> Result<String, Failure> {
        self.app_flag.clone().or(self.config.app().value).ok_or_else(|| {
            Failure::new("No app selected")
                .reason("neither --app, POMMIER_APP nor the config file names a bundle id")
                .hint("pommier config app com.example.App, or pass --app")
                .code("no-app")
        })
    }

    /// Une ligne pour l'humain. Muette en `--json` (stdout appartient alors à
    /// l'objet JSON) et en `--quiet`.
    pub fn say(&self, text: String) {
        if !self.json && !self.quiet {
            println!("{text}");
        }
    }

    /// Une ligne qui compte même en `--quiet` (un résultat, pas un progrès).
    pub fn result(&self, text: String) {
        if !self.json {
            println!("{text}");
        }
    }

    /// Une ligne qui n'apparaît qu'en `--verbose` (sur stderr, pour ne pas
    /// salir `--json`) : le détail que les scripts imprimaient toujours.
    pub fn detail(&self, text: String) {
        if self.verbose {
            eprintln!("{text}");
        }
    }

    pub fn emit(&self, v: &Value) {
        if self.json {
            // `to_string_pretty` ne peut échouer que sur une clé non-chaîne ;
            // un `Value` n'en contient pas.
            println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
        }
    }
}

/// L'échec en JSON — le même contrat pour toutes les commandes :
/// `{"error": {"code", "message", "reason", "hint"}}`.
pub fn failure_json(f: &Failure) -> Value {
    json!({
        "error": {
            "code": f.code.unwrap_or("error"),
            "message": f.what,
            "reason": f.reason,
            "hint": f.hint,
        }
    })
}

/// Le `--platform` de la CLI. Un type à part de `domain::Platform`, pour que
/// le domaine ne dépende pas de `clap` (le centre de l'hexagone ne connaît
/// aucune bibliothèque d'interface).
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum PlatformArg {
    Ios,
    Macos,
    Tvos,
    Visionos,
}

impl From<PlatformArg> for Platform {
    fn from(p: PlatformArg) -> Self {
        match p {
            PlatformArg::Ios => Platform::Ios,
            PlatformArg::Macos => Platform::MacOs,
            PlatformArg::Tvos => Platform::TvOs,
            PlatformArg::Visionos => Platform::VisionOs,
        }
    }
}
