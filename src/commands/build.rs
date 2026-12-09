//! `pommier build wait <numéro>` — attendre qu'Apple ait traité un build.
//!
//! Le téléversement ne suffit pas : Apple déchiffre, valide et indexe le
//! binaire. Tant qu'il n'est pas `VALID`, on ne peut ni le rattacher à un
//! groupe de bêta ni le soumettre.
//!
//! **Quatre-vingt-dix minutes par défaut, et non trente.** Le 3 décembre
//! 2026, la première soumission macOS a dépassé trente minutes : une
//! plateforme neuve demande davantage (entitlements, signature, bundle
//! entier), et la file d'Apple varie avec sa charge. Le jeton, lui, se
//! renouvelle avant chaque requête : l'attente peut dépasser ses vingt
//! minutes sans finir en `401`.

use std::thread;
use std::time::Duration;

use serde_json::json;

use super::{Context, Outcome};
use crate::domain::port::{AppStore, Releases};
use crate::domain::release::{Build, Processing};
use crate::domain::{App, Error, Platform};
use crate::ui::{Failure, Icon, line};

const PAUSE: Duration = Duration::from_secs(30);

/// Comment attendre.
#[derive(Debug, Clone, Copy)]
pub struct Wait {
    pub minutes: u64,
    /// **Un build nommé à la main ne s'attend pas.** Il désigne un build
    /// qu'on sait déjà chez Apple ; absent, c'est une faute de frappe, et
    /// attendre trente minutes pour l'apprendre est trente minutes pour rien
    /// (1er décembre 2026 : vingt-trois minutes à répéter « pas encore reçu »).
    pub named: bool,
}

pub fn wait_for_build(
    ctx: &Context,
    store: &impl Releases,
    app: &App,
    number: &str,
    platform: Platform,
    wait: Wait,
) -> Result<Build, Failure> {
    let rounds = if wait.named { 1 } else { (wait.minutes * 2).max(1) };
    for round in 0..rounds {
        match store.build(app, number, platform)? {
            Some(b) if b.processing == Processing::Valid => {
                ctx.say(line(Icon::Success, "Build", number, &b.state, Some(platform.label())));
                return Ok(b);
            }
            Some(b) if b.processing == Processing::Failed => {
                return Err(Error::BuildFailed { number: number.to_owned(), state: b.state }.into());
            }
            Some(b) => {
                ctx.say(line(Icon::Action, "Build", number, &b.state, Some(&format!("{} · waiting", platform.label()))))
            }
            None => ctx.say(line(Icon::Action, "Build", number, "Not received yet", Some(platform.label()))),
        }
        // Pas de pause après le dernier tour : avec un seul tour (build
        // nommé), elle deviendrait la totalité du temps.
        if round + 1 < rounds {
            thread::sleep(PAUSE);
        }
    }
    let waited_minutes = if wait.named { 0 } else { wait.minutes };
    Err(Error::BuildNotFound { number: number.to_owned(), platform, waited_minutes }.into())
}

pub fn run(ctx: &Context, number: &str, platform: Platform, wait: Wait) -> Result<Outcome, Failure> {
    let store = ctx.store()?;
    let app = store.app(&ctx.bundle_id()?)?;
    let build = wait_for_build(ctx, &store, &app, number, platform, wait)?;
    ctx.result(line(Icon::Success, "Build", &build.number, "Ready", Some(&build.id.0)));
    ctx.emit(
        &json!({ "id": build.id.0, "number": build.number, "state": build.state, "platform": platform.apple_code() }),
    );
    Ok(Outcome::Done)
}
