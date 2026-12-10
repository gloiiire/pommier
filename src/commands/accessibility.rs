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
    use std::cell::RefCell;

    use super::*;
    use crate::config::{Config, File};
    use crate::domain::port::Declaration;
    use crate::domain::showcase::{
        ExistingPlacement, Image, ImageId, LibraryId, Placement, PlacementId, Reservation, UploadOperation,
    };
    use crate::domain::{App, AppId, Error, Localizations, Platform, Version, VersionId};

    /// Un faux qui rend une adresse, un code HTTP et des déclarations, et
    /// note chaque écriture.
    struct Fake {
        url: Option<&'static str>,
        probe: u16,
        declarations: Vec<Declaration>,
        writes: RefCell<Vec<String>>,
    }

    fn unused<T>() -> Result<T, Error> {
        Err(Error::UnreadableResponse { path: "fake".into(), cause: "unused".into() })
    }

    impl AppStore for Fake {
        fn apps(&self) -> Result<Vec<App>, Error> {
            unused()
        }
        fn app(&self, b: &str) -> Result<App, Error> {
            Ok(App { id: AppId("app".into()), name: "T".into(), bundle_id: b.into(), primary_locale: None })
        }
        fn versions(&self, _: &App) -> Result<Vec<Version>, Error> {
            unused()
        }
        fn localizations(&self, _: &VersionId) -> Result<Localizations, Error> {
            unused()
        }
        fn library(&self, _: &App) -> Result<LibraryId, Error> {
            unused()
        }
        fn images(&self, _: &LibraryId) -> Result<Vec<Image>, Error> {
            unused()
        }
        fn image(&self, _: &ImageId) -> Result<Image, Error> {
            unused()
        }
        fn reserve(&self, _: &LibraryId, _: &str, _: usize) -> Result<Reservation, Error> {
            unused()
        }
        fn upload(&self, _: &UploadOperation, _: &[u8]) -> Result<(), Error> {
            unused()
        }
        fn commit(&self, _: &ImageId) -> Result<(), Error> {
            unused()
        }
        fn place(&self, _: &Placement) -> Result<(), Error> {
            unused()
        }
        fn placements(&self, _: &ImageId) -> Result<Vec<ExistingPlacement>, Error> {
            unused()
        }
        fn remove_placement(&self, _: &PlacementId) -> Result<(), Error> {
            unused()
        }
        fn submit(&self, _: &App, _: Platform, _: &[ImageId]) -> Result<String, Error> {
            unused()
        }
    }

    impl Accessibility for Fake {
        fn accessibility_url(&self, _: &App) -> Result<Option<String>, Error> {
            Ok(self.url.map(str::to_owned))
        }
        fn set_accessibility_url(&self, _: &App, url: &str) -> Result<(), Error> {
            self.writes.borrow_mut().push(format!("url {url}"));
            Ok(())
        }
        fn probe(&self, _: &str) -> Result<u16, Error> {
            self.writes.borrow_mut().push("probe".into());
            Ok(self.probe)
        }
        fn declarations(&self, _: &App) -> Result<Vec<Declaration>, Error> {
            Ok(self.declarations.clone())
        }
        fn publish_declaration(&self, id: &str, flags: &BTreeMap<String, bool>) -> Result<(), Error> {
            let on: Vec<&str> = flags.iter().filter(|(_, v)| **v).map(|(k, _)| k.as_str()).collect();
            self.writes.borrow_mut().push(format!("publish {id} {}", on.join(",")));
            Ok(())
        }
    }

    fn declaration(id: &str, family: &str, flags: &[(&str, bool)]) -> Declaration {
        Declaration {
            id: id.into(),
            device_family: family.into(),
            state: "PUBLISHED".into(),
            flags: flags.iter().map(|(k, v)| ((*k).to_string(), *v)).collect(),
            others: BTreeMap::new(),
        }
    }

    /// Le cas réel d'ONT, 10 décembre 2026 : trois cases sur iPhone, deux sur
    /// Mac, qui n'offre pas *Larger Text*.
    fn ont() -> Fake {
        Fake {
            url: Some("https://ontbible.com/fr/accessibilite"),
            probe: 200,
            declarations: vec![
                declaration(
                    "iphone",
                    "IPHONE",
                    &[("supportsDarkInterface", true), ("supportsLargerText", true), ("supportsVoiceover", false)],
                ),
                declaration("mac", "MAC", &[("supportsDarkInterface", true), ("supportsVoiceover", false)]),
            ],
            writes: RefCell::new(vec![]),
        }
    }

    fn ctx() -> Context {
        Context {
            app_flag: Some("com.example.App".into()),
            json: false,
            quiet: true,
            verbose: false,
            config: Config { dir: std::env::temp_dir(), file: File::default() },
        }
    }

    fn req(url: Option<&str>, supports: &[&str]) -> AccessibilityRequest {
        AccessibilityRequest { url: url.map(str::to_owned), supports: supports.iter().map(|s| s.to_string()).collect() }
    }

    /// **On ne publie pas une adresse qu'on n'a pas su atteindre** : un lien
    /// mort mène exactement les gens qui vérifient si l'app leur est
    /// utilisable — c'est pire qu'un champ vide.
    #[test]
    fn a_dead_url_is_never_published() {
        let mut fake = ont();
        fake.url = None;
        fake.probe = 404;
        let f = run_with(&ctx(), &fake, &req(Some("https://example.com/morte"), &[])).expect_err("adresse morte");
        assert_eq!(f.code, Some("accessibility-incomplete"));
        assert!(!fake.writes.borrow().iter().any(|w| w.starts_with("url ")), "{:?}", fake.writes.borrow());
    }

    #[test]
    fn a_live_url_is_published() {
        let mut fake = ont();
        fake.url = None;
        run_with(&ctx(), &fake, &req(Some("https://example.com/vivante"), &[])).expect("adresse vivante");
        assert!(fake.writes.borrow().contains(&"url https://example.com/vivante".to_string()));
    }

    /// Déjà posée : ni sonde ni écriture.
    #[test]
    fn the_same_url_is_left_alone() {
        let fake = ont();
        run_with(&ctx(), &fake, &req(Some("https://ontbible.com/fr/accessibilite"), &[])).expect("inchangé");
        assert!(fake.writes.borrow().is_empty(), "{:?}", fake.writes.borrow());
    }

    /// Le défaut corrigé le 10 décembre 2026 : sans `--supports`, ne jamais
    /// publier « aucune case tenue ».
    #[test]
    fn without_supports_nothing_is_published() {
        let fake = ont();
        run_with(&ctx(), &fake, &req(None, &[])).expect("lecture seule");
        assert!(!fake.writes.borrow().iter().any(|w| w.starts_with("publish")));
    }

    /// Ce qu'ONT déclare déjà : rien à changer, et l'absence de *Larger Text*
    /// sur Mac n'est pas une faute.
    #[test]
    fn the_current_ont_label_needs_no_write() {
        let fake = ont();
        run_with(&ctx(), &fake, &req(None, &["dark-interface", "larger-text"])).expect("déjà juste");
        assert!(fake.writes.borrow().is_empty(), "{:?}", fake.writes.borrow());
    }

    /// Une case que **aucune** famille ne connaît est une faute de frappe :
    /// elle n'est pas écrite, et la commande le dit en échouant.
    #[test]
    fn a_flag_no_family_knows_is_a_typo() {
        let fake = ont();
        let f = run_with(&ctx(), &fake, &req(None, &["dark-interface", "larger-txt"])).expect_err("faute");
        assert_eq!(f.code, Some("accessibility-incomplete"));
    }

    /// Une case retirée est **dé-déclarée** : on ne déclare que ce qu'on tient.
    #[test]
    fn a_flag_no_longer_held_is_withdrawn() {
        let fake = ont();
        run_with(&ctx(), &fake, &req(None, &["dark-interface"])).expect("retrait");
        assert!(fake.writes.borrow().contains(&"publish iphone supportsDarkInterface".to_string()));
    }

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
