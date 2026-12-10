//! L'**adaptateur** App Store Connect — le port `AppStore`, servi en HTTP.
//!
//! Le seul endroit qui connaît la forme du JSON d'Apple (JSON:API : `data`,
//! `attributes`, `relationships`). Les fonctions `read_*` traduisent ce JSON
//! vers les types du domaine ; elles sont pures, et éprouvées plus bas sur
//! des réponses de la forme qu'Apple rend, sans réseau.
//!
//! ```text
//!   commands ──► domain::port::AppStore ◄── impl ── asc::Asc ──► Client ──► Apple
//! ```

pub mod client;
pub mod listing;
pub mod release;
pub mod token;

use serde_json::{Value, json};

use crate::domain::port::AppStore;
use crate::domain::showcase::{
    ExistingPlacement, Image, ImageId, ImageState, LibraryId, Placement, PlacementId, Reservation, UploadOperation,
};
use crate::domain::{
    App, AppId, Error, Localization, LocalizationId, Localizations, Platform, Version, VersionId, VersionState,
};
use client::Client;

pub struct Asc {
    pub client: Client,
}

// ── Lire le JSON d'Apple ─────────────────────────────────────────────────

pub(crate) fn string(v: &Value, pointer: &str) -> Option<String> {
    v.pointer(pointer).and_then(Value::as_str).map(str::to_owned)
}

/// Un champ obligatoire : son absence est une réponse illisible, nommée.
pub(crate) fn require(v: &Value, pointer: &str, path: &str) -> Result<String, Error> {
    string(v, pointer)
        .ok_or_else(|| Error::UnreadableResponse { path: path.to_owned(), cause: format!("missing `{pointer}`") })
}

pub fn read_app(v: &Value, path: &str) -> Result<App, Error> {
    Ok(App {
        id: AppId(require(v, "/id", path)?),
        name: string(v, "/attributes/name").unwrap_or_default(),
        bundle_id: string(v, "/attributes/bundleId").unwrap_or_default(),
        primary_locale: string(v, "/attributes/primaryLocale").and_then(|l| l.parse().ok()),
    })
}

pub fn read_version(v: &Value, path: &str) -> Result<Version, Error> {
    // `appVersionState` remplace `appStoreState`, déprécié — on lit le neuf
    // d'abord, l'ancien en secours, pour ne dépendre d'aucun des deux seul.
    let state = string(v, "/attributes/appVersionState")
        .or_else(|| string(v, "/attributes/appStoreState"))
        .unwrap_or_else(|| "UNKNOWN".into());
    Ok(Version {
        id: VersionId(require(v, "/id", path)?),
        number: string(v, "/attributes/versionString").unwrap_or_default(),
        platform: string(v, "/attributes/platform").and_then(|p| Platform::from_apple(&p)),
        state: VersionState(state),
        created: string(v, "/attributes/createdDate").unwrap_or_default(),
    })
}

pub fn read_localization(v: &Value, path: &str) -> Result<Localization, Error> {
    let code = require(v, "/attributes/locale", path)?;
    Ok(Localization { id: LocalizationId(require(v, "/id", path)?), locale: code.parse()? })
}

pub fn read_image(v: &Value, path: &str) -> Result<Image, Error> {
    Ok(Image {
        id: ImageId(require(v, "/id", path)?),
        file_name: string(v, "/attributes/fileName").unwrap_or_default(),
        state: ImageState(string(v, "/attributes/state").unwrap_or_else(|| "UNKNOWN".into())),
    })
}

pub fn read_reservation(v: &Value, path: &str) -> Result<Reservation, Error> {
    let unreadable = |cause: String| Error::UnreadableResponse { path: path.to_owned(), cause };
    let ops = v
        .pointer("/data/attributes/uploadOperations")
        .and_then(Value::as_array)
        .ok_or_else(|| unreadable("missing `uploadOperations`".into()))?;
    let operations = ops
        .iter()
        .map(|o| {
            let number = |key: &str| {
                o.get(key)
                    .and_then(Value::as_u64)
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| unreadable(format!("upload operation without `{key}`")))
            };
            let headers = o
                .get("requestHeaders")
                .and_then(Value::as_array)
                .map(|hs| hs.iter().filter_map(|h| Some((string(h, "/name")?, string(h, "/value")?))).collect())
                .unwrap_or_default();
            Ok(UploadOperation {
                method: string(o, "/method").unwrap_or_else(|| "PUT".into()),
                url: string(o, "/url").ok_or_else(|| unreadable("upload operation without `url`".into()))?,
                headers,
                offset: number("offset")?,
                length: number("length")?,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(Reservation { image: ImageId(require(v, "/data/id", path)?), operations })
}

// ── Le port, servi ───────────────────────────────────────────────────────

impl AppStore for Asc {
    fn apps(&self) -> Result<Vec<App>, Error> {
        let path = "v1/apps";
        self.client.get_all(path, &[("limit", "200")])?.iter().map(|a| read_app(a, path)).collect()
    }

    fn app(&self, bundle_id: &str) -> Result<App, Error> {
        let path = "v1/apps";
        let apps = self.client.get_all(path, &[("filter[bundleId]", bundle_id), ("limit", "200")])?;
        // Le filtre d'Apple n'est pas documenté comme exact : on compare
        // nous-mêmes, pour ne jamais prendre `com.x.widget` pour `com.x`.
        apps.iter()
            .map(|a| read_app(a, path))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .find(|a| a.bundle_id == bundle_id)
            .ok_or_else(|| Error::AppNotFound(bundle_id.to_owned()))
    }

    fn versions(&self, app: &App) -> Result<Vec<Version>, Error> {
        let path = format!("v1/apps/{}/appStoreVersions", app.id.0);
        self.client.get_all(&path, &[("limit", "200")])?.iter().map(|v| read_version(v, &path)).collect()
    }

    fn localizations(&self, version: &VersionId) -> Result<Localizations, Error> {
        let path = format!("v1/appStoreVersions/{}/appStoreVersionLocalizations", version.0);
        let items = self
            .client
            .get_all(&path, &[("limit", "200")])?
            .iter()
            .map(|l| read_localization(l, &path))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Localizations::new(items))
    }

    fn library(&self, app: &App) -> Result<LibraryId, Error> {
        let path = format!("v1/apps/{}/assetLibrary", app.id.0);
        let v = self.client.get(&path, &[])?;
        Ok(LibraryId(require(&v, "/data/id", &path)?))
    }

    fn images(&self, library: &LibraryId) -> Result<Vec<Image>, Error> {
        let path = format!("v1/appAssetLibraries/{}/images", library.0);
        self.client.get_all(&path, &[("limit", "200")])?.iter().map(|i| read_image(i, &path)).collect()
    }

    fn image(&self, id: &ImageId) -> Result<Image, Error> {
        let path = format!("v1/appAssetLibraryImages/{}", id.0);
        let v = self.client.get(&path, &[])?;
        read_image(v.get("data").unwrap_or(&Value::Null), &path)
    }

    fn reserve(&self, library: &LibraryId, file_name: &str, size: usize) -> Result<Reservation, Error> {
        let path = "v1/appAssetLibraryImages";
        // **`category` et `assetLibrary` : c'est Apple qui les a nommés**, dans
        // son 409 du 8 décembre 2026 — ni la référence ni la spec OpenAPI ne
        // les portent. On était parti avec `assetCategory` et
        // `appAssetLibrary`, devinés d'après des sources tierces.
        //
        // **Pas d'empreinte** (`sourceFileChecksum`) : contrairement aux
        // captures, cette API la refuse.
        let body = json!({
            "data": {
                "type": "appAssetLibraryImages",
                "attributes": { "fileName": file_name, "fileSize": size, "category": "CREATIVE_ASSETS" },
                "relationships": {
                    "assetLibrary": { "data": { "type": "appAssetLibraries", "id": library.0 } }
                }
            }
        });
        read_reservation(&self.client.post(path, &body)?, path)
    }

    fn upload(&self, op: &UploadOperation, bytes: &[u8]) -> Result<(), Error> {
        let end = op.offset.checked_add(op.length);
        let chunk = end.and_then(|end| bytes.get(op.offset..end)).ok_or_else(|| Error::UnreadableResponse {
            path: "upload operation".into(),
            cause: "Apple's upload range is outside the file".into(),
        })?;
        self.client.upload(&op.method, &op.url, &op.headers, chunk)
    }

    fn commit(&self, image: &ImageId) -> Result<(), Error> {
        // Sans empreinte, ici non plus — voir `reserve`.
        let body = json!({
            "data": { "type": "appAssetLibraryImages", "id": image.0, "attributes": { "uploaded": true } }
        });
        self.client.patch(&format!("v1/appAssetLibraryImages/{}", image.0), &body).map(drop)
    }

    fn place(&self, p: &Placement) -> Result<(), Error> {
        // **Deux relations, pas une.** Envoyer l'image seule fait répondre :
        // « The provided entity is missing a required combination of
        // fields » — sans lister les combinaisons. La liste des relations du
        // schéma `AppAssetLibraryPlacementCreateRequest`, si : ce qu'on place
        // (`image`), et OÙ on le place (`appStoreVersionLocalization`).
        let body = json!({
            "data": {
                "type": "appAssetLibraryPlacements",
                "attributes": { "placementType": p.kind.apple_code() },
                "relationships": {
                    "image": { "data": { "type": "appAssetLibraryImages", "id": p.image.0 } },
                    "appStoreVersionLocalization": {
                        "data": { "type": "appStoreVersionLocalizations", "id": p.localization.0 }
                    }
                }
            }
        });
        self.client.post("v1/appAssetLibraryPlacements", &body).map(drop)
    }

    fn placements(&self, image: &ImageId) -> Result<Vec<ExistingPlacement>, Error> {
        let path = format!("v1/appAssetLibraryImages/{}/placements", image.0);
        self.client
            .get_all(&path, &[("include", "appStoreVersionLocalization")])?
            .iter()
            .map(|p| {
                Ok(ExistingPlacement {
                    id: PlacementId(require(p, "/id", &path)?),
                    kind: string(p, "/attributes/placementType").unwrap_or_default(),
                    localization: string(p, "/relationships/appStoreVersionLocalization/data/id").map(LocalizationId),
                    state: string(p, "/attributes/state").unwrap_or_default(),
                })
            })
            .collect()
    }

    fn remove_placement(&self, id: &PlacementId) -> Result<(), Error> {
        self.client.delete(&format!("v1/appAssetLibraryPlacements/{}", id.0))
    }

    fn submit(&self, app: &App, platform: Platform, images: &[ImageId]) -> Result<String, Error> {
        // Apple n'accepte qu'une soumission ouverte par plateforme, et refuse
        // la seconde sans dire que la première existe : on la reprend.
        let path = format!("v1/apps/{}/reviewSubmissions", app.id.0);
        let open = self.client.get_all(&path, &[("limit", "200")])?.into_iter().find(|s| {
            string(s, "/attributes/state").as_deref() == Some("READY_FOR_REVIEW")
                && string(s, "/attributes/platform").as_deref() == Some(platform.apple_code())
        });
        let submission = match open {
            Some(s) => require(&s, "/id", &path)?,
            None => {
                let body = json!({
                    "data": {
                        "type": "reviewSubmissions",
                        "attributes": { "platform": platform.apple_code() },
                        "relationships": { "app": { "data": { "type": "apps", "id": app.id.0 } } }
                    }
                });
                require(&self.client.post("v1/reviewSubmissions", &body)?, "/data/id", "v1/reviewSubmissions")?
            }
        };

        // Ce qui y est déjà, pour ne pas déposer deux fois la même image. La
        // relation s'appelle `appAssetLibraryImage` (singulier) — une des dix-
        // sept relations possibles d'un `reviewSubmissionItem`.
        let items_path = format!("v1/reviewSubmissions/{submission}/items");
        let already: Vec<String> = self
            .client
            .get_all(&items_path, &[("limit", "200"), client::ITEM_RELATIONS])?
            .iter()
            .filter_map(|i| string(i, "/relationships/appAssetLibraryImage/data/id"))
            .collect();
        for image in images.iter().filter(|i| !already.contains(&i.0)) {
            let body = json!({
                "data": {
                    "type": "reviewSubmissionItems",
                    "relationships": {
                        "reviewSubmission": { "data": { "type": "reviewSubmissions", "id": submission } },
                        "appAssetLibraryImage": { "data": { "type": "appAssetLibraryImages", "id": image.0 } }
                    }
                }
            });
            self.client.post("v1/reviewSubmissionItems", &body)?;
        }

        let body = json!({
            "data": { "type": "reviewSubmissions", "id": submission, "attributes": { "submitted": true } }
        });
        let response = self.client.patch(&format!("v1/reviewSubmissions/{submission}"), &body)?;
        Ok(string(&response, "/data/attributes/state").unwrap_or_else(|| "SUBMITTED".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_reads_the_new_state_then_the_old() {
        let new = json!({"id":"1","attributes":{"versionString":"1.0.10","platform":"IOS",
            "appVersionState":"PREPARE_FOR_SUBMISSION","appStoreState":"PREPARE_FOR_SUBMISSION"}});
        let old = json!({"id":"2","attributes":{"versionString":"1.0.9","platform":"IOS",
            "appStoreState":"READY_FOR_SALE"}});
        assert_eq!(read_version(&new, "t").expect("v").state.0, "PREPARE_FOR_SUBMISSION");
        assert_eq!(read_version(&old, "t").expect("v").state.0, "READY_FOR_SALE");
        assert_eq!(read_version(&new, "t").expect("v").platform, Some(Platform::Ios));
    }

    #[test]
    fn a_reservation_reads_as_operations() {
        let v = json!({"data":{"id":"img-1","attributes":{"uploadOperations":[
            {"method":"PUT","url":"https://u/1","offset":0,"length":10,
             "requestHeaders":[{"name":"Content-Type","value":"image/png"}]},
            {"method":"PUT","url":"https://u/2","offset":10,"length":4,"requestHeaders":[]}
        ]}}});
        let r = read_reservation(&v, "t").expect("réservation");
        assert_eq!(r.image, ImageId("img-1".into()));
        assert_eq!(r.operations.len(), 2);
        assert_eq!(r.operations[0].headers, vec![("Content-Type".into(), "image/png".into())]);
        assert_eq!(r.operations[1].offset, 10);
    }

    #[test]
    fn a_reservation_without_operations_is_unreadable() {
        let v = json!({"data":{"id":"img-1","attributes":{}}});
        assert!(matches!(read_reservation(&v, "t"), Err(Error::UnreadableResponse { .. })));
    }

    #[test]
    fn a_localization_with_an_invalid_code_is_refused() {
        let v = json!({"id":"l","attributes":{"locale":"fr_FR"}});
        assert!(matches!(read_localization(&v, "t"), Err(Error::InvalidLocale(_))));
    }
}
