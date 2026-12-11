//! Le port `Events`, servi en HTTP — la ressource `appEvents`.
//!
//! Les noms de champs viennent de la spec OpenAPI 4.6.1
//! (`components.schemas.AppEvent*`).

use serde_json::{Map, Value, json};

use super::release::{item_holds, open_submission};
use super::{Asc, client, read_reservation, require, string};
use crate::domain::event::{AssetKind, Event, EventId, EventImage, EventSettings, EventTexts};
use crate::domain::port::Events;
use crate::domain::showcase::operations_fit;
use crate::domain::{App, Error, Locale, LocalizationId, Platform};

pub(crate) fn read_event(v: &Value, path: &str) -> Result<Event, Error> {
    Ok(Event {
        id: EventId(require(v, "/id", path)?),
        reference_name: string(v, "/attributes/referenceName").unwrap_or_default(),
        state: string(v, "/attributes/eventState").unwrap_or_else(|| "UNKNOWN".into()),
    })
}

pub(crate) fn read_event_image(v: &Value, path: &str) -> Result<EventImage, Error> {
    Ok(EventImage {
        id: require(v, "/id", path)?,
        kind: string(v, "/attributes/appEventAssetType").and_then(|code| AssetKind::from_apple(&code)),
        file_name: string(v, "/attributes/fileName").unwrap_or_default(),
        size: v
            .pointer("/attributes/fileSize")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or_default(),
        state: string(v, "/attributes/assetDeliveryState/state").unwrap_or_else(|| "UNKNOWN".into()),
    })
}

/// Les attributs d'un événement. Un champ absent du fichier n'est pas
/// envoyé : il ne doit pas effacer ce qui est en ligne.
pub(crate) fn event_attributes(s: &EventSettings) -> Map<String, Value> {
    let mut attributes = Map::new();
    attributes.insert("referenceName".into(), json!(s.reference_name));
    attributes.insert("badge".into(), json!(s.badge));
    attributes.insert("purpose".into(), json!(s.purpose));
    attributes.insert("priority".into(), json!(s.priority));
    attributes.insert("purchaseRequirement".into(), json!(s.purchase_requirement));
    let optional = [("deepLink", &s.deep_link), ("primaryLocale", &s.primary_locale)];
    for (name, value) in optional {
        if let Some(value) = value {
            attributes.insert(name.into(), json!(value));
        }
    }
    // Visible dès son début : `publishStart` pourrait l'annoncer jusqu'à
    // quatorze jours plus tôt, ce qu'aucune app servie ne demande.
    attributes.insert(
        "territorySchedules".into(),
        json!([{
            "territories": s.territories,
            "publishStart": s.start,
            "eventStart": s.start,
            "eventEnd": s.end,
        }]),
    );
    attributes
}

impl Events for Asc {
    fn events(&self, app: &App) -> Result<Vec<Event>, Error> {
        let path = format!("v1/apps/{}/appEvents", app.id.0);
        self.client.get_all(&path, &[("limit", "200")])?.iter().map(|e| read_event(e, &path)).collect()
    }

    fn territories(&self) -> Result<Vec<String>, Error> {
        let path = "v1/territories";
        self.client.get_all(path, &[("limit", "200")])?.iter().map(|t| require(t, "/id", path)).collect()
    }

    fn create_event(&self, app: &App, settings: &EventSettings) -> Result<EventId, Error> {
        let body = json!({ "data": {
            "type": "appEvents",
            "attributes": event_attributes(settings),
            "relationships": { "app": { "data": { "type": "apps", "id": app.id.0 } } }
        }});
        let path = "v1/appEvents";
        Ok(EventId(require(&self.client.post(path, &body)?, "/data/id", path)?))
    }

    fn update_event(&self, event: &EventId, settings: &EventSettings) -> Result<(), Error> {
        let body = json!({ "data": { "type": "appEvents", "id": event.0, "attributes": event_attributes(settings) } });
        self.client.patch(&format!("v1/appEvents/{}", event.0), &body).map(drop)
    }

    fn write_event_texts(&self, event: &EventId, locale: &Locale, texts: &EventTexts) -> Result<LocalizationId, Error> {
        let mut attributes = Map::new();
        attributes.insert("name".into(), json!(texts.name));
        attributes.insert("shortDescription".into(), json!(texts.short_description));
        attributes.insert("longDescription".into(), json!(texts.long_description));
        let list = format!("v1/appEvents/{}/localizations", event.0);
        match self.localization_id(&list, locale)? {
            Some(id) => {
                let body = json!({ "data": { "type": "appEventLocalizations", "id": id, "attributes": attributes } });
                self.client.patch(&format!("v1/appEventLocalizations/{id}"), &body)?;
                Ok(LocalizationId(id))
            }
            None => {
                attributes.insert("locale".into(), json!(locale.code()));
                let body = json!({ "data": {
                    "type": "appEventLocalizations",
                    "attributes": attributes,
                    "relationships": { "appEvent": { "data": { "type": "appEvents", "id": event.0 } } }
                }});
                let path = "v1/appEventLocalizations";
                Ok(LocalizationId(require(&self.client.post(path, &body)?, "/data/id", path)?))
            }
        }
    }

    fn event_images(&self, localization: &LocalizationId) -> Result<Vec<EventImage>, Error> {
        let path = format!("v1/appEventLocalizations/{}/appEventScreenshots", localization.0);
        self.client.get_all(&path, &[("limit", "200")])?.iter().map(|i| read_event_image(i, &path)).collect()
    }

    fn remove_event_image(&self, id: &str) -> Result<(), Error> {
        self.client.delete(&format!("v1/appEventScreenshots/{id}"))
    }

    fn upload_event_image(
        &self,
        localization: &LocalizationId,
        kind: AssetKind,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<(), Error> {
        let body = json!({ "data": {
            "type": "appEventScreenshots",
            "attributes": { "fileName": file_name, "fileSize": bytes.len(), "appEventAssetType": kind.apple_code() },
            "relationships": { "appEventLocalization": { "data": { "type": "appEventLocalizations", "id": localization.0 } } }
        }});
        let path = "v1/appEventScreenshots";
        let reservation = read_reservation(&self.client.post(path, &body)?, path)?;
        if !operations_fit(&reservation.operations, bytes.len()) {
            return Err(Error::UnreadableResponse {
                path: path.into(),
                cause: format!("upload plan does not fit {file_name}"),
            });
        }
        for op in &reservation.operations {
            self.client.upload(&op.method, &op.url, &op.headers, &bytes[op.offset..op.offset + op.length])?;
        }
        // **Sans empreinte MD5**, à l'inverse des captures de la fiche :
        // `AppEventScreenshotUpdateRequest` ne porte que `uploaded`.
        let body = json!({ "data": {
            "type": "appEventScreenshots",
            "id": reservation.image.0,
            "attributes": { "uploaded": true }
        }});
        self.client.patch(&format!("v1/appEventScreenshots/{}", reservation.image.0), &body).map(drop)
    }

    fn queue_event(&self, app: &App, platform: Platform, event: &EventId, send: bool) -> Result<String, Error> {
        // Les mêmes états et le même filtre que `submit_version` : c'est **sa**
        // soumission que l'événement doit rejoindre, pas une voisine.
        let path = "v1/reviewSubmissions";
        let all = self.client.get_all(path, &[("filter[app]", &app.id.0), ("limit", "200")])?;
        let (submission, state) =
            match open_submission(&all, platform, &["READY_FOR_REVIEW", "UNRESOLVED_ISSUES"], false) {
                Some(id) => {
                    let state = all
                        .iter()
                        .find(|s| string(s, "/id").as_deref() == Some(id.as_str()))
                        .and_then(|s| string(s, "/attributes/state"));
                    (id, state)
                }
                None => {
                    let body = json!({ "data": {
                        "type": "reviewSubmissions",
                        "attributes": { "platform": platform.apple_code() },
                        "relationships": { "app": { "data": { "type": "apps", "id": app.id.0 } } }
                    }});
                    let created = self.client.post(path, &body)?;
                    (require(&created, "/data/id", path)?, string(&created, "/data/attributes/state"))
                }
            };

        let items = self.client.get_all(
            &format!("v1/reviewSubmissions/{submission}/items"),
            &[("limit", "200"), client::ITEM_RELATIONS],
        )?;
        if !item_holds(&items, "appEvent", &event.0) {
            let body = json!({ "data": {
                "type": "reviewSubmissionItems",
                "relationships": {
                    "reviewSubmission": { "data": { "type": "reviewSubmissions", "id": submission } },
                    "appEvent": { "data": { "type": "appEvents", "id": event.0 } }
                }
            }});
            self.client.post("v1/reviewSubmissionItems", &body)?;
        }
        if !send {
            return Ok(state.unwrap_or_else(|| "READY_FOR_REVIEW".into()));
        }
        let body =
            json!({ "data": { "type": "reviewSubmissions", "id": submission, "attributes": { "submitted": true } } });
        let response = self.client.patch(&format!("v1/reviewSubmissions/{submission}"), &body)?;
        Ok(string(&response, "/data/attributes/state").unwrap_or_else(|| "SUBMITTED".into()))
    }

    fn withdraw_event(&self, app: &App, event: &EventId) -> Result<bool, Error> {
        let path = "v1/reviewSubmissions";
        let open = self.client.get_all(
            path,
            &[("filter[app]", &app.id.0), ("filter[state]", "READY_FOR_REVIEW,UNRESOLVED_ISSUES"), ("limit", "200")],
        )?;
        let mut withdrawn = false;
        for submission in open.iter().filter_map(|s| string(s, "/id")) {
            let items = self.client.get_all(
                &format!("v1/reviewSubmissions/{submission}/items"),
                &[("limit", "200"), client::ITEM_RELATIONS],
            )?;
            for item in items.iter().filter(|i| item_holds(std::slice::from_ref(i), "appEvent", &event.0)) {
                self.client.delete(&format!("v1/reviewSubmissionItems/{}", require(item, "/id", path)?))?;
                withdrawn = true;
            }
        }
        Ok(withdrawn)
    }

    fn delete_event(&self, event: &EventId) -> Result<(), Error> {
        self.client.delete(&format!("v1/appEvents/{}", event.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> EventSettings {
        EventSettings {
            reference_name: "Major update 1.2.0".into(),
            badge: "MAJOR_UPDATE".into(),
            deep_link: None,
            purpose: "APPROPRIATE_FOR_ALL_USERS".into(),
            priority: "NORMAL".into(),
            purchase_requirement: "NO_COST_ASSOCIATED".into(),
            primary_locale: Some("fr-FR".into()),
            territories: vec!["FRA".into()],
            start: "2026-12-14T00:00:00Z".into(),
            end: "2026-12-28T00:00:00Z".into(),
        }
    }

    #[test]
    fn an_absent_field_is_not_sent() {
        let attributes = event_attributes(&settings());
        assert_eq!(attributes["referenceName"], "Major update 1.2.0");
        assert_eq!(attributes["primaryLocale"], "fr-FR");
        assert!(!attributes.contains_key("deepLink"));
    }

    #[test]
    fn what_apple_demands_before_review_is_always_sent() {
        let attributes = event_attributes(&settings());
        assert_eq!(attributes["purpose"], "APPROPRIATE_FOR_ALL_USERS");
        assert_eq!(attributes["priority"], "NORMAL");
        assert_eq!(attributes["purchaseRequirement"], "NO_COST_ASSOCIATED");
    }

    #[test]
    fn the_schedule_names_its_territories_and_its_three_dates() {
        let attributes = event_attributes(&settings());
        assert_eq!(
            attributes["territorySchedules"],
            json!([{
                "territories": ["FRA"],
                "publishStart": "2026-12-14T00:00:00Z",
                "eventStart": "2026-12-14T00:00:00Z",
                "eventEnd": "2026-12-28T00:00:00Z",
            }])
        );
    }

    #[test]
    fn an_event_and_its_image_read_as_apple_writes_them() {
        let event = json!({"id":"e1","attributes":{"referenceName":"Major update 1.2.0","eventState":"DRAFT"}});
        let read = read_event(&event, "t").expect("événement");
        assert_eq!(
            (read.id, read.reference_name.as_str(), read.state.as_str()),
            (EventId("e1".into()), "Major update 1.2.0", "DRAFT")
        );

        let image = json!({"id":"i1","attributes":{"fileName":"card.png","fileSize":1234,
            "appEventAssetType":"EVENT_CARD","assetDeliveryState":{"state":"COMPLETE"}}});
        let read = read_event_image(&image, "t").expect("visuel");
        assert_eq!(read.kind, Some(AssetKind::Card));
        assert_eq!((read.file_name.as_str(), read.size, read.state.as_str()), ("card.png", 1234, "COMPLETE"));
    }

    #[test]
    fn an_image_of_an_unknown_slot_occupies_none() {
        let image = json!({"id":"i1","attributes":{"appEventAssetType":"EVENT_SOMETHING_NEW"}});
        let read = read_event_image(&image, "t").expect("visuel");
        assert_eq!((read.kind, read.state.as_str()), (None, "UNKNOWN"));
    }
}
