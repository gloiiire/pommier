//! `pommier listing push` — la fiche App Store depuis un fichier du dépôt.
//! Port de `fiche.py`.
//!
//! | | |
//! |---|---|
//! | description, mots-clés, adresses, texte promotionnel, nouveautés | ✓ par langue nommée |
//! | sous-titre, politique de confidentialité | ✓ sur la fiche d'app modifiable |
//! | droits sur le contenu | ✓ |
//! | captures | ✓ `--screenshots`, jeux remplacés et non empilés |
//! | étiquettes de confidentialité, statut de commerçant (DSA) | ✗ l'API ne les expose pas |
//!
//! **Une fiche qui n'a nulle part où se poser n'est pas une erreur, c'est un
//! état.** Juste après une mise en vente, le numéro du projet est déjà pris :
//! le texte et les captures de version sont sautés, le reste (fiche d'app,
//! droits) continue. Le 8 décembre 2026, la création d'une version existante
//! a tué le job et emporté la vitrine, qui n'en dépendait pas.

use std::path::{Path, PathBuf};

use serde_json::json;

use super::submit::load_store_file;
use super::{Context, Outcome};
use crate::domain::listing::{StoreFile, VersionTexts};
use crate::domain::port::{AppStore, Listing, Releases};
use crate::domain::release::{VersionPlan, is_first_version, plan_version};
use crate::domain::{Locale, Platform, VersionId};
use crate::ui::{Failure, Icon, line, sub_line};

pub struct ListingRequest {
    pub file: PathBuf,
    pub version: String,
    pub platform: Platform,
    pub screenshots: bool,
    /// La langue qui reçoit les captures [défaut : la langue principale].
    pub screenshots_locale: Option<String>,
    /// Tout lire, tout dire, ne rien écrire.
    pub dry_run: bool,
}

/// Un jeu de captures prêt à partir : type d'affichage et fichiers lus.
struct ScreenshotSet {
    display_type: String,
    files: Vec<(String, Vec<u8>)>,
}

/// Les captures de la plateforme, **lues avant toute requête** — un dossier
/// manquant se dit ici, pas après avoir écrit la moitié de la fiche.
fn read_screenshots(file: &StoreFile, base: &Path, platform: Platform) -> Result<Vec<ScreenshotSet>, Failure> {
    let Some(types) = file.screenshots.get(platform.apple_code()) else {
        return Err(Failure::new(format!("The store file has no screenshots for {}", platform.apple_code()))
            .hint(format!(
                "add \"screenshots\": {{ \"{}\": {{ \"<DISPLAY_TYPE>\": \"<dir>\" }} }}",
                platform.apple_code()
            ))
            .code("invalid-store-file"));
    };
    let mut sets = Vec::new();
    for (display_type, dir) in types {
        let dir = base.join(dir);
        let mut pngs: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map_err(|e| Failure::new(format!("Cannot read {}", dir.display())).reason(e.to_string()).code("usage"))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("png")))
            .collect();
        // Triés par nom : l'ordre des captures sur la fiche est celui-là.
        pngs.sort();
        if pngs.is_empty() {
            return Err(Failure::new(format!("No PNG in {}", dir.display())).code("usage"));
        }
        let mut files = Vec::new();
        for p in pngs {
            let bytes = std::fs::read(&p)
                .map_err(|e| Failure::new(format!("Cannot read {}", p.display())).reason(e.to_string()))?;
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("screenshot.png").to_owned();
            files.push((name, bytes));
        }
        sets.push(ScreenshotSet { display_type: display_type.clone(), files });
    }
    Ok(sets)
}

pub fn run(ctx: &Context, req: ListingRequest) -> Result<Outcome, Failure> {
    let file = load_store_file(&req.file)?;
    let base = req.file.parent().map(Path::to_path_buf).unwrap_or_default();
    let shots = if req.screenshots { read_screenshots(&file, &base, req.platform)? } else { Vec::new() };
    let store = ctx.store()?;
    run_with(ctx, &store, &file, &req, shots)
}

fn run_with(
    ctx: &Context,
    store: &(impl AppStore + Releases + Listing),
    file: &StoreFile,
    req: &ListingRequest,
    shots: Vec<ScreenshotSet>,
) -> Result<Outcome, Failure> {
    let app = store.app(&ctx.bundle_id()?)?;
    let versions = store.versions(&app)?;
    let locales: Vec<(Locale, &crate::domain::listing::LocaleText)> =
        file.locales.iter().map(|(code, t)| Ok((code.parse()?, t))).collect::<Result<_, crate::domain::Error>>()?;

    if req.dry_run {
        return dry_run(ctx, store, file, req, &versions, &locales, &shots);
    }

    // ── La version
    let version: Option<VersionId> = match plan_version(&versions, req.platform, &req.version)? {
        VersionPlan::Reuse(id) => {
            ctx.say(line(Icon::Success, "Version", &req.version, "Reused", Some(req.platform.label())));
            Some(id)
        }
        VersionPlan::Rename { id, from } => {
            store.rename_version(&id, &req.version)?;
            ctx.say(line(Icon::Success, "Version", &req.version, "Renamed", Some(&format!("was {from}"))));
            Some(id)
        }
        VersionPlan::Create => {
            let id = store.create_version(&app, req.platform, &req.version)?;
            ctx.say(line(Icon::Success, "Version", &req.version, "Created", Some(req.platform.label())));
            Some(id)
        }
        VersionPlan::Taken { state } => {
            ctx.result(line(
                Icon::Warning,
                "Version",
                &req.version,
                &state,
                Some("not editable — version texts skipped"),
            ));
            ctx.say(sub_line("next", "raise the version number to open the next one"));
            None
        }
    };

    // ── Les textes de la version, langue par langue
    let mut written = Vec::new();
    if let Some(v) = &version {
        let first = is_first_version(&versions, req.platform, v);
        for (locale, text) in &locales {
            let whats_new = if first { None } else { text.whats_new_for(&req.version).map(str::to_owned) };
            store.write_version_texts(v, locale, &VersionTexts::from_locale(text, whats_new))?;
            ctx.say(line(Icon::Success, "Texts", locale.code(), "Set", Some(&req.version)));
            written.push(locale.code().to_owned());
        }
    }

    // ── La fiche d'app : sous-titre et confidentialité
    let mut app_info = Vec::new();
    for (locale, text) in &locales {
        if text.subtitle.is_none() && text.privacy_policy_url.is_none() {
            continue;
        }
        if store.write_app_info(&app, locale, text.subtitle.as_deref(), text.privacy_policy_url.as_deref())? {
            ctx.say(line(Icon::Success, "App info", locale.code(), "Set", Some("subtitle, privacy policy")));
            app_info.push(locale.code().to_owned());
        } else {
            ctx.say(line(Icon::Warning, "App info", locale.code(), "Skipped", Some("no editable app info")));
            break;
        }
    }

    if let Some(rights) = &file.content_rights {
        store.set_content_rights(&app, rights)?;
        ctx.say(line(Icon::Success, "Rights", rights, "Declared", None));
    }
    if let Some(category) = &file.category {
        let done = store.set_category(&app, category)?;
        ctx.say(line(
            if done { Icon::Success } else { Icon::Warning },
            "Category",
            category,
            if done { "Set" } else { "Skipped" },
            None,
        ));
    }
    if let Some(answers) = &file.age_rating {
        let done = store.set_age_rating(&app, answers)?;
        let detail = format!("{} answers", answers.len());
        ctx.say(line(
            if done { Icon::Success } else { Icon::Warning },
            "Age",
            "rating",
            if done { "Set" } else { "Skipped" },
            Some(&detail),
        ));
    }
    if let Some(price) = &file.price {
        store.set_free(&app, &price.base_territory)?;
        ctx.say(line(Icon::Success, "Price", "free", "Set", Some(&price.base_territory)));
    }

    // ── Les captures, sur une langue **nommée**
    let mut uploaded = 0;
    if !shots.is_empty() {
        match &version {
            None => ctx.say(line(Icon::Warning, "Shots", "—", "Skipped", Some("no editable version"))),
            Some(v) => {
                let wanted: Locale = match &req.screenshots_locale {
                    Some(code) => code.parse()?,
                    None => app.primary_locale.clone().ok_or_else(|| {
                        Failure::new("No locale for the screenshots")
                            .hint("pass --screenshots-locale fr-FR")
                            .code("usage")
                    })?,
                };
                let localization = store.localizations(v)?.by_code(&wanted)?.id.clone();
                for set in &shots {
                    let n = store.replace_screenshots(&localization, &set.display_type, &set.files)?;
                    ctx.say(line(
                        Icon::Success,
                        "Shots",
                        &set.display_type,
                        "Replaced",
                        Some(&format!("{n} on {wanted}")),
                    ));
                    uploaded += n;
                }
            }
        }
    }

    ctx.say(String::new());
    ctx.say(" Still by hand — the API does not expose them:".into());
    ctx.say(sub_line("privacy", "App Privacy labels (Trust & Safety → App Privacy)"));
    ctx.say(sub_line("trader", "Trader status (Business → Trader Status)"));
    ctx.emit(&json!({
        "version": version.as_ref().map(|_| &req.version),
        "texts": written,
        "app_info": app_info,
        "content_rights": file.content_rights,
        "screenshots": uploaded,
    }));
    Ok(Outcome::Done)
}

/// `--dry-run` : la version visée, les langues, ce qui serait écrit.
fn dry_run(
    ctx: &Context,
    store: &(impl AppStore + Releases + Listing),
    file: &StoreFile,
    req: &ListingRequest,
    versions: &[crate::domain::Version],
    locales: &[(Locale, &crate::domain::listing::LocaleText)],
    shots: &[ScreenshotSet],
) -> Result<Outcome, Failure> {
    let would = |what: &str, detail: &str| ctx.result(line(Icon::Action, "Would", what, "→", Some(detail)));
    let mut taken = false;
    let target = match plan_version(versions, req.platform, &req.version)? {
        VersionPlan::Reuse(id) => {
            ctx.result(line(Icon::Success, "Version", &req.version, "Reused", Some(req.platform.label())));
            Some(id)
        }
        VersionPlan::Rename { id, from } => {
            would("rename", &format!("version {from} → {}", req.version));
            Some(id)
        }
        VersionPlan::Create => {
            would("create", &format!("version {}", req.version));
            None
        }
        VersionPlan::Taken { state } => {
            ctx.result(line(
                Icon::Warning,
                "Version",
                &req.version,
                &state,
                Some("not editable — version texts skipped"),
            ));
            taken = true;
            None
        }
    };
    let existing: Vec<String> = match &target {
        Some(v) => store.localizations(v)?.codes().iter().map(|l| l.code().to_owned()).collect(),
        None => Vec::new(),
    };
    for (locale, text) in locales {
        // La version prise : seuls les champs de la fiche d'app partent.
        if taken {
            let app_level: Vec<&str> =
                [("subtitle", text.subtitle.is_some()), ("privacy URL", text.privacy_policy_url.is_some())]
                    .iter()
                    .filter(|(_, present)| *present)
                    .map(|(n, _)| *n)
                    .collect();
            if !app_level.is_empty() {
                would("update", &format!("{} app info: {}", locale.code(), app_level.join(", ")));
            }
            continue;
        }
        let how = if existing.iter().any(|c| c == locale.code()) { "update" } else { "create" };
        let fields = [
            ("description", text.description.is_some()),
            ("keywords", text.keywords.is_some()),
            ("promotional text", text.promotional_text.is_some()),
            ("support URL", text.support_url.is_some()),
            ("marketing URL", text.marketing_url.is_some()),
            ("what's new", text.whats_new_for(&req.version).is_some()),
            ("subtitle", text.subtitle.is_some()),
            ("privacy URL", text.privacy_policy_url.is_some()),
        ];
        let named: Vec<&str> = fields.iter().filter(|(_, present)| *present).map(|(n, _)| *n).collect();
        would(
            how,
            &format!("{} texts: {}", locale.code(), if named.is_empty() { "none".into() } else { named.join(", ") }),
        );
    }
    if let Some(r) = &file.content_rights {
        would("declare", &format!("content rights {r}"));
    }
    if let Some(c) = &file.category {
        would("set", &format!("category {c}"));
    }
    if let Some(a) = &file.age_rating {
        would("set", &format!("age rating ({} answers)", a.len()));
    }
    if let Some(p) = &file.price {
        would("set", &format!("free price, base territory {}", p.base_territory));
    }
    for set in shots.iter().filter(|_| !taken) {
        would("replace", &format!("{}: {} screenshot(s)", set.display_type, set.files.len()));
    }
    ctx.say("\n dry run — nothing was changed".into());
    ctx.emit(&json!({ "dry_run": true, "version": req.version, "locales": locales.iter().map(|(l, _)| l.code()).collect::<Vec<_>>() }));
    Ok(Outcome::Done)
}
