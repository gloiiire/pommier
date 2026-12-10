//! Le port `Releases`, servi en HTTP — builds, bêta, version, revue.
//!
//! Port de `beta.py` et `soumettre.py`, figés à ONTBibleApp `3b03b7f`.

use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use super::{Asc, require, string};
use crate::domain::port::{LocalizedVersion, Releases, ReviewContact, ReviewDetail};
use crate::domain::release::{BetaGroup, BetaGroupId, Build, BuildId, Processing};
use crate::domain::showcase::ImageId;
use crate::domain::{App, Error, Locale, LocalizationId, Platform, VersionId};

/// Un build tout juste traité n'est pas toujours rattachable à la seconde :
/// Apple le propage. On réessaie, sans masquer un refus qui dure.
const ATTACH_ATTEMPTS: u32 = 6;
const ATTACH_PAUSE: Duration = Duration::from_secs(15);

/// Le service qui dit un build `VALID` et celui qui gère les groupes de bêta
/// ne le voient pas au même moment (Pinkha, 3 et 9 décembre 2026) :
///
/// ```text
/// 404 sur betaGroups/…/relationships/builds :
///   · There is no resource of type 'builds' with id '…'
/// ```
///
/// On attend **ce motif-là** seulement ; tout autre refus passe tout de suite.
const NOT_PROPAGATED: &str = "There is no resource of type 'builds'";
const GROUP_ATTEMPTS: u32 = 20;
const GROUP_PAUSE: Duration = Duration::from_secs(30);

fn not_propagated(e: &Error) -> bool {
    matches!(e, Error::Apple { status: 404, details, raw, .. }
        if raw.contains(NOT_PROPAGATED) || details.iter().any(|d| d.detail.contains(NOT_PROPAGATED)))
}

fn is_tolerated_beta_refusal(e: &Error) -> bool {
    match e {
        // Apple juge la revue inutile : le numéro de version a déjà été revu.
        Error::Apple { status: 409, .. } => true,
        // « Another build in the same train is already in beta review. »
        // On tolère le **motif**, pas le code : un 422 dit aussi qu'il manque
        // une information de test, ce qui ne se résout jamais tout seul.
        Error::Apple { details, raw, .. } => {
            raw.contains("already in beta review")
                || details.iter().any(|d| d.detail.contains("already in beta review"))
        }
        _ => false,
    }
}

/// Quelle soumission de revue **reprendre** : Apple n'en accepte qu'une
/// ouverte par plateforme, et en ouvrir une seconde la laisse vide, à faire
/// échouer les suivantes.
///
/// **Le filtre de plateforme se trompe en silence et à l'envers** : une
/// soumission du Mac prise pour celle de l'iPhone ne lève rien — elle fait
/// conclure « déjà déposé » et ne dépose pas, ou dépose la version au mauvais
/// endroit. Les deux cas rendent zéro. D'où une fonction pure, éprouvée.
///
/// `strict` : la plateforme doit être écrite et égale (la vitrine, comme
/// `bibliotheque.py`). Sinon « ne pas contredire » : une soumission sans
/// plateforme est gardée (la version, comme `soumettre.py` — si Apple
/// cessait d'écrire le champ, « garder ce qui correspond » viderait la liste
/// et l'on ouvrirait une soumission de plus à chaque passage).
pub(crate) fn open_submission(
    submissions: &[Value],
    platform: Platform,
    states: &[&str],
    strict: bool,
) -> Option<String> {
    submissions
        .iter()
        .find(|s| {
            let state_ok = string(s, "/attributes/state").is_some_and(|st| states.contains(&st.as_str()));
            let written = string(s, "/attributes/platform");
            let platform_ok = match written {
                Some(p) => p == platform.apple_code(),
                None => !strict,
            };
            state_ok && platform_ok
        })
        .and_then(|s| string(s, "/id"))
}

/// Un item de soumission porte-t-il déjà cet objet ? Ne voit rien si les
/// items ont été lus sans `ITEM_RELATIONS` : Apple rend alors
/// `relationships: null` (mesuré le 10 décembre 2026).
pub(crate) fn item_holds(items: &[Value], relation: &str, id: &str) -> bool {
    let pointer = format!("/relationships/{relation}/data/id");
    items.iter().any(|i| string(i, &pointer).as_deref() == Some(id))
}

impl Releases for Asc {
    fn build(&self, app: &App, number: &str, platform: Platform) -> Result<Option<Build>, Error> {
        let path = "v1/builds";
        let found = self.client.get(
            path,
            &[
                ("filter[app]", &app.id.0),
                ("filter[version]", number),
                ("filter[preReleaseVersion.platform]", platform.apple_code()),
                ("limit", "1"),
            ],
        )?;
        let Some(b) = found.pointer("/data/0") else { return Ok(None) };
        let state = string(b, "/attributes/processingState").unwrap_or_else(|| "UNKNOWN".into());
        Ok(Some(Build {
            id: BuildId(require(b, "/id", path)?),
            number: string(b, "/attributes/version").unwrap_or_else(|| number.to_owned()),
            processing: Processing::from_apple(&state),
            state,
        }))
    }

    fn build_version_string(&self, build: &BuildId) -> Result<String, Error> {
        let path = format!("v1/builds/{}/preReleaseVersion", build.0);
        require(&self.client.get(&path, &[])?, "/data/attributes/version", &path)
    }

    fn beta_groups(&self, app: &App) -> Result<Vec<BetaGroup>, Error> {
        let path = "v1/betaGroups";
        self.client
            .get_all(path, &[("filter[app]", &app.id.0), ("limit", "200")])?
            .iter()
            .map(|g| {
                Ok(BetaGroup {
                    id: BetaGroupId(require(g, "/id", path)?),
                    name: string(g, "/attributes/name").unwrap_or_default(),
                    internal: g.pointer("/attributes/isInternalGroup").and_then(Value::as_bool).unwrap_or(false),
                })
            })
            .collect()
    }

    fn set_beta_notes(&self, build: &BuildId, fallback: &Locale, notes: &str) -> Result<usize, Error> {
        let path = "v1/betaBuildLocalizations";
        let existing = self.client.get_all(path, &[("filter[build]", &build.0), ("limit", "200")])?;
        if existing.is_empty() {
            let body = json!({ "data": {
                "type": "betaBuildLocalizations",
                "attributes": { "locale": fallback.code(), "whatsNew": notes },
                "relationships": { "build": { "data": { "type": "builds", "id": build.0 } } }
            }});
            self.client.post(path, &body)?;
            return Ok(1);
        }
        for loc in &existing {
            let id = require(loc, "/id", path)?;
            let body =
                json!({ "data": { "type": "betaBuildLocalizations", "id": id, "attributes": { "whatsNew": notes } } });
            self.client.patch(&format!("{path}/{id}"), &body)?;
        }
        Ok(existing.len())
    }

    fn add_to_beta_group(&self, group: &BetaGroupId, build: &BuildId) -> Result<(), Error> {
        let body = json!({ "data": [ { "type": "builds", "id": build.0 } ] });
        let path = format!("v1/betaGroups/{}/relationships/builds", group.0);
        let mut attempt = 1;
        loop {
            match self.client.post(&path, &body) {
                Ok(_) | Err(Error::Apple { status: 409, .. }) => return Ok(()),
                Err(e) if not_propagated(&e) && attempt < GROUP_ATTEMPTS => {
                    attempt += 1;
                    thread::sleep(GROUP_PAUSE);
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn beta_review_state(&self, build: &BuildId) -> Result<Option<String>, Error> {
        let found = self.client.get("v1/betaAppReviewSubmissions", &[("filter[build]", &build.0), ("limit", "1")])?;
        Ok(found.pointer("/data/0").map(|s| string(s, "/attributes/betaReviewState").unwrap_or_else(|| "?".into())))
    }

    fn request_beta_review(&self, build: &BuildId) -> Result<Option<String>, Error> {
        let body = json!({ "data": {
            "type": "betaAppReviewSubmissions",
            "relationships": { "build": { "data": { "type": "builds", "id": build.0 } } }
        }});
        match self.client.post("v1/betaAppReviewSubmissions", &body) {
            Ok(r) => Ok(string(&r, "/data/attributes/betaReviewState")),
            Err(e) if is_tolerated_beta_refusal(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn create_version(&self, app: &App, platform: Platform, number: &str) -> Result<VersionId, Error> {
        // `AFTER_APPROVAL` : Apple met en vente dès qu'il approuve, sans
        // qu'on ait à revenir cliquer — ce que faisait déjà la 1.0 d'ONT.
        let body = json!({ "data": {
            "type": "appStoreVersions",
            "attributes": { "platform": platform.apple_code(), "versionString": number, "releaseType": "AFTER_APPROVAL" },
            "relationships": { "app": { "data": { "type": "apps", "id": app.id.0 } } }
        }});
        let path = "v1/appStoreVersions";
        Ok(VersionId(require(&self.client.post(path, &body)?, "/data/id", path)?))
    }

    fn rename_version(&self, version: &VersionId, number: &str) -> Result<(), Error> {
        let body = json!({ "data": { "type": "appStoreVersions", "id": version.0, "attributes": { "versionString": number } } });
        self.client.patch(&format!("v1/appStoreVersions/{}", version.0), &body).map(drop)
    }

    fn review_detail(&self, version: &VersionId) -> Result<Option<ReviewDetail>, Error> {
        let path = format!("v1/appStoreVersions/{}/appStoreReviewDetail", version.0);
        let found = match self.client.get(&path, &[]) {
            Ok(v) => v,
            Err(Error::Apple { status: 404, .. }) => return Ok(None),
            Err(e) => return Err(e),
        };
        match found.get("data") {
            Some(d) if !d.is_null() => Ok(Some(ReviewDetail {
                id: require(d, "/id", &path)?,
                notes: string(d, "/attributes/notes").unwrap_or_default(),
            })),
            _ => Ok(None),
        }
    }

    fn save_review_detail(&self, version: &VersionId, existing: Option<&str>, c: &ReviewContact) -> Result<(), Error> {
        let mut attributes = json!({
            "contactFirstName": c.first_name,
            "contactLastName": c.last_name,
            "contactEmail": c.email,
            "contactPhone": c.phone,
            "demoAccountRequired": c.demo_account_required,
        });
        if let Some(notes) = &c.notes {
            attributes["notes"] = json!(notes);
        }
        match existing {
            Some(id) => {
                let body = json!({ "data": { "type": "appStoreReviewDetails", "id": id, "attributes": attributes } });
                self.client.patch(&format!("v1/appStoreReviewDetails/{id}"), &body).map(drop)
            }
            None => {
                let body = json!({ "data": {
                    "type": "appStoreReviewDetails",
                    "attributes": attributes,
                    "relationships": { "appStoreVersion": { "data": { "type": "appStoreVersions", "id": version.0 } } }
                }});
                self.client.post("v1/appStoreReviewDetails", &body).map(drop)
            }
        }
    }

    fn attach_build(&self, version: &VersionId, build: &BuildId) -> Result<(), Error> {
        let path = format!("v1/appStoreVersions/{}/relationships/build", version.0);
        let body = json!({ "data": { "type": "builds", "id": build.0 } });
        let mut attempt = 1;
        loop {
            match self.client.patch(&path, &body) {
                Ok(_) => return Ok(()),
                Err(Error::Apple { status: 409 | 422, .. }) if attempt < ATTACH_ATTEMPTS => {
                    attempt += 1;
                    thread::sleep(ATTACH_PAUSE);
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn localized_versions(&self, version: &VersionId) -> Result<Vec<LocalizedVersion>, Error> {
        let path = format!("v1/appStoreVersions/{}/appStoreVersionLocalizations", version.0);
        self.client
            .get_all(&path, &[("limit", "200")])?
            .iter()
            .map(|l| {
                Ok(LocalizedVersion {
                    id: LocalizationId(require(l, "/id", &path)?),
                    locale: require(l, "/attributes/locale", &path)?.parse()?,
                    whats_new: string(l, "/attributes/whatsNew").unwrap_or_default(),
                })
            })
            .collect()
    }

    fn set_whats_new(&self, localization: &LocalizationId, text: &str) -> Result<(), Error> {
        let body = json!({ "data": {
            "type": "appStoreVersionLocalizations", "id": localization.0, "attributes": { "whatsNew": text }
        }});
        self.client.patch(&format!("v1/appStoreVersionLocalizations/{}", localization.0), &body).map(drop)
    }

    fn screenshot_count(&self, version: &VersionId) -> Option<usize> {
        let mut total = 0;
        for loc in
            self.client.get_all(&format!("v1/appStoreVersions/{}/appStoreVersionLocalizations", version.0), &[]).ok()?
        {
            let loc_id = string(&loc, "/id")?;
            for set in
                self.client.get_all(&format!("v1/appStoreVersionLocalizations/{loc_id}/appScreenshotSets"), &[]).ok()?
            {
                let set_id = string(&set, "/id")?;
                total += self.client.get_all(&format!("v1/appScreenshotSets/{set_id}/appScreenshots"), &[]).ok()?.len();
            }
        }
        Some(total)
    }

    fn submit_version(
        &self,
        app: &App,
        platform: Platform,
        version: &VersionId,
        images: &[ImageId],
    ) -> Result<String, Error> {
        // Une soumission ouverte est **reprise** : Apple n'en accepte qu'une en
        // cours par plateforme, et une seconde resterait vide à faire échouer
        // les suivantes. `UNRESOLVED_ISSUES` en est une aussi : celle qu'Apple
        // a renvoyée, où l'on redépose la version corrigée.
        let path = "v1/reviewSubmissions";
        let all = self.client.get_all(path, &[("filter[app]", &app.id.0), ("limit", "200")])?;
        let submission = match open_submission(&all, platform, &["READY_FOR_REVIEW", "UNRESOLVED_ISSUES"], false) {
            Some(id) => id,
            None => {
                let body = json!({ "data": {
                    "type": "reviewSubmissions",
                    "attributes": { "platform": platform.apple_code() },
                    "relationships": { "app": { "data": { "type": "apps", "id": app.id.0 } } }
                }});
                require(&self.client.post(path, &body)?, "/data/id", path)?
            }
        };

        let items = self.client.get_all(
            &format!("v1/reviewSubmissions/{submission}/items"),
            &[("limit", "200"), super::client::ITEM_RELATIONS],
        )?;
        if !item_holds(&items, "appStoreVersion", &version.0) {
            let body = json!({ "data": {
                "type": "reviewSubmissionItems",
                "relationships": {
                    "reviewSubmission": { "data": { "type": "reviewSubmissions", "id": submission } },
                    "appStoreVersion": { "data": { "type": "appStoreVersions", "id": version.0 } }
                }
            }});
            self.client.post("v1/reviewSubmissionItems", &body)?;
        }
        let joined: Vec<String> =
            items.iter().filter_map(|i| string(i, "/relationships/appAssetLibraryImage/data/id")).collect();
        for image in images.iter().filter(|i| !joined.contains(&i.0)) {
            let body = json!({ "data": {
                "type": "reviewSubmissionItems",
                "relationships": {
                    "reviewSubmission": { "data": { "type": "reviewSubmissions", "id": submission } },
                    "appAssetLibraryImage": { "data": { "type": "appAssetLibraryImages", "id": image.0 } }
                }
            }});
            // 409 : l'image est déjà dans une soumission — l'état voulu.
            match self.client.post("v1/reviewSubmissionItems", &body) {
                Ok(_) | Err(Error::Apple { status: 409, .. }) => {}
                Err(e) => return Err(e),
            }
        }

        let body =
            json!({ "data": { "type": "reviewSubmissions", "id": submission, "attributes": { "submitted": true } } });
        let response = self.client.patch(&format!("v1/reviewSubmissions/{submission}"), &body)?;
        Ok(string(&response, "/data/attributes/state").unwrap_or_else(|| "SUBMITTED".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::AppleDetail;

    fn apple(status: u16, detail: &str) -> Error {
        Error::Apple {
            status,
            method: "POST".into(),
            path: "v1/betaAppReviewSubmissions".into(),
            details: vec![AppleDetail {
                code: String::new(),
                title: String::new(),
                detail: detail.into(),
                field: None,
            }],
            raw: String::new(),
        }
    }

    fn submission(id: &str, state: &str, platform: Option<&str>) -> Value {
        let mut attributes = serde_json::json!({ "state": state });
        if let Some(p) = platform {
            attributes["platform"] = serde_json::json!(p);
        }
        serde_json::json!({ "type": "reviewSubmissions", "id": id, "attributes": attributes })
    }

    const VERSION: &[&str] = &["READY_FOR_REVIEW", "UNRESOLVED_ISSUES"];
    const SHOWCASE: &[&str] = &["READY_FOR_REVIEW"];

    /// Le cas qui se trompe en silence : la seule soumission ouverte est
    /// celle du Mac, et l'on soumet pour l'iPhone. Elle ne doit **jamais**
    /// être reprise — on en ouvre une pour l'iPhone.
    #[test]
    fn the_other_platform_s_submission_is_never_reused() {
        let all = [submission("mac", "READY_FOR_REVIEW", Some("MAC_OS"))];
        assert_eq!(open_submission(&all, Platform::Ios, VERSION, false), None);
        assert_eq!(open_submission(&all, Platform::Ios, SHOWCASE, true), None);
        assert_eq!(open_submission(&all, Platform::MacOs, VERSION, false).as_deref(), Some("mac"));
    }

    /// L'ordre rendu par Apple ne compte pas : la bonne plateforme est
    /// trouvée même quand l'autre vient d'abord.
    #[test]
    fn the_right_platform_is_found_whatever_the_order() {
        let all = [
            submission("mac", "READY_FOR_REVIEW", Some("MAC_OS")),
            submission("done", "COMPLETE", Some("IOS")),
            submission("ios", "READY_FOR_REVIEW", Some("IOS")),
        ];
        assert_eq!(open_submission(&all, Platform::Ios, VERSION, false).as_deref(), Some("ios"));
    }

    /// Une soumission renvoyée par Apple (`UNRESOLVED_ISSUES`) se reprend pour
    /// y redéposer la version corrigée ; une soumission finie ou en revue, non.
    #[test]
    fn only_open_states_are_reused() {
        let unresolved = [submission("u", "UNRESOLVED_ISSUES", Some("IOS"))];
        assert_eq!(open_submission(&unresolved, Platform::Ios, VERSION, false).as_deref(), Some("u"));
        assert_eq!(open_submission(&unresolved, Platform::Ios, SHOWCASE, true), None, "la vitrine ne la reprend pas");
        for state in ["COMPLETE", "WAITING_FOR_REVIEW", "IN_REVIEW", "CANCELING"] {
            let all = [submission("x", state, Some("IOS"))];
            assert_eq!(open_submission(&all, Platform::Ios, VERSION, false), None, "{state}");
        }
    }

    /// Sans plateforme écrite : la version « ne contredit pas » et reprend ;
    /// la vitrine, stricte, n'ose pas.
    #[test]
    fn a_submission_without_platform_follows_the_rule_of_each_caller() {
        let all = [submission("p", "READY_FOR_REVIEW", None)];
        assert_eq!(open_submission(&all, Platform::Ios, VERSION, false).as_deref(), Some("p"));
        assert_eq!(open_submission(&all, Platform::Ios, SHOWCASE, true), None);
    }

    /// « Déjà déposé ? » — la forme réelle mesurée le 10 décembre 2026 : sans
    /// `include`, `relationships` est `null`, et rien n'est vu.
    #[test]
    fn an_item_is_seen_only_with_its_relationships() {
        let with = [serde_json::json!({ "id": "i", "relationships": {
            "appStoreVersion": { "data": { "type": "appStoreVersions", "id": "v1" } },
            "appAssetLibraryImage": { "data": null }
        }})];
        let without = [serde_json::json!({ "id": "i", "relationships": null })];
        assert!(item_holds(&with, "appStoreVersion", "v1"));
        assert!(!item_holds(&with, "appStoreVersion", "v2"));
        assert!(!item_holds(&with, "appAssetLibraryImage", "v1"));
        assert!(!item_holds(&without, "appStoreVersion", "v1"), "sans include, aveugle — d'où ITEM_RELATIONS");
    }

    #[test]
    fn only_the_propagation_404_is_waited_for() {
        assert!(not_propagated(&apple(404, "There is no resource of type 'builds' with id 'x'")));
        assert!(!not_propagated(&apple(404, "There is no resource of type 'betaGroups' with id 'x'")));
        assert!(!not_propagated(&apple(409, "There is no resource of type 'builds'")));
    }

    #[test]
    fn beta_review_tolerates_the_motive_not_the_code() {
        assert!(is_tolerated_beta_refusal(&apple(409, "anything")));
        assert!(is_tolerated_beta_refusal(&apple(422, "Another build in the same train is already in beta review.")));
        // Un 422 qui dit qu'il manque une information ne se résout jamais seul.
        assert!(!is_tolerated_beta_refusal(&apple(422, "Beta App Review information is missing")));
    }
}
