//! `pommier submit <build>` — soumettre un build à la revue de l'App Store.
//! Port de `soumettre.py`.
//!
//! ```text
//!   1. attendre le build (VALID)
//!   2. la version : reprise, renommée, ou créée — jamais une autre plateforme
//!   3. les captures : aucune → refus, AVANT toute écriture si possible
//!   4. le contact de revue ; les notes, seulement dans un champ vide
//!   5. le build rattaché à la version
//!   6. les nouveautés, seulement dans un champ vide, dès la 2ᵉ version
//!   7. la soumission : ouverte ou reprise, la version déposée, envoyée
//! ```
//!
//! **Ce qu'une main a écrit n'est jamais remplacé.** Les notes de revue de la
//! 1.0 d'ONT répondaient en trois mille caractères aux sept questions de la
//! Guideline 2.1 ; c'est elles qui ont fait approuver l'app.

use std::path::Path;

use serde_json::json;

use super::build::{Wait, wait_for_build};
use super::{Context, Outcome};
use crate::domain::listing::{StoreFile, resolve};
use crate::domain::port::{AppStore, Releases, ReviewContact};
use crate::domain::release::{VersionPlan, is_first_version, plan_version};
use crate::domain::{Error, Platform, VersionId};
use crate::ui::{Failure, Icon, line, sub_line};

pub struct SubmitRequest {
    pub number: String,
    pub file: std::path::PathBuf,
    pub platform: Platform,
    pub wait: Wait,
}

pub fn load_store_file(path: &Path) -> Result<StoreFile, Failure> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| Failure::new(format!("Cannot read {}", path.display())).reason(e.to_string()).code("usage"))?;
    Ok(StoreFile::parse(&text)?)
}

/// Le contact, `$VARIABLES` résolues — **avant** toute requête.
fn contact(file: &StoreFile) -> Result<(ReviewContact, Option<String>), Failure> {
    let review = file.review.as_ref().ok_or_else(|| {
        Failure::new("The store file has no `review` section")
            .reason("Apple refuses a submission without a review contact — « This resource cannot be reviewed »")
            .code("invalid-store-file")
    })?;
    let c = ReviewContact {
        first_name: resolve(&review.contact_first_name)?,
        last_name: resolve(&review.contact_last_name)?,
        email: resolve(&review.contact_email)?,
        phone: resolve(&review.contact_phone)?,
        demo_account_required: review.demo_account_required,
        notes: None,
    };
    Ok((c, review.notes.clone()))
}

pub fn run(ctx: &Context, req: SubmitRequest) -> Result<Outcome, Failure> {
    let file = load_store_file(&req.file)?;
    contact(&file)?;
    let store = ctx.store()?;
    run_with(ctx, &store, &file, &req)
}

fn ensure_screenshots(store: &impl Releases, version: &VersionId, platform: Platform, ctx: &Context) -> Result<(), Failure> {
    // **En cas de panne, on laisse passer.** Une erreur de transport
    // n'apprend rien sur les captures ; refuser sur une non-réponse
    // bloquerait une soumission parfaitement valide.
    match store.screenshot_count(version) {
        None => {
            ctx.say(line(Icon::Warning, "Shots", "unknown", "Not checked", Some("could not ask Apple — going on")));
            Ok(())
        }
        Some(0) => Err(Error::NoScreenshots(platform).into()),
        Some(n) => {
            ctx.say(line(Icon::Success, "Shots", &n.to_string(), "Present", Some(platform.label())));
            Ok(())
        }
    }
}

pub fn run_with(
    ctx: &Context,
    store: &(impl AppStore + Releases),
    file: &StoreFile,
    req: &SubmitRequest,
) -> Result<Outcome, Failure> {
    let (mut review_contact, seed_notes) = contact(file)?;
    let app = store.app(&ctx.bundle_id()?)?;
    let build = wait_for_build(ctx, store, &app, &req.number, req.platform, req.wait)?;

    // Le numéro que porte **le binaire**, et non celui du dépôt : les deux
    // divergent dès qu'une livraison est rejouée sur un commit plus ancien.
    let number = store.build_version_string(&build.id)?;
    let versions = store.versions(&app)?;

    // ── 2-3. La version, et les captures avant toute écriture quand c'est possible
    let version = match plan_version(&versions, req.platform, &number)? {
        VersionPlan::Taken { state } => return Err(Error::VersionTaken { number, state }.into()),
        VersionPlan::Reuse(id) => {
            ensure_screenshots(store, &id, req.platform, ctx)?;
            ctx.say(line(Icon::Success, "Version", &number, "Reused", Some(req.platform.label())));
            id
        }
        VersionPlan::Rename { id, from } => {
            ensure_screenshots(store, &id, req.platform, ctx)?;
            store.rename_version(&id, &number)?;
            ctx.say(line(Icon::Success, "Version", &number, "Renamed", Some(&format!("was {from}"))));
            id
        }
        VersionPlan::Create => {
            // Une version neuve hérite des captures de la précédente : on ne
            // peut les compter qu'après l'avoir créée.
            let id = store.create_version(&app, req.platform, &number)?;
            ctx.say(line(Icon::Success, "Version", &number, "Created", Some(req.platform.label())));
            ensure_screenshots(store, &id, req.platform, ctx)?;
            id
        }
    };
    let first = is_first_version(&versions, req.platform, &version);

    // ── 4. Le contact ; les notes seulement dans un champ vide
    let detail = store.review_detail(&version)?;
    let existing_notes = detail.as_ref().map(|d| d.notes.trim().to_owned()).unwrap_or_default();
    if existing_notes.is_empty() {
        review_contact.notes = seed_notes;
        ctx.say(sub_line("notes", "seeded from the store file (the field was empty)"));
    } else {
        ctx.say(sub_line("notes", &format!("kept — {} characters written by hand", existing_notes.chars().count())));
    }
    store.save_review_detail(&version, detail.as_ref().map(|d| d.id.as_str()), &review_contact)?;
    ctx.say(line(Icon::Success, "Review", "contact", "Saved", None));

    // ── 5. Le build
    store.attach_build(&version, &build.id)?;
    ctx.say(line(Icon::Success, "Build", &req.number, "Attached", Some(&number)));

    // ── 6. Les nouveautés — obligatoires dès la deuxième version, interdites
    // sur la première ; jamais remplacées.
    if !first {
        for loc in store.localized_versions(&version)? {
            if !loc.whats_new.trim().is_empty() {
                ctx.say(sub_line("whatsnew", &format!("{} kept", loc.locale)));
                continue;
            }
            let text = file
                .locales
                .get(loc.locale.code())
                .and_then(|t| t.whats_new_for(&number))
                .ok_or_else(|| Error::WhatsNewMissing { locale: loc.locale.code().to_owned(), version: number.clone() })?;
            store.set_whats_new(&loc.id, text)?;
            ctx.say(sub_line("whatsnew", &format!("{} set", loc.locale)));
        }
    }

    // ── 7. La soumission
    let state = store.submit_version(&app, req.platform, &version)?;
    ctx.result(line(Icon::Success, "Submitted", &number, &state, Some(req.platform.label())));
    ctx.emit(&json!({ "version": number, "version_id": version.0, "build": build.id.0, "state": state, "first_version": first }));
    Ok(Outcome::Done)
}
