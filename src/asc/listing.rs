//! Les ports `Listing` et `Accessibility`, servis en HTTP.
//!
//! Port de `fiche.py` et `accessibilite.py`, figés à ONTBibleApp `3b03b7f`.
//! Les deux prenaient la localisation `[0]` (le texte, les captures, la
//! fiche d'app) : ici, chaque écriture vise une langue **nommée**, et la crée
//! si la version ne la porte pas encore.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::{Asc, read_reservation, require, string};
use crate::domain::listing::VersionTexts;
use crate::domain::port::{Accessibility, Declaration, Listing};
use crate::domain::showcase::operations_fit;
use crate::domain::{App, Error, Locale, LocalizationId, VersionId, VersionState};

/// Les attributs présents, et eux seuls : un champ absent du fichier ne doit
/// pas effacer ce qui est en ligne.
fn present(pairs: &[(&str, &Option<String>)]) -> Map<String, Value> {
    pairs.iter().filter_map(|(k, v)| v.as_ref().map(|v| ((*k).to_owned(), json!(v)))).collect()
}

impl Asc {
    /// La fiche d'app modifiable — exactement une, ou aucune.
    fn editable_app_info(&self, app: &App) -> Result<Option<String>, Error> {
        let path = format!("v1/apps/{}/appInfos", app.id.0);
        let editable: Vec<String> = self
            .client
            .get_all(&path, &[])?
            .iter()
            .filter(|i| {
                let state = string(i, "/attributes/state").or_else(|| string(i, "/attributes/appStoreState"));
                state.is_some_and(|s| VersionState(s).family() == crate::domain::StateFamily::Editable)
            })
            .filter_map(|i| string(i, "/id"))
            .collect();
        match editable.as_slice() {
            [] => Ok(None),
            [one] => Ok(Some(one.clone())),
            several => Err(Error::AmbiguousVersions(several.to_vec())),
        }
    }

    /// La localisation de cette langue parmi celles de `parent`, ou `None`.
    pub(super) fn localization_id(&self, list_path: &str, locale: &Locale) -> Result<Option<String>, Error> {
        Ok(self
            .client
            .get_all(list_path, &[("limit", "200")])?
            .iter()
            .find(|l| string(l, "/attributes/locale").as_deref() == Some(locale.code()))
            .and_then(|l| string(l, "/id")))
    }
}

impl Listing for Asc {
    fn write_version_texts(
        &self,
        version: &VersionId,
        locale: &Locale,
        t: &VersionTexts,
    ) -> Result<LocalizationId, Error> {
        let attributes = present(&[
            ("description", &t.description),
            ("keywords", &t.keywords),
            ("marketingUrl", &t.marketing_url),
            ("promotionalText", &t.promotional_text),
            ("supportUrl", &t.support_url),
            ("whatsNew", &t.whats_new),
        ]);
        let list = format!("v1/appStoreVersions/{}/appStoreVersionLocalizations", version.0);
        match self.localization_id(&list, locale)? {
            Some(id) => {
                let body =
                    json!({ "data": { "type": "appStoreVersionLocalizations", "id": id, "attributes": attributes } });
                self.client.patch(&format!("v1/appStoreVersionLocalizations/{id}"), &body)?;
                Ok(LocalizationId(id))
            }
            None => {
                let mut attributes = attributes;
                attributes.insert("locale".into(), json!(locale.code()));
                let body = json!({ "data": {
                    "type": "appStoreVersionLocalizations",
                    "attributes": attributes,
                    "relationships": { "appStoreVersion": { "data": { "type": "appStoreVersions", "id": version.0 } } }
                }});
                let path = "v1/appStoreVersionLocalizations";
                Ok(LocalizationId(require(&self.client.post(path, &body)?, "/data/id", path)?))
            }
        }
    }

    fn write_app_info(
        &self,
        app: &App,
        locale: &Locale,
        subtitle: Option<&str>,
        privacy_url: Option<&str>,
    ) -> Result<bool, Error> {
        // **Seulement sur une fiche d'app modifiable.** `fiche.py` prenait la
        // première venue à défaut — celle de la version *en vente*, qu'Apple
        // verrouille : « The field 'subtitle' can not be modified in the
        // current state », et le script mourait avant les captures.
        let Some(info) = self.editable_app_info(app)? else { return Ok(false) };
        let attributes = present(&[
            ("subtitle", &subtitle.map(str::to_owned)),
            ("privacyPolicyUrl", &privacy_url.map(str::to_owned)),
        ]);
        let list = format!("v1/appInfos/{info}/appInfoLocalizations");
        match self.localization_id(&list, locale)? {
            Some(id) => {
                let body = json!({ "data": { "type": "appInfoLocalizations", "id": id, "attributes": attributes } });
                self.client.patch(&format!("v1/appInfoLocalizations/{id}"), &body)?;
            }
            None => {
                let mut attributes = attributes;
                attributes.insert("locale".into(), json!(locale.code()));
                let body = json!({ "data": {
                    "type": "appInfoLocalizations",
                    "attributes": attributes,
                    "relationships": { "appInfo": { "data": { "type": "appInfos", "id": info } } }
                }});
                self.client.post("v1/appInfoLocalizations", &body)?;
            }
        }
        Ok(true)
    }

    fn set_content_rights(&self, app: &App, value: &str) -> Result<(), Error> {
        let body =
            json!({ "data": { "type": "apps", "id": app.id.0, "attributes": { "contentRightsDeclaration": value } } });
        self.client.patch(&format!("v1/apps/{}", app.id.0), &body).map(drop)
    }

    fn set_category(&self, app: &App, category: &str) -> Result<bool, Error> {
        let Some(info) = self.editable_app_info(app)? else { return Ok(false) };
        let body = json!({ "data": {
            "type": "appInfos", "id": info,
            "relationships": { "primaryCategory": { "data": { "type": "appCategories", "id": category } } }
        }});
        self.client.patch(&format!("v1/appInfos/{info}"), &body)?;
        Ok(true)
    }

    fn set_age_rating(&self, app: &App, answers: &Map<String, Value>) -> Result<bool, Error> {
        let Some(info) = self.editable_app_info(app)? else { return Ok(false) };
        let path = format!("v1/appInfos/{info}/ageRatingDeclaration");
        let id = require(&self.client.get(&path, &[])?, "/data/id", &path)?;
        let body = json!({ "data": { "type": "ageRatingDeclarations", "id": id, "attributes": answers } });
        self.client.patch(&format!("v1/ageRatingDeclarations/{id}"), &body)?;
        Ok(true)
    }

    fn set_free(&self, app: &App, base_territory: &str) -> Result<(), Error> {
        let path = format!("v1/apps/{}/appPricePoints", app.id.0);
        let points = self.client.get_all(&path, &[("filter[territory]", base_territory), ("limit", "200")])?;
        // Apple écrit le prix en texte (`"0.0"`, `"0"`) : on compare la
        // valeur, pas la chaîne. Aucun palier à zéro est une réponse
        // inattendue : on s'arrête plutôt que de poser un prix au hasard.
        let free = points
            .iter()
            .find(|p| string(p, "/attributes/customerPrice").and_then(|c| c.parse::<f64>().ok()) == Some(0.0))
            .and_then(|p| string(p, "/id"))
            .ok_or_else(|| Error::UnreadableResponse {
                path: path.clone(),
                cause: format!("no free price point in {base_territory}"),
            })?;
        // `${…}` : un identifiant local qui relie la grille à son prix inclus
        // dans la même requête (JSON:API « included »).
        let local = "${free}";
        let body = json!({
            "data": {
                "type": "appPriceSchedules",
                "relationships": {
                    "app": { "data": { "type": "apps", "id": app.id.0 } },
                    "baseTerritory": { "data": { "type": "territories", "id": base_territory } },
                    "manualPrices": { "data": [ { "type": "appPrices", "id": local } ] }
                }
            },
            "included": [ {
                "type": "appPrices", "id": local,
                "attributes": { "startDate": null },
                "relationships": { "appPricePoint": { "data": { "type": "appPricePoints", "id": free } } }
            } ]
        });
        self.client.post("v1/appPriceSchedules", &body).map(drop)
    }

    fn replace_screenshots(
        &self,
        localization: &LocalizationId,
        display_type: &str,
        files: &[(String, Vec<u8>)],
    ) -> Result<usize, Error> {
        let sets = format!("v1/appStoreVersionLocalizations/{}/appScreenshotSets", localization.0);
        for old in self.client.get_all(&sets, &[])? {
            if string(&old, "/attributes/screenshotDisplayType").as_deref() == Some(display_type)
                && let Some(id) = string(&old, "/id")
            {
                self.client.delete(&format!("v1/appScreenshotSets/{id}"))?;
            }
        }
        let body = json!({ "data": {
            "type": "appScreenshotSets",
            "attributes": { "screenshotDisplayType": display_type },
            "relationships": { "appStoreVersionLocalization": { "data": { "type": "appStoreVersionLocalizations", "id": localization.0 } } }
        }});
        let path = "v1/appScreenshotSets";
        let set = require(&self.client.post(path, &body)?, "/data/id", path)?;

        for (name, bytes) in files {
            let body = json!({ "data": {
                "type": "appScreenshots",
                "attributes": { "fileName": name, "fileSize": bytes.len() },
                "relationships": { "appScreenshotSet": { "data": { "type": "appScreenshotSets", "id": set } } }
            }});
            let path = "v1/appScreenshots";
            let reservation = read_reservation(&self.client.post(path, &body)?, path)?;
            if !operations_fit(&reservation.operations, bytes.len()) {
                return Err(Error::UnreadableResponse {
                    path: path.into(),
                    cause: format!("upload plan does not fit {name}"),
                });
            }
            for op in &reservation.operations {
                self.client.upload(&op.method, &op.url, &op.headers, &bytes[op.offset..op.offset + op.length])?;
            }
            // **Avec l'empreinte MD5**, ici — c'est l'inverse de l'Asset
            // Library. Sans cette validation, l'image reste en attente et
            // n'apparaît nulle part, sans qu'aucune erreur ne le dise.
            let body = json!({ "data": {
                "type": "appScreenshots",
                "id": reservation.image.0,
                "attributes": { "uploaded": true, "sourceFileChecksum": format!("{:x}", md5::compute(bytes)) }
            }});
            self.client.patch(&format!("v1/appScreenshots/{}", reservation.image.0), &body)?;
        }
        Ok(files.len())
    }
}

impl Accessibility for Asc {
    fn accessibility_url(&self, app: &App) -> Result<Option<String>, Error> {
        Ok(string(&self.client.get(&format!("v1/apps/{}", app.id.0), &[])?, "/data/attributes/accessibilityUrl"))
    }

    /// `accessibilityUrl` vit sur l'**app** (`components.schemas.App`, spec
    /// 4.6.1) : une adresse pour toutes les plateformes, posée sans revue.
    fn set_accessibility_url(&self, app: &App, url: &str) -> Result<(), Error> {
        let body = json!({ "data": { "type": "apps", "id": app.id.0, "attributes": { "accessibilityUrl": url } } });
        self.client.patch(&format!("v1/apps/{}", app.id.0), &body).map(drop)
    }

    fn probe(&self, url: &str) -> Result<u16, Error> {
        self.client.probe(url)
    }

    fn declarations(&self, app: &App) -> Result<Vec<Declaration>, Error> {
        let path = format!("v1/apps/{}/accessibilityDeclarations", app.id.0);
        self.client
            .get_all(&path, &[])?
            .iter()
            .map(|d| {
                let attributes = d.get("attributes").and_then(Value::as_object).cloned().unwrap_or_default();
                let flags = attributes
                    .iter()
                    .filter_map(|(k, v)| v.as_bool().map(|b| (k.clone(), b)))
                    .collect::<BTreeMap<_, _>>();
                let others = attributes
                    .iter()
                    .filter(|(k, v)| !v.is_boolean() && *k != "deviceFamily" && *k != "state")
                    .map(|(k, v)| (k.clone(), v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string())))
                    .collect::<BTreeMap<_, _>>();
                Ok(Declaration {
                    others,
                    id: require(d, "/id", &path)?,
                    device_family: string(d, "/attributes/deviceFamily").unwrap_or_else(|| "?".into()),
                    state: string(d, "/attributes/state").unwrap_or_else(|| "?".into()),
                    flags,
                })
            })
            .collect()
    }

    fn publish_declaration(&self, id: &str, flags: &BTreeMap<String, bool>) -> Result<(), Error> {
        let mut attributes: Map<String, Value> = flags.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
        attributes.insert("publish".into(), json!(true));
        let body = json!({ "data": { "type": "accessibilityDeclarations", "id": id, "attributes": attributes } });
        self.client.patch(&format!("v1/accessibilityDeclarations/{id}"), &body).map(drop)
    }
}
