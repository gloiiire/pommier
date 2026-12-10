//! `pommier accessibility` — l'étiquette d'accessibilité et son adresse.
//! Port de `accessibilite.py`.
//!
//! Depuis le 5 octobre 2026, une fiche porte une *Accessibility Nutrition
//! Label* : neuf cases. Sa barre n'est pas « l'app en a un peu » — « users
//! must be able to complete ALL of the app's primary tasks with that
//! feature ». Déclarer une case qu'on ne tient pas trompe exactement les gens
//! qui en dépendent.
//!
//! ## On ne devine pas un nom de champ
//!
//! Les noms des neuf attributs ne sont documentés nulle part. Un nom deviné
//! est pire qu'un nom absent : la requête passe, l'attribut inconnu est
//! ignoré en silence, et l'on croit avoir déclaré. On lit donc ce qu'Apple
//! rend, et l'on n'écrit que ce qu'on y reconnaît.

use std::collections::BTreeMap;

use serde_json::json;

use super::{Context, Outcome};
use crate::domain::port::{Accessibility, AppStore};
use crate::ui::{Failure, Icon, line, sub_line};

pub struct AccessibilityRequest {
    pub url: Option<String>,
    /// Les cases tenues, en mots : `dark-interface`, `larger-text`…
    pub supports: Vec<String>,
}

/// `supportsSufficientContrast` et `sufficient-contrast` → `sufficientcontrast`.
/// On compare des formes réduites, parce qu'on ignore la casse exacte
/// qu'Apple emploie et qu'on refuse de la deviner.
pub fn normalize(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let rest = lower.strip_prefix("supports").unwrap_or(&lower);
    rest.chars().filter(char::is_ascii_alphanumeric).collect()
}

/// Ce qu'on veut, sur les noms qu'Apple a rendus. Rend aussi les cases
/// demandées qui n'y correspondent à rien — à dire, jamais à inventer.
pub fn desired(flags: &BTreeMap<String, bool>, supports: &[String]) -> (BTreeMap<String, bool>, Vec<String>) {
    let wanted: Vec<String> = supports.iter().map(|s| normalize(s)).collect();
    let want = flags.keys().map(|name| (name.clone(), wanted.contains(&normalize(name)))).collect();
    let unknown =
        supports.iter().filter(|s| !flags.keys().any(|name| normalize(name) == normalize(s))).cloned().collect();
    (want, unknown)
}

pub fn run(ctx: &Context, req: AccessibilityRequest) -> Result<Outcome, Failure> {
    let store = ctx.store()?;
    run_with(ctx, &store, &req)
}

fn run_with(
    ctx: &Context,
    store: &(impl AppStore + Accessibility),
    req: &AccessibilityRequest,
) -> Result<Outcome, Failure> {
    let app = store.app(&ctx.bundle_id()?)?;
    let mut problems: Vec<String> = Vec::new();

    // ── L'adresse d'abord, et séparément : elle vit sur l'app, pas sur les
    // déclarations ; l'échec de l'une n'a pas à emporter l'autre.
    let mut url_state = json!(null);
    if let Some(url) = &req.url {
        let current = store.accessibility_url(&app)?;
        if current.as_deref() == Some(url.as_str()) {
            ctx.say(line(Icon::Success, "URL", url, "Already set", None));
            url_state = json!("unchanged");
        } else {
            // **On ne publie pas une adresse qu'on n'a pas su atteindre.** Ce
            // champ s'affiche publiquement : un lien mort y mène exactement
            // les gens qui vérifient si l'app leur est utilisable.
            match store.probe(url) {
                Ok(200) => {
                    store.set_accessibility_url(&app, url)?;
                    ctx.say(line(
                        Icon::Success,
                        "URL",
                        url,
                        "Set",
                        current.as_deref().map(|c| format!("was {c}")).as_deref(),
                    ));
                    url_state = json!("set");
                }
                Ok(code) => {
                    ctx.result(line(
                        Icon::Failure,
                        "URL",
                        url,
                        &format!("Answers {code}"),
                        Some("not set — a dead link is worse than none"),
                    ));
                    problems.push(format!("{url} answers {code}, not 200"));
                    url_state = json!("unreachable");
                }
                Err(e) => {
                    let f = Failure::from(e);
                    ctx.result(line(
                        Icon::Failure,
                        "URL",
                        url,
                        "Unreachable",
                        Some("not set — a dead link is worse than none"),
                    ));
                    problems.push(format!("{url}: {}", f.reason.unwrap_or(f.what)));
                    url_state = json!("unreachable");
                }
            }
        }
    }

    // ── Les déclarations
    let declarations = store.declarations(&app)?;
    if declarations.is_empty() {
        ctx.result(line(Icon::Warning, "Label", "—", "None yet", None));
        ctx.say(sub_line("create", "the first one takes a click: App Store Connect → App Accessibility"));
    }
    let mut report = Vec::new();
    // Les noms que **une** famille au moins connaît. Une case absente d'une
    // famille mais connue d'une autre n'est pas une faute : Apple ne propose
    // pas *Larger Text* sur Mac (mesuré le 10 décembre 2026). Elle n'est une
    // faute de frappe que si aucune famille ne la connaît.
    let known: Vec<String> = declarations.iter().flat_map(|d| d.flags.keys().map(|k| normalize(k))).collect();
    for d in &declarations {
        // **On imprime ce qu'Apple rend, toujours** — même quand rien ne
        // bouge. Cette réponse est la seule source qui porte ces noms ; un
        // diagnostic qui ne parle qu'en cas d'écart se tait quand il a raison.
        ctx.say(line(Icon::Item, "Label", &d.device_family, &d.state, None));
        ctx.say(sub_line("flags", &d.flags.keys().cloned().collect::<Vec<_>>().join(", ")));
        if !d.others.is_empty() {
            let shown: Vec<String> = d.others.iter().map(|(k, v)| format!("{k}={v}")).collect();
            ctx.detail(sub_line("others", &shown.join(", ")));
        }
        // **Sans `--supports`, on ne touche à rien.** Calculer « aucune case
        // tenue » et publier effacerait l'étiquette publique de l'app pour
        // une commande qui ne parlait que de l'adresse.
        if req.supports.is_empty() {
            let on = d.flags.values().filter(|v| **v).count();
            ctx.result(line(
                Icon::Success,
                "Label",
                &d.device_family,
                "Unchanged",
                Some(&format!("{on} of {} declared", d.flags.len())),
            ));
            report.push(json!({ "device_family": d.device_family, "changed": false, "flags": d.flags }));
            continue;
        }
        let (want, unknown) = desired(&d.flags, &req.supports);
        for u in &unknown {
            if known.contains(&normalize(u)) {
                ctx.say(sub_line("absent", &format!("{u} is not offered on {}", d.device_family)));
            } else {
                ctx.result(line(
                    Icon::Warning,
                    "Flag",
                    u,
                    "Not found",
                    Some("no family has a matching name — not set"),
                ));
                problems.push(format!("no declaration has a flag matching {u}"));
            }
        }
        let changed = want != d.flags;
        if changed {
            store.publish_declaration(&d.id, &want)?;
        }
        let on: Vec<&String> = want.iter().filter(|(_, v)| **v).map(|(k, _)| k).collect();
        let status = if changed { "Published" } else { "Already right" };
        ctx.result(line(
            Icon::Success,
            "Label",
            &d.device_family,
            status,
            Some(&format!("{} of {} declared", on.len(), want.len())),
        ));
        report.push(json!({ "device_family": d.device_family, "changed": changed, "flags": want }));
    }

    problems.sort();
    problems.dedup();
    ctx.emit(&json!({ "url": url_state, "declarations": report, "problems": problems }));
    if problems.is_empty() {
        Ok(Outcome::Done)
    } else {
        Err(Failure::new(format!("{} accessibility item(s) not set", problems.len()))
            .reason(problems.join("\n"))
            .code("accessibility-incomplete"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flag_missing_on_one_family_is_not_a_typo() {
        // Le cas réel : Apple ne propose pas Larger Text sur Mac.
        let mac: BTreeMap<String, bool> = [("supportsDarkInterface".to_string(), true)].into();
        let (_, unknown) = desired(&mac, &["larger-text".into()]);
        assert_eq!(unknown, ["larger-text"], "absent du Mac…");
        let known = ["supportsLargerText"].map(normalize);
        assert!(known.contains(&normalize("larger-text")), "…mais connu ailleurs : pas une faute");
    }

    #[test]
    fn names_compare_in_reduced_form() {
        assert_eq!(normalize("supportsSufficientContrast"), "sufficientcontrast");
        assert_eq!(normalize("sufficient-contrast"), "sufficientcontrast");
        assert_eq!(normalize("Dark Interface"), "darkinterface");
    }

    #[test]
    fn only_names_apple_returned_are_written() {
        let flags: BTreeMap<String, bool> =
            [("supportsDarkInterface".to_string(), false), ("supportsVoiceover".to_string(), true)].into();
        let (want, unknown) = desired(&flags, &["dark-interface".into(), "larger-text".into()]);
        assert_eq!(want.get("supportsDarkInterface"), Some(&true));
        // Une case non déclarée est remise à false : on ne déclare que ce
        // qu'on tient.
        assert_eq!(want.get("supportsVoiceover"), Some(&false));
        assert_eq!(want.len(), 2, "aucun nom inventé");
        assert_eq!(unknown, ["larger-text"]);
    }
}
