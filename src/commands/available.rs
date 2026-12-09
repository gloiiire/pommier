//! `pommier available <numéro>` — ce numéro public est-il encore libre ?
//!
//! Le port de `version_libre.py`. App Store Connect refuse un téléversement
//! dont le `CFBundleShortVersionString` est celui d'une version **déjà
//! approuvée** — et le refus arrive au bout, après la compilation et la
//! signature. Trois fois en quinze jours (1.0.3, 1.0.4, 1.0.5, août-septembre
//! 2026). On pose la question **avant** de dépenser, à qui connaît la réponse.
//!
//! ## Le contrat de sortie
//!
//! | code | sens |
//! |---|---|
//! | 0 | libre |
//! | 3 | **pris** — une réponse, pas une panne |
//! | 1 | on ne sait pas (réseau, clé…) |
//!
//! `version_libre.py` avertit sans bloquer sur une panne : « une erreur de
//! transport n'apprend rien sur le numéro ». Le code 3, distinct de 1, permet
//! au workflow de garder exactement ce comportement.

use serde_json::json;

use super::versions::version_json;
use super::{Context, Outcome};
use crate::domain::port::AppStore;
use crate::domain::{Platform, taken_by};
use crate::ui::{Failure, Icon, line, sub_line};

/// `1.0`, `1.0.11` — la forme qu'Apple accepte pour un numéro public.
fn is_version_number(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    (1..=3).contains(&parts.len()) && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

pub fn run(ctx: &Context, number: &str, platform: Platform) -> Result<Outcome, Failure> {
    if !is_version_number(number) {
        return Err(Failure::new(format!("`{number}` is not a version number"))
            .reason("App Store version numbers look like 1.0 or 1.0.11")
            .code("invalid-version"));
    }
    let store = ctx.store()?;
    let app = store.app(&ctx.bundle_id()?)?;
    let versions = store.versions(&app)?;

    match taken_by(&versions, platform, number) {
        None => {
            ctx.result(line(Icon::Success, "Version", number, "Available", Some(platform.label())));
            ctx.emit(
                &json!({ "number": number, "platform": platform.apple_code(), "available": true, "taken_by": null }),
            );
            Ok(Outcome::Done)
        }
        Some(v) => {
            ctx.result(line(
                Icon::Failure,
                "Version",
                number,
                "Taken",
                Some(&format!("{} · {}", platform.label(), v.state.0)),
            ));
            ctx.say(sub_line("why", "Apple refuses any new build under an approved number"));
            ctx.say(sub_line("hint", "raise CFBundleShortVersionString before building"));
            ctx.emit(&json!({
                "number": number,
                "platform": platform.apple_code(),
                "available": false,
                "taken_by": version_json(v, None),
            }));
            Ok(Outcome::Taken)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_number_shapes() {
        for good in ["1", "1.0", "1.0.11", "10.20.30"] {
            assert!(is_version_number(good), "{good}");
        }
        for bad in ["", "1.", "v1.0", "1.0.0.0", "1.0-beta"] {
            assert!(!is_version_number(bad), "{bad}");
        }
    }
}
