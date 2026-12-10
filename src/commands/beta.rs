//! `pommier beta <build>` — livrer un build au groupe de bêta, et le
//! soumettre à la revue de bêta. Port de `beta.py`.
//!
//! Le téléversement rend un build disponible aux testeurs **internes**
//! seulement. Un groupe **externe** — celui du lien public — ne reçoit rien
//! tant que deux gestes n'ont pas été faits : le build lui est
//! **rattaché**, puis il passe la **revue de bêta**. D'où le « No Compatible
//! Build » d'un groupe externe alors que les builds sont bien montés.

use serde_json::json;

use super::build::{Wait, wait_for_build};
use super::{Context, Outcome};
use crate::domain::port::{AppStore, Releases};
use crate::domain::release::{beta_group, beta_notes};
use crate::domain::{App, Locale, Platform};
use crate::ui::{Failure, Icon, line, sub_line};

pub struct BetaRequest {
    pub number: String,
    pub group: String,
    /// Un message de commit : seul son sujet part aux testeurs.
    pub notes: Option<String>,
    pub locale: Option<String>,
    pub platform: Platform,
    pub wait: Wait,
    /// Tout lire, tout dire, ne rien écrire.
    pub dry_run: bool,
}

const DEFAULT_NOTES: &str = "New development build.";

pub fn run(ctx: &Context, req: BetaRequest) -> Result<Outcome, Failure> {
    let store = ctx.store()?;
    run_with(ctx, &store, req)
}

fn notes_locale(app: &App, wanted: Option<&str>) -> Result<Locale, Failure> {
    match wanted {
        Some(code) => Ok(code.parse()?),
        None => app
            .primary_locale
            .clone()
            .ok_or_else(|| Failure::new("No locale for the test notes").hint("pass --locale fr-FR").code("usage")),
    }
}

fn run_with(ctx: &Context, store: &(impl AppStore + Releases), req: BetaRequest) -> Result<Outcome, Failure> {
    let app = store.app(&ctx.bundle_id()?)?;
    let locale = notes_locale(&app, req.locale.as_deref())?;

    // Le groupe est vérifié **avant** d'attendre le build : apprendre au bout
    // de quatre-vingt-dix minutes que le nom était faux serait le pire moment.
    let groups = store.beta_groups(&app)?;
    let group = beta_group(&groups, &req.group)?.clone();
    let kind = if group.internal { "internal" } else { "external" };
    ctx.say(line(Icon::Item, "Group", &group.name, kind, None));

    let build = wait_for_build(ctx, store, &app, &req.number, req.platform, req.wait)?;

    if req.dry_run {
        let notes = beta_notes(req.notes.as_deref().unwrap_or_default(), DEFAULT_NOTES);
        let would = |what: &str, detail: &str| ctx.result(line(Icon::Action, "Would", what, "→", Some(detail)));
        would("set", &format!("test notes: {notes}"));
        let review = if group.internal {
            ctx.result(line(
                Icon::Success,
                "Beta",
                &req.number,
                "Internal group",
                Some("nothing to attach, no review"),
            ));
            None
        } else {
            would("attach", &format!("build {} to {}", req.number, group.name));
            let state = store.beta_review_state(&build.id)?;
            match &state {
                Some(s) => ctx.result(line(Icon::Success, "Review", &req.number, "Already requested", Some(s))),
                None => would("request", "beta review"),
            }
            state
        };
        ctx.say("\n dry run — nothing was changed".into());
        ctx.emit(&json!({ "dry_run": true, "build": build.id.0, "group": group.name, "internal": group.internal, "notes": notes, "beta_review": review }));
        return Ok(Outcome::Done);
    }

    // Les notes **avant** le rattachement : un testeur peut recevoir la
    // notification dans la seconde qui suit.
    let notes = beta_notes(req.notes.as_deref().unwrap_or_default(), DEFAULT_NOTES);
    let count = store.set_beta_notes(&build.id, &locale, &notes)?;
    ctx.say(line(Icon::Success, "Notes", &format!("{count} locale(s)"), "Set", Some(&notes)));

    // Un groupe **interne** n'accepte pas qu'on lui assigne un build (422,
    // « Cannot add internal group to a build ») : ses testeurs reçoivent tout
    // build traité, sans revue. Il n'y a rien à faire.
    if group.internal {
        ctx.result(line(Icon::Success, "Beta", &req.number, "Available", Some("internal testers get every build")));
        ctx.emit(&json!({ "build": build.id.0, "group": group.name, "internal": true, "beta_review": null }));
        return Ok(Outcome::Done);
    }

    store.add_to_beta_group(&group.id, &build.id)?;
    ctx.say(line(Icon::Success, "Build", &req.number, "Attached", Some(&group.name)));

    let review = match store.beta_review_state(&build.id)? {
        Some(state) => {
            ctx.result(line(Icon::Success, "Review", &req.number, "Already requested", Some(&state)));
            Some(state)
        }
        None => match store.request_beta_review(&build.id)? {
            Some(state) => {
                ctx.result(line(Icon::Success, "Review", &req.number, "Requested", Some(&state)));
                Some(state)
            }
            None => {
                ctx.result(line(Icon::Success, "Review", &req.number, "Not needed", None));
                ctx.say(sub_line("why", "this version was already reviewed, or a build of its train is in review"));
                None
            }
        },
    };
    ctx.emit(&json!({ "build": build.id.0, "group": group.name, "internal": false, "beta_review": review }));
    Ok(Outcome::Done)
}

#[cfg(test)]
mod tests {
    //! `beta` contre un faux qui journalise chaque écriture : l'ordre des
    //! gestes (groupe vérifié avant l'attente, notes avant le rattachement) et
    //! les deux canaux (interne, externe).

    use std::cell::RefCell;

    use super::*;
    use crate::commands::build::{DEFAULT_WAIT_MINUTES, Wait};
    use crate::config::{Config, File};
    use crate::domain::port::{LocalizedVersion, ReviewContact, ReviewDetail};
    use crate::domain::release::{BetaGroup, BetaGroupId, Build, BuildId, Processing};
    use crate::domain::showcase::{
        ExistingPlacement, Image, ImageId, LibraryId, Placement, PlacementId, Reservation, UploadOperation,
    };
    use crate::domain::{AppId, Error, LocalizationId, Localizations, Version, VersionId};

    struct Fake {
        groups: Vec<BetaGroup>,
        reviewed: Option<&'static str>,
        writes: RefCell<Vec<String>>,
    }

    impl Fake {
        fn log(&self, w: String) {
            self.writes.borrow_mut().push(w);
        }
    }

    fn unused<T>() -> Result<T, Error> {
        Err(Error::UnreadableResponse { path: "fake".into(), cause: "unused".into() })
    }

    impl AppStore for Fake {
        fn apps(&self) -> Result<Vec<App>, Error> {
            unused()
        }
        fn app(&self, b: &str) -> Result<App, Error> {
            Ok(App {
                id: AppId("app".into()),
                name: "T".into(),
                bundle_id: b.into(),
                primary_locale: "fr-FR".parse().ok(),
            })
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

    impl Releases for Fake {
        fn build(&self, _: &App, number: &str, _: Platform) -> Result<Option<Build>, Error> {
            self.log("build?".into());
            Ok(Some(Build {
                id: BuildId("b".into()),
                number: number.into(),
                state: "VALID".into(),
                processing: Processing::Valid,
            }))
        }
        fn build_version_string(&self, _: &BuildId) -> Result<String, Error> {
            unused()
        }
        fn beta_groups(&self, _: &App) -> Result<Vec<BetaGroup>, Error> {
            Ok(self.groups.clone())
        }
        fn set_beta_notes(&self, _: &BuildId, _: &Locale, notes: &str) -> Result<usize, Error> {
            self.log(format!("notes {notes}"));
            Ok(1)
        }
        fn add_to_beta_group(&self, g: &BetaGroupId, _: &BuildId) -> Result<(), Error> {
            self.log(format!("attach {}", g.0));
            Ok(())
        }
        fn beta_review_state(&self, _: &BuildId) -> Result<Option<String>, Error> {
            Ok(self.reviewed.map(str::to_owned))
        }
        fn request_beta_review(&self, _: &BuildId) -> Result<Option<String>, Error> {
            self.log("review".into());
            Ok(Some("WAITING_FOR_REVIEW".into()))
        }
        fn create_version(&self, _: &App, _: Platform, _: &str) -> Result<VersionId, Error> {
            unused()
        }
        fn rename_version(&self, _: &VersionId, _: &str) -> Result<(), Error> {
            unused()
        }
        fn review_detail(&self, _: &VersionId) -> Result<Option<ReviewDetail>, Error> {
            unused()
        }
        fn save_review_detail(&self, _: &VersionId, _: Option<&str>, _: &ReviewContact) -> Result<(), Error> {
            unused()
        }
        fn attach_build(&self, _: &VersionId, _: &BuildId) -> Result<(), Error> {
            unused()
        }
        fn localized_versions(&self, _: &VersionId) -> Result<Vec<LocalizedVersion>, Error> {
            unused()
        }
        fn set_whats_new(&self, _: &LocalizationId, _: &str) -> Result<(), Error> {
            unused()
        }
        fn screenshot_count(&self, _: &VersionId) -> Option<usize> {
            None
        }
        fn submit_version(&self, _: &App, _: Platform, _: &VersionId, _: &[ImageId]) -> Result<String, Error> {
            unused()
        }
    }

    fn group(id: &str, name: &str, internal: bool) -> BetaGroup {
        BetaGroup { id: BetaGroupId(id.into()), name: name.into(), internal }
    }

    fn fake() -> Fake {
        Fake {
            groups: vec![group("dev", "Dev", true), group("beta", "Beta", false)],
            reviewed: None,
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

    fn req(group: &str) -> BetaRequest {
        BetaRequest {
            number: "261210.0900".into(),
            group: group.into(),
            notes: Some("Sujet du commit\n\nCorps pour les relecteurs".into()),
            locale: None,
            platform: Platform::Ios,
            wait: Wait { minutes: DEFAULT_WAIT_MINUTES, named: true },
            dry_run: false,
        }
    }

    /// Externe : les notes **avant** le rattachement (un testeur peut être
    /// notifié dans la seconde), puis la revue de bêta ; seul le sujet part.
    #[test]
    fn an_external_group_gets_notes_then_attachment_then_review() {
        let f = fake();
        run_with(&ctx(), &f, req("Beta")).expect("bêta");
        assert_eq!(*f.writes.borrow(), ["build?", "notes Sujet du commit", "attach beta", "review"]);
    }

    /// Interne : Apple refuse qu'on assigne un build (422) ; ses testeurs
    /// reçoivent tout — rien à rattacher, aucune revue.
    #[test]
    fn an_internal_group_is_never_attached() {
        let f = fake();
        run_with(&ctx(), &f, req("Dev")).expect("interne");
        assert!(!f.writes.borrow().iter().any(|w| w.starts_with("attach") || w == "review"));
    }

    /// Le nom du groupe est vérifié **avant** d'attendre le build : apprendre
    /// au bout de quatre-vingt-dix minutes qu'il était faux serait le pire
    /// moment.
    #[test]
    fn an_unknown_group_fails_before_waiting_for_the_build() {
        let f = fake();
        let e = run_with(&ctx(), &f, req("beta")).expect_err("casse");
        assert_eq!(e.code, Some("beta-group-missing"));
        assert!(f.writes.borrow().is_empty(), "aucune question sur le build : {:?}", f.writes.borrow());
    }

    #[test]
    fn a_review_already_requested_is_not_requested_again() {
        let mut f = fake();
        f.reviewed = Some("WAITING_FOR_REVIEW");
        run_with(&ctx(), &f, req("Beta")).expect("rejouable");
        assert!(!f.writes.borrow().iter().any(|w| w == "review"));
    }

    #[test]
    fn dry_run_writes_nothing() {
        let f = fake();
        let mut r = req("Beta");
        r.dry_run = true;
        run_with(&ctx(), &f, r).expect("dry run");
        assert_eq!(*f.writes.borrow(), ["build?"], "seule la lecture du build");
    }
}
