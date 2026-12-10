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

/// L'attente par défaut d'un build. **Elle doit dépasser la vie du jeton**
/// (vingt minutes) : c'est ce qui rend le renouvellement nécessaire, et ce
/// qu'une épreuve vérifie — si l'attente redescendait sous le jeton, le
/// renouvellement deviendrait inutile et l'épreuve cesserait de mesurer.
pub const DEFAULT_WAIT_MINUTES: u64 = 90;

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

#[cfg(test)]
mod tests {
    //! `wait_for_build` contre un faux qui rend des états de build et note
    //! la plateforme demandée.

    use std::cell::RefCell;
    use std::time::Instant;

    use super::*;
    use crate::config::{Config, File};
    use crate::domain::port::{LocalizedVersion, ReviewContact, ReviewDetail};
    use crate::domain::release::{BetaGroup, BetaGroupId, BuildId};
    use crate::domain::showcase::ImageId;
    use crate::domain::{AppId, Locale, LocalizationId, VersionId};

    struct Fake {
        state: Option<&'static str>,
        asked: RefCell<Vec<Platform>>,
    }

    fn unused<T>() -> Result<T, Error> {
        Err(Error::UnreadableResponse { path: "fake".into(), cause: "unused".into() })
    }

    impl Releases for Fake {
        fn build(&self, _: &App, number: &str, platform: Platform) -> Result<Option<Build>, Error> {
            self.asked.borrow_mut().push(platform);
            Ok(self.state.map(|s| Build {
                id: BuildId("b".into()),
                number: number.into(),
                state: s.into(),
                processing: Processing::from_apple(s),
            }))
        }
        fn build_version_string(&self, _: &BuildId) -> Result<String, Error> {
            unused()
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

    fn ctx() -> Context {
        Context {
            app_flag: None,
            json: false,
            quiet: true,
            verbose: false,
            config: Config { dir: std::env::temp_dir(), file: File::default() },
        }
    }

    fn app() -> App {
        App { id: AppId("app".into()), name: "T".into(), bundle_id: "com.example.App".into(), primary_locale: None }
    }

    const NAMED: Wait = Wait { minutes: DEFAULT_WAIT_MINUTES, named: true };

    #[test]
    fn a_valid_build_returns_at_once_for_the_asked_platform() {
        let fake = Fake { state: Some("VALID"), asked: RefCell::new(vec![]) };
        let b = wait_for_build(&ctx(), &fake, &app(), "261210.0900", Platform::MacOs, NAMED).expect("valide");
        assert_eq!(b.number, "261210.0900");
        // La famille du défaut du 31 août : on attend LE build de cette
        // plateforme, jamais celui de l'autre sous le même numéro daté.
        assert_eq!(*fake.asked.borrow(), [Platform::MacOs]);
    }

    /// Un build nommé à la main absent : une seule question, et **pas de
    /// pause après le dernier tour** — c'est la durée qui avait trahi le
    /// défaut (soixante secondes pour constater une absence immédiate).
    #[test]
    fn a_named_build_that_is_absent_fails_at_once() {
        let fake = Fake { state: None, asked: RefCell::new(vec![]) };
        let started = Instant::now();
        let f = wait_for_build(&ctx(), &fake, &app(), "999999.0000", Platform::Ios, NAMED).expect_err("absent");
        assert_eq!(f.code, Some("build-not-found"));
        assert_eq!(fake.asked.borrow().len(), 1, "un seul tour");
        assert!(started.elapsed() < Duration::from_secs(5), "aucune pause de 30 s");
        assert!(f.reason.as_deref().is_some_and(|r| r.contains("named by hand")));
    }

    #[test]
    fn a_build_rejected_by_apple_stops_the_wait() {
        let fake = Fake { state: Some("INVALID"), asked: RefCell::new(vec![]) };
        let f = wait_for_build(&ctx(), &fake, &app(), "1", Platform::Ios, NAMED).expect_err("refusé");
        assert_eq!(f.code, Some("build-failed"));
    }
}
