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
use crate::domain::showcase::{ImageFamily, ImageId};
use crate::domain::{Error, Platform, VersionId};
use crate::ui::{Failure, Icon, line, sub_line};

pub struct SubmitRequest {
    pub number: String,
    pub file: std::path::PathBuf,
    pub platform: Platform,
    pub wait: Wait,
    /// Les images de l'Asset Library à joindre, **par nom de fichier**.
    pub assets: Vec<String>,
    /// Tout lire, tout dire, ne rien écrire.
    pub dry_run: bool,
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

/// Les images nommées, choisies dans la bibliothèque — **lu avant toute
/// écriture**.
///
/// Joindre « tout ce qui est prêt » serait faux : la bibliothèque réelle
/// d'ONT porte douze `01.png`…`04.png` en `PREPARE_FOR_SUBMISSION`, des lots
/// orphelins qui ne sont pas la vitrine (mesuré par `submit --dry-run`, le
/// 10 décembre 2026). On nomme les images qui partent, comme on nomme les
/// langues. L'état de chacune est écrit, jointe ou non.
fn select_assets(
    ctx: &Context,
    store: &impl AppStore,
    app: &crate::domain::App,
    names: &[String],
) -> Result<Vec<ImageId>, Failure> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let present = store.images(&store.library(app)?)?;
    let mut chosen = Vec::new();
    for name in names {
        let best = present
            .iter()
            .filter(|i| &i.file_name == name)
            .filter_map(|i| i.state.family().reuse_rank().map(|r| (r, i)))
            .min_by_key(|(r, _)| *r)
            .map(|(_, i)| i)
            .ok_or_else(|| {
                Failure::new(format!("No usable image named {name} in the Asset Library"))
                    .reason("absent, or only rejected or archived copies")
                    .hint(format!("pommier assets push --extra {name}"))
                    .code("asset-missing")
            })?;
        if best.state.family() == ImageFamily::Ready {
            ctx.say(line(Icon::Item, "Image", name, "Joins", Some(&best.state.0)));
            chosen.push(best.id.clone());
        } else {
            ctx.say(line(Icon::Success, "Image", name, "Already reviewed", Some(&best.state.0)));
        }
    }
    Ok(chosen)
}

pub fn run(ctx: &Context, req: SubmitRequest) -> Result<Outcome, Failure> {
    let file = load_store_file(&req.file)?;
    contact(&file)?;
    let store = ctx.store()?;
    run_with(ctx, &store, &file, &req)
}

fn ensure_screenshots(
    store: &impl Releases,
    version: &VersionId,
    platform: Platform,
    ctx: &Context,
) -> Result<(), Failure> {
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
    let images = select_assets(ctx, store, &app, &req.assets)?;
    if req.dry_run {
        return dry_run(ctx, store, file, req, &number, &versions, images.len());
    }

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
            let text = file.locales.get(loc.locale.code()).and_then(|t| t.whats_new_for(&number)).ok_or_else(|| {
                Error::WhatsNewMissing { locale: loc.locale.code().to_owned(), version: number.clone() }
            })?;
            store.set_whats_new(&loc.id, text)?;
            ctx.say(sub_line("whatsnew", &format!("{} set", loc.locale)));
        }
    }

    // ── 7. La soumission — la vitrine (choisie plus haut) part avec la version
    let state = store.submit_version(&app, req.platform, &version, &images)?;
    ctx.result(line(Icon::Success, "Submitted", &number, &state, Some(req.platform.label())));
    let joined: Vec<&str> = images.iter().map(|i| i.0.as_str()).collect();
    ctx.emit(&json!({ "version": number, "version_id": version.0, "build": build.id.0, "state": state, "first_version": first, "images": joined }));
    Ok(Outcome::Done)
}

/// `--dry-run` : les mêmes lectures, et ce qui **serait** écrit.
fn dry_run(
    ctx: &Context,
    store: &(impl AppStore + Releases),
    file: &StoreFile,
    req: &SubmitRequest,
    number: &str,
    versions: &[crate::domain::Version],
    images: usize,
) -> Result<Outcome, Failure> {
    let would = |what: &str, detail: &str| ctx.result(line(Icon::Action, "Would", what, "→", Some(detail)));
    let existing = match plan_version(versions, req.platform, number)? {
        VersionPlan::Taken { state } => return Err(Error::VersionTaken { number: number.to_owned(), state }.into()),
        VersionPlan::Create => {
            would("create", &format!("version {number} ({})", req.platform.label()));
            None
        }
        VersionPlan::Reuse(id) => {
            ctx.result(line(Icon::Success, "Version", number, "Reused", Some(req.platform.label())));
            Some(id)
        }
        VersionPlan::Rename { id, from } => {
            would("rename", &format!("version {from} → {number}"));
            Some(id)
        }
    };
    let mut plan = json!({ "version": number, "create": existing.is_none() });
    if let Some(v) = &existing {
        let shots = store.screenshot_count(v);
        match shots {
            Some(0) => return Err(Error::NoScreenshots(req.platform).into()),
            Some(n) => ctx.result(line(Icon::Success, "Shots", &n.to_string(), "Present", None)),
            None => ctx.result(line(Icon::Warning, "Shots", "unknown", "Not checked", None)),
        }
        let notes = store.review_detail(v)?.map(|d| d.notes.trim().chars().count()).unwrap_or(0);
        if notes > 0 {
            ctx.result(line(Icon::Success, "Notes", &format!("{notes} chars"), "Kept", Some("written by hand")));
        } else {
            would("seed", "review notes from the store file");
        }
        let first = is_first_version(versions, req.platform, v);
        let mut whats_new = Vec::new();
        if !first {
            for loc in store.localized_versions(v)? {
                let code = loc.locale.code().to_owned();
                if !loc.whats_new.trim().is_empty() {
                    ctx.result(line(Icon::Success, "What's new", &code, "Kept", None));
                    whats_new.push(json!({ "locale": code, "action": "keep" }));
                } else if file.locales.get(&code).and_then(|t| t.whats_new_for(number)).is_some() {
                    would("set", &format!("what's new in {code}"));
                    whats_new.push(json!({ "locale": code, "action": "set" }));
                } else {
                    return Err(Error::WhatsNewMissing { locale: code, version: number.to_owned() }.into());
                }
            }
        }
        plan = json!({ "version": number, "create": false, "screenshots": shots, "notes_chars": notes, "whats_new": whats_new });
    }
    if images > 0 {
        would("join", &format!("{images} Asset Library image(s)"));
    }
    would("attach", &format!("build {} and submit for review", req.number));
    ctx.say("\n dry run — nothing was changed".into());
    ctx.emit(&json!({ "dry_run": true, "plan": plan }));
    Ok(Outcome::Done)
}

#[cfg(test)]
mod tests {
    //! `submit` contre un faux App Store qui journalise chaque écriture.
    //! Ce que ces épreuves gardent : les refus avant toute écriture, et ce
    //! qu'une main a écrit qui n'est jamais remplacé.

    use std::cell::RefCell;

    use super::*;
    use crate::commands::build::Wait;
    use crate::config::{Config, File};
    use crate::domain::port::{LocalizedVersion, ReviewDetail};
    use crate::domain::release::{BetaGroup, BetaGroupId, Build, BuildId, Processing};
    use crate::domain::showcase::{Image, ImageId, ImageState, LibraryId, Placement, Reservation, UploadOperation};
    use crate::domain::{App, AppId, Locale, LocalizationId, Localizations, Version, VersionState};

    struct Fake {
        versions: Vec<Version>,
        screenshots: Option<usize>,
        notes: String,
        whats_new: Vec<(&'static str, &'static str)>,
        images: Vec<Image>,
        writes: RefCell<Vec<String>>,
    }

    impl Fake {
        fn new() -> Self {
            Fake {
                versions: vec![
                    version("v1", "1.0.9", "READY_FOR_SALE"),
                    version("v2", "1.0.10", "PREPARE_FOR_SUBMISSION"),
                ],
                screenshots: Some(8),
                notes: String::new(),
                whats_new: vec![("en-US", ""), ("fr-FR", "")],
                images: vec![],
                writes: RefCell::new(vec![]),
            }
        }
        fn log(&self, w: impl Into<String>) {
            self.writes.borrow_mut().push(w.into());
        }
        fn writes(&self) -> Vec<String> {
            self.writes.borrow().clone()
        }
    }

    fn version(id: &str, number: &str, state: &str) -> Version {
        Version {
            id: VersionId(id.into()),
            number: number.into(),
            platform: Some(Platform::Ios),
            state: VersionState(state.into()),
            created: String::new(),
        }
    }

    fn unused<T>() -> Result<T, Error> {
        Err(Error::UnreadableResponse { path: "fake".into(), cause: "not used by these tests".into() })
    }

    impl AppStore for Fake {
        fn apps(&self) -> Result<Vec<App>, Error> {
            unused()
        }
        fn app(&self, bundle_id: &str) -> Result<App, Error> {
            Ok(App {
                id: AppId("app".into()),
                name: "T".into(),
                bundle_id: bundle_id.into(),
                primary_locale: "fr-FR".parse().ok(),
            })
        }
        fn versions(&self, _: &App) -> Result<Vec<Version>, Error> {
            Ok(self.versions.clone())
        }
        fn localizations(&self, _: &VersionId) -> Result<Localizations, Error> {
            unused()
        }
        fn library(&self, _: &App) -> Result<LibraryId, Error> {
            Ok(LibraryId("lib".into()))
        }
        fn images(&self, _: &LibraryId) -> Result<Vec<Image>, Error> {
            Ok(self.images.clone())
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
        fn placements(&self, _: &ImageId) -> Result<Vec<crate::domain::showcase::ExistingPlacement>, Error> {
            unused()
        }
        fn remove_placement(&self, _: &crate::domain::showcase::PlacementId) -> Result<(), Error> {
            unused()
        }
        fn submit(&self, _: &App, _: Platform, _: &[ImageId]) -> Result<String, Error> {
            unused()
        }
    }

    impl Releases for Fake {
        fn build(&self, _: &App, number: &str, _: Platform) -> Result<Option<Build>, Error> {
            Ok(Some(Build {
                id: BuildId("b".into()),
                number: number.into(),
                state: "VALID".into(),
                processing: Processing::Valid,
            }))
        }
        fn build_version_string(&self, _: &BuildId) -> Result<String, Error> {
            Ok("1.0.10".into())
        }
        fn beta_groups(&self, _: &App) -> Result<Vec<BetaGroup>, Error> {
            unused()
        }
        fn set_beta_notes(&self, _: &BuildId, _: &Locale, _: &str) -> Result<usize, Error> {
            unused()
        }
        fn add_to_beta_group(&self, _: &BetaGroupId, _: &BuildId) -> Result<(), Error> {
            unused()
        }
        fn beta_review_state(&self, _: &BuildId) -> Result<Option<String>, Error> {
            unused()
        }
        fn request_beta_review(&self, _: &BuildId) -> Result<Option<String>, Error> {
            unused()
        }
        fn create_version(&self, _: &App, _: Platform, number: &str) -> Result<VersionId, Error> {
            self.log(format!("create {number}"));
            Ok(VersionId("new".into()))
        }
        fn rename_version(&self, v: &VersionId, number: &str) -> Result<(), Error> {
            self.log(format!("rename {} {number}", v.0));
            Ok(())
        }
        fn review_detail(&self, _: &VersionId) -> Result<Option<ReviewDetail>, Error> {
            Ok(Some(ReviewDetail { id: "rd".into(), notes: self.notes.clone() }))
        }
        fn save_review_detail(&self, _: &VersionId, _: Option<&str>, c: &ReviewContact) -> Result<(), Error> {
            self.log(format!("review notes={}", c.notes.as_deref().unwrap_or("<kept>")));
            Ok(())
        }
        fn attach_build(&self, v: &VersionId, b: &BuildId) -> Result<(), Error> {
            self.log(format!("attach {} {}", b.0, v.0));
            Ok(())
        }
        fn localized_versions(&self, _: &VersionId) -> Result<Vec<LocalizedVersion>, Error> {
            self.whats_new
                .iter()
                .map(|(code, text)| {
                    Ok(LocalizedVersion {
                        id: LocalizationId(format!("loc-{code}")),
                        locale: code.parse()?,
                        whats_new: (*text).into(),
                    })
                })
                .collect()
        }
        fn set_whats_new(&self, l: &LocalizationId, text: &str) -> Result<(), Error> {
            self.log(format!("whatsnew {} {text}", l.0));
            Ok(())
        }
        fn screenshot_count(&self, _: &VersionId) -> Option<usize> {
            self.screenshots
        }
        fn submit_version(&self, _: &App, _: Platform, v: &VersionId, images: &[ImageId]) -> Result<String, Error> {
            self.log(format!("submit {} images={}", v.0, images.len()));
            Ok("WAITING_FOR_REVIEW".into())
        }
    }

    fn file() -> StoreFile {
        StoreFile::parse(
            r#"{
              "locales": {
                "fr-FR": { "whats_new": { "1.0.10": "Nouveau" } },
                "en-US": { "whats_new": { "default": "New" } }
              },
              "review": {
                "contact_first_name": "A", "contact_last_name": "B",
                "contact_email": "a@example.com", "contact_phone": "+33 6 00 00 00 00",
                "notes": "Notes semées"
              }
            }"#,
        )
        .expect("fichier de test valide")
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

    fn request() -> SubmitRequest {
        SubmitRequest {
            number: "261210.0900".into(),
            file: "store.json".into(),
            platform: Platform::Ios,
            wait: Wait { minutes: 1, named: true },
            assets: vec![],
            dry_run: false,
        }
    }

    #[test]
    fn a_full_submission_in_order() {
        let fake = Fake::new();
        run_with(&ctx(), &fake, &file(), &request()).expect("soumission");
        assert_eq!(
            fake.writes(),
            [
                "review notes=Notes semées",
                "attach b v2",
                "whatsnew loc-en-US New",
                "whatsnew loc-fr-FR Nouveau",
                "submit v2 images=0",
            ]
        );
    }

    #[test]
    fn hand_written_notes_and_whats_new_are_never_replaced() {
        let mut fake = Fake::new();
        fake.notes = "Trois mille caractères écrits à la main".into();
        fake.whats_new = vec![("fr-FR", "Écrit à la main"), ("en-US", "")];
        run_with(&ctx(), &fake, &file(), &request()).expect("soumission");
        let w = fake.writes();
        assert!(w.contains(&"review notes=<kept>".to_string()));
        assert!(!w.iter().any(|x| x.starts_with("whatsnew loc-fr-FR")));
        assert!(w.contains(&"whatsnew loc-en-US New".to_string()));
    }

    #[test]
    fn no_screenshots_refuses_before_any_write() {
        let mut fake = Fake::new();
        fake.screenshots = Some(0);
        let f = run_with(&ctx(), &fake, &file(), &request()).expect_err("aucune capture");
        assert_eq!(f.code, Some("no-screenshots"));
        assert!(fake.writes().is_empty(), "{:?}", fake.writes());
    }

    #[test]
    fn unknown_screenshot_count_lets_it_through() {
        let mut fake = Fake::new();
        fake.screenshots = None;
        run_with(&ctx(), &fake, &file(), &request()).expect("une non-réponse ne bloque pas");
    }

    #[test]
    fn a_released_number_is_refused_before_any_write() {
        let mut fake = Fake::new();
        fake.versions = vec![version("v1", "1.0.10", "READY_FOR_SALE")];
        let f = run_with(&ctx(), &fake, &file(), &request()).expect_err("numéro pris");
        assert_eq!(f.code, Some("version-taken"));
        assert!(fake.writes().is_empty());
    }

    #[test]
    fn a_draft_with_another_number_is_renamed_not_duplicated() {
        let mut fake = Fake::new();
        fake.versions = vec![version("v1", "1.0.9", "READY_FOR_SALE"), version("d", "1.0.8", "PREPARE_FOR_SUBMISSION")];
        run_with(&ctx(), &fake, &file(), &request()).expect("soumission");
        assert_eq!(fake.writes()[0], "rename d 1.0.10");
        assert!(!fake.writes().iter().any(|w| w.starts_with("create")));
    }

    #[test]
    fn a_missing_whats_new_names_the_locale() {
        let mut fake = Fake::new();
        fake.whats_new = vec![("he", "")];
        let f = run_with(&ctx(), &fake, &file(), &request()).expect_err("pas de texte pour he");
        assert_eq!(f.code, Some("whats-new-missing"));
        assert!(f.what.contains("he"));
    }

    #[test]
    fn the_first_version_gets_no_whats_new() {
        let mut fake = Fake::new();
        fake.versions = vec![];
        run_with(&ctx(), &fake, &file(), &request()).expect("première version");
        let w = fake.writes();
        assert_eq!(w[0], "create 1.0.10");
        assert!(!w.iter().any(|x| x.starts_with("whatsnew")));
    }

    #[test]
    fn assets_join_only_ready_images() {
        let mut fake = Fake::new();
        let image = |id: &str, state: &str| Image {
            id: ImageId(id.into()),
            file_name: format!("{id}.png"),
            state: ImageState(state.into()),
        };
        fake.images = vec![
            image("a", "PREPARE_FOR_SUBMISSION"),
            image("b", "READY_FOR_REVIEW"),
            image("c", "APPROVED"),
            image("orphan", "PREPARE_FOR_SUBMISSION"),
        ];
        let mut req = request();
        req.assets = vec!["a.png".into(), "b.png".into(), "c.png".into()];
        run_with(&ctx(), &fake, &file(), &req).expect("soumission");
        // a et b sont prêtes ; c est déjà revue ; l'orpheline, non nommée, reste.
        assert!(fake.writes().contains(&"submit v2 images=2".to_string()), "{:?}", fake.writes());
    }

    #[test]
    fn a_named_asset_that_does_not_exist_fails_before_any_write() {
        let fake = Fake::new();
        let mut req = request();
        req.assets = vec!["absent.png".into()];
        let f = run_with(&ctx(), &fake, &file(), &req).expect_err("image absente");
        assert_eq!(f.code, Some("asset-missing"));
        assert!(fake.writes().is_empty());
    }

    #[test]
    fn dry_run_writes_nothing() {
        let fake = Fake::new();
        let mut req = request();
        req.dry_run = true;
        run_with(&ctx(), &fake, &file(), &req).expect("dry run");
        assert!(fake.writes().is_empty(), "{:?}", fake.writes());
    }

    #[test]
    fn a_missing_contact_secret_fails_before_apple() {
        let f = StoreFile::parse(
            r#"{ "review": { "contact_first_name": "A", "contact_last_name": "B",
                 "contact_email": "$POMMIER_TEST_SURELY_UNSET", "contact_phone": "+33" } }"#,
        )
        .expect("fichier");
        let fake = Fake::new();
        let err = run_with(&ctx(), &fake, &f, &request()).expect_err("secret absent");
        assert_eq!(err.code, Some("missing-env"));
        assert!(fake.writes().is_empty());
    }
}
