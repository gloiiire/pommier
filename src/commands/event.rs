//! `pommier event push` — l'événement in-app d'une version, depuis un
//! fichier du dépôt de l'app.
//!
//! | étape | |
//! |---|---|
//! | l'événement | créé, ou retrouvé par son nom de référence |
//! | les textes | par langue nommée |
//! | les visuels | carte 16:9 et page 9:16, renvoyés seulement s'ils ont changé |
//! | la revue | déposé dans la soumission ouverte ; `--submit` l'envoie, `--no-review` n'y touche pas |
//!
//! `pommier event delete` retire un événement **encore modifiable** — de la
//! soumission ouverte d'abord, puis d'App Store Connect.
//!
//! **Sans `--submit`, l'événement attend la version.** Apple n'accepte
//! qu'une soumission ouverte par plateforme : l'événement s'y dépose, et
//! `pommier submit`, lancé ensuite, la reprend et envoie les deux ensemble.

use std::path::{Path, PathBuf};

use serde_json::json;

use super::{Context, Outcome};
use crate::domain::event::{
    AssetKind, Day, EventFile, EventId, EventPlan, EventSettings, EventTexts, ImagePlan, check_image, plan_event,
    plan_image,
};
use crate::domain::port::{AppStore, Events};
use crate::domain::{App, Error, Locale, Platform};
use crate::ui::{Failure, Icon, line, sub_line};

pub struct EventRequest {
    pub file: PathBuf,
    pub version: String,
    pub platform: Platform,
    /// Le premier jour de l'événement, `AAAA-MM-JJ` [défaut : aujourd'hui +
    /// `starts_in_days`].
    pub start: Option<String>,
    pub submit: bool,
    /// Préparer l'événement sans toucher à aucune soumission.
    pub no_review: bool,
    /// Tout lire, tout dire, ne rien écrire.
    pub dry_run: bool,
}

/// Un visuel lu et mesuré, prêt à partir.
struct Visual {
    kind: AssetKind,
    file_name: String,
    bytes: Vec<u8>,
}

/// Les textes et les visuels d'une langue.
struct LocalizedEvent {
    locale: Locale,
    texts: EventTexts,
    visuals: Vec<Visual>,
}

fn read_visual(base: &Path, relative: &Path, kind: AssetKind) -> Result<Visual, Failure> {
    let path = base.join(relative);
    let bytes = std::fs::read(&path)
        .map_err(|e| Failure::new(format!("Cannot read {}", path.display())).reason(e.to_string()).code("usage"))?;
    check_image(kind, &bytes).map_err(|why| {
        Failure::new(format!("{} has the wrong size", path.display()))
            .reason(why)
            .hint("Apple would accept the upload, then leave the image failed without saying why")
            .code("invalid-event-file")
    })?;
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or(kind.label()).to_owned();
    Ok(Visual { kind, file_name, bytes })
}

/// Tout ce qui part, **lu avant toute requête** — un fichier manquant se dit
/// ici, pas après avoir créé la moitié de l'événement.
fn read_localized(file: &EventFile, base: &Path) -> Result<Vec<LocalizedEvent>, Failure> {
    file.locales
        .iter()
        .map(|(code, text)| {
            Ok(LocalizedEvent {
                locale: code.parse()?,
                texts: EventTexts {
                    name: text.name.clone(),
                    short_description: text.short_description.clone(),
                    long_description: text.long_description.clone(),
                },
                visuals: vec![
                    read_visual(base, &text.card, AssetKind::Card)?,
                    read_visual(base, &text.details, AssetKind::Details)?,
                ],
            })
        })
        .collect()
}

fn first_day(req: &EventRequest, file: &EventFile, today: Day) -> Result<Day, Failure> {
    match &req.start {
        None => Ok(today.plus(file.starts_in_days)),
        Some(text) => Day::parse(text).ok_or_else(|| {
            Failure::new(format!("`{text}` is not a date")).hint("--start 2026-12-14 (year-month-day)").code("usage")
        }),
    }
}

pub fn run(ctx: &Context, req: EventRequest) -> Result<Outcome, Failure> {
    let text = std::fs::read_to_string(&req.file)
        .map_err(|e| Failure::new(format!("Cannot read {}", req.file.display())).reason(e.to_string()).code("usage"))?;
    let file = EventFile::parse(&text, &req.version)?;
    if !file.applies_to(&req.version) {
        ctx.result(line(
            Icon::Warning,
            "Event",
            &file.reference_name,
            "Skipped",
            Some(&format!("{} is a patch release — events go out on x.y.0", req.version)),
        ));
        ctx.say(sub_line("always", "set \"when\": \"always\" in the event file to send one anyway"));
        ctx.emit(&json!({ "event": file.reference_name, "skipped": "patch-release" }));
        return Ok(Outcome::Done);
    }
    let start = first_day(&req, &file, Day::today())?;
    let base = req.file.parent().map(Path::to_path_buf).unwrap_or_default();
    let localized = read_localized(&file, &base)?;
    let store = ctx.store()?;
    let app = store.app(&ctx.bundle_id()?)?;
    run_with(ctx, &store, &app, &file, &req, start, &localized)
}

fn run_with(
    ctx: &Context,
    store: &impl Events,
    app: &App,
    file: &EventFile,
    req: &EventRequest,
    start: Day,
    localized: &[LocalizedEvent],
) -> Result<Outcome, Failure> {
    // Le 16 décembre 2026, Apple a refusé la mise en revue d'un événement sans
    // lien (ENTITY_ERROR.ATTRIBUTE.REQUIRED sur deepLink), alors que la création
    // l'avait accepté. Le refus tombe donc ici, avant la première écriture.
    if !req.no_review && file.deep_link.is_none() {
        return Err(Error::InvalidEventFile(
            "`deep_link` is missing: Apple refuses to review an event without one \
             (--no-review prepares it anyway)"
                .into(),
        )
        .into());
    }
    let name = &file.reference_name;
    let plan = plan_event(&store.events(app)?, name);
    if let EventPlan::Kept { state, .. } = &plan {
        ctx.result(line(Icon::Success, "Event", name, state, Some("already sent — left as it is")));
        ctx.emit(&json!({ "event": name, "kept": state }));
        return Ok(Outcome::Done);
    }

    let end = start.plus(file.duration_days);
    let territories = if file.territories.is_empty() { store.territories()? } else { file.territories.clone() };
    let settings = EventSettings {
        reference_name: name.clone(),
        badge: file.badge.clone(),
        deep_link: file.deep_link.clone(),
        purpose: file.purpose.clone(),
        priority: file.priority.clone(),
        purchase_requirement: file.purchase_requirement.clone(),
        primary_locale: file.primary_locale.clone(),
        territories,
        start: start.midnight_utc(),
        end: end.midnight_utc(),
    };
    let dates = format!("{} → {}, {} territories", start.date(), end.date(), settings.territories.len());

    if req.dry_run {
        return dry_run(ctx, file, req, &plan, &dates, localized);
    }

    let event: EventId = match plan {
        EventPlan::Update(id) => {
            store.update_event(&id, &settings)?;
            ctx.say(line(Icon::Success, "Event", name, "Updated", Some(&dates)));
            id
        }
        _ => {
            let id = store.create_event(app, &settings)?;
            ctx.say(line(Icon::Success, "Event", name, "Created", Some(&dates)));
            id
        }
    };

    let mut uploaded = 0;
    for l in localized {
        let localization = store.write_event_texts(&event, &l.locale, &l.texts)?;
        ctx.say(line(Icon::Success, "Texts", l.locale.code(), "Set", Some(&l.texts.name)));
        let present = store.event_images(&localization)?;
        for visual in &l.visuals {
            let slot = format!("{} {}", l.locale.code(), visual.kind.label());
            match plan_image(&present, visual.kind, &visual.file_name, visual.bytes.len()) {
                ImagePlan::Keep => {
                    ctx.say(line(Icon::Success, "Image", &slot, "Kept", Some(&visual.file_name)));
                }
                ImagePlan::Upload { remove } => {
                    for id in &remove {
                        store.remove_event_image(id)?;
                    }
                    store.upload_event_image(&localization, visual.kind, &visual.file_name, &visual.bytes)?;
                    ctx.say(line(Icon::Success, "Image", &slot, "Uploaded", Some(&visual.file_name)));
                    uploaded += 1;
                }
            }
        }
    }

    let state = if req.no_review {
        ctx.result(line(Icon::Success, "Review", name, "Untouched", Some("--no-review: no submission holds it")));
        None
    } else {
        let state = store.queue_event(app, req.platform, &event, req.submit)?;
        if req.submit {
            ctx.result(line(Icon::Success, "Review", name, &state, Some("submitted")));
        } else {
            ctx.result(line(Icon::Success, "Review", name, "Queued", Some("in the open submission, not sent")));
            ctx.say(sub_line("next", "pommier submit sends it with the version; --submit sends it alone"));
        }
        Some(state)
    };
    ctx.emit(&json!({
        "event": name,
        "id": event.0,
        "start": settings.start,
        "end": settings.end,
        "locales": localized.iter().map(|l| l.locale.code()).collect::<Vec<_>>(),
        "uploaded": uploaded,
        "submission": state,
        "submitted": req.submit,
    }));
    Ok(Outcome::Done)
}

fn dry_run(
    ctx: &Context,
    file: &EventFile,
    req: &EventRequest,
    plan: &EventPlan,
    dates: &str,
    localized: &[LocalizedEvent],
) -> Result<Outcome, Failure> {
    let would = |what: &str, detail: &str| ctx.result(line(Icon::Action, "Would", what, "→", Some(detail)));
    let how = if matches!(plan, EventPlan::Update(_)) { "update" } else { "create" };
    would(how, &format!("event {} ({}), {dates}", file.reference_name, file.badge));
    for l in localized {
        would("write", &format!("{} texts: {}", l.locale.code(), l.texts.name));
        for visual in &l.visuals {
            would(
                "upload",
                &format!("{} {}: {} — unless already there", l.locale.code(), visual.kind.label(), visual.file_name),
            );
        }
    }
    if !req.no_review {
        would(if req.submit { "submit" } else { "queue" }, &format!("the event for {} review", req.platform.label()));
    }
    ctx.say("\n dry run — nothing was changed".into());
    ctx.emit(&json!({
        "dry_run": true,
        "event": file.reference_name,
        "plan": how,
        "locales": localized.iter().map(|l| l.locale.code()).collect::<Vec<_>>(),
    }));
    Ok(Outcome::Done)
}

pub struct DeleteRequest {
    pub file: PathBuf,
    pub version: String,
    pub dry_run: bool,
}

pub fn delete(ctx: &Context, req: DeleteRequest) -> Result<Outcome, Failure> {
    let text = std::fs::read_to_string(&req.file)
        .map_err(|e| Failure::new(format!("Cannot read {}", req.file.display())).reason(e.to_string()).code("usage"))?;
    let file = EventFile::parse(&text, &req.version)?;
    let store = ctx.store()?;
    let app = store.app(&ctx.bundle_id()?)?;
    delete_with(ctx, &store, &app, &file.reference_name, req.dry_run)
}

fn delete_with(ctx: &Context, store: &impl Events, app: &App, name: &str, dry_run: bool) -> Result<Outcome, Failure> {
    match plan_event(&store.events(app)?, name) {
        EventPlan::Create => {
            ctx.result(line(Icon::Warning, "Event", name, "Absent", Some("nothing to delete")));
            ctx.emit(&json!({ "event": name, "deleted": false }));
        }
        // **Jamais un événement parti** : en revue, approuvé ou publié, il
        // est ce que les gens voient sur l'App Store.
        EventPlan::Kept { state, .. } => {
            return Err(Failure::new(format!("Event {name} is {state}"))
                .reason("only a draft, ready-for-review or rejected event can be deleted")
                .hint("cancel or archive it in App Store Connect")
                .code("event-locked"));
        }
        EventPlan::Update(id) if dry_run => {
            ctx.result(line(Icon::Action, "Would", "delete", "→", Some(&format!("event {name} ({})", id.0))));
            ctx.say("\n dry run — nothing was changed".into());
            ctx.emit(&json!({ "dry_run": true, "event": name, "id": id.0 }));
        }
        EventPlan::Update(id) => {
            if store.withdraw_event(app, &id)? {
                ctx.say(line(Icon::Success, "Review", name, "Withdrawn", Some("from the open submission")));
            }
            store.delete_event(&id)?;
            ctx.result(line(Icon::Success, "Event", name, "Deleted", None));
            ctx.emit(&json!({ "event": name, "id": id.0, "deleted": true }));
        }
    }
    Ok(Outcome::Done)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::config::{Config, File};
    use crate::domain::event::{Event, EventImage};
    use crate::domain::{AppId, Error, LocalizationId};

    const FILE: &str = r#"{"territories":["FRA"],"deep_link":"https://example.com/new","locales":{"fr-FR":{
        "name":"Version {version}","short_description":"Du nouveau","long_description":"Ce que la {version} apporte",
        "card":"card.png","details":"details.png"}}}"#;

    #[derive(Default)]
    struct Fake {
        events: Vec<Event>,
        images: Vec<EventImage>,
        calls: RefCell<Vec<String>>,
    }

    impl Fake {
        fn record(&self, call: impl Into<String>) {
            self.calls.borrow_mut().push(call.into());
        }
        fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }
    }

    impl Events for Fake {
        fn events(&self, _: &App) -> Result<Vec<Event>, Error> {
            Ok(self.events.clone())
        }
        fn territories(&self) -> Result<Vec<String>, Error> {
            self.record("territories");
            Ok(vec!["FRA".into(), "USA".into()])
        }
        fn create_event(&self, _: &App, s: &EventSettings) -> Result<EventId, Error> {
            self.record(format!("create {} {}→{} {}", s.reference_name, s.start, s.end, s.territories.join(",")));
            Ok(EventId("new".into()))
        }
        fn update_event(&self, event: &EventId, _: &EventSettings) -> Result<(), Error> {
            self.record(format!("update {}", event.0));
            Ok(())
        }
        fn write_event_texts(&self, event: &EventId, locale: &Locale, t: &EventTexts) -> Result<LocalizationId, Error> {
            self.record(format!("texts {} {} {}", event.0, locale.code(), t.name));
            Ok(LocalizationId("loc".into()))
        }
        fn event_images(&self, _: &LocalizationId) -> Result<Vec<EventImage>, Error> {
            Ok(self.images.clone())
        }
        fn remove_event_image(&self, id: &str) -> Result<(), Error> {
            self.record(format!("remove {id}"));
            Ok(())
        }
        fn upload_event_image(&self, _: &LocalizationId, kind: AssetKind, name: &str, _: &[u8]) -> Result<(), Error> {
            self.record(format!("upload {} {name}", kind.label()));
            Ok(())
        }
        fn queue_event(&self, _: &App, _: Platform, event: &EventId, send: bool) -> Result<String, Error> {
            self.record(format!("queue {} send={send}", event.0));
            Ok(if send { "WAITING_FOR_REVIEW".into() } else { "READY_FOR_REVIEW".into() })
        }
        fn withdraw_event(&self, _: &App, event: &EventId) -> Result<bool, Error> {
            self.record(format!("withdraw {}", event.0));
            Ok(true)
        }
        fn delete_event(&self, event: &EventId) -> Result<(), Error> {
            self.record(format!("delete {}", event.0));
            Ok(())
        }
    }

    fn context() -> Context {
        Context {
            app_flag: None,
            json: false,
            quiet: true,
            verbose: false,
            config: Config { dir: std::env::temp_dir(), file: File::default() },
        }
    }

    fn app() -> App {
        App { id: AppId("app".into()), name: "T".into(), bundle_id: "com.example.T".into(), primary_locale: None }
    }

    fn request(submit: bool, dry_run: bool) -> EventRequest {
        EventRequest {
            file: PathBuf::from("event.json"),
            version: "1.2.0".into(),
            platform: Platform::Ios,
            start: None,
            submit,
            no_review: false,
            dry_run,
        }
    }

    fn localized(file: &EventFile) -> Vec<LocalizedEvent> {
        file.locales
            .iter()
            .map(|(code, text)| LocalizedEvent {
                locale: code.parse().expect("code de test valide"),
                texts: EventTexts {
                    name: text.name.clone(),
                    short_description: text.short_description.clone(),
                    long_description: text.long_description.clone(),
                },
                visuals: vec![
                    Visual { kind: AssetKind::Card, file_name: "card.png".into(), bytes: vec![0; 10] },
                    Visual { kind: AssetKind::Details, file_name: "details.png".into(), bytes: vec![0; 20] },
                ],
            })
            .collect()
    }

    fn push(fake: &Fake, json: &str, req: &EventRequest) -> Vec<String> {
        let file = EventFile::parse(json, &req.version).expect("fichier valide");
        let start = Day::parse("2026-12-14").expect("date valide");
        run_with(&context(), fake, &app(), &file, req, start, &localized(&file)).expect("la commande aboutit");
        fake.calls()
    }

    fn image(id: &str, kind: AssetKind, name: &str, size: usize) -> EventImage {
        EventImage { id: id.into(), kind: Some(kind), file_name: name.into(), size, state: "COMPLETE".into() }
    }

    #[test]
    fn a_new_event_is_created_filled_and_queued_without_being_sent() {
        let calls = push(&Fake::default(), FILE, &request(false, false));
        assert_eq!(
            calls,
            [
                "create Major update 1.2.0 2026-12-14T00:00:00Z→2026-12-28T00:00:00Z FRA",
                "texts new fr-FR Version 1.2.0",
                "upload card card.png",
                "upload details details.png",
                "queue new send=false",
            ]
        );
    }

    #[test]
    fn a_second_pass_updates_the_draft_and_sends_no_image_again() {
        let fake = Fake {
            events: vec![Event {
                id: EventId("e1".into()),
                reference_name: "Major update 1.2.0".into(),
                state: "READY_FOR_REVIEW".into(),
            }],
            images: vec![
                image("c", AssetKind::Card, "card.png", 10),
                image("d", AssetKind::Details, "details.png", 20),
            ],
            ..Fake::default()
        };
        let calls = push(&fake, FILE, &request(true, false));
        assert_eq!(calls, ["update e1", "texts e1 fr-FR Version 1.2.0", "queue e1 send=true"]);
    }

    #[test]
    fn a_changed_image_replaces_the_one_in_its_slot_only() {
        let fake = Fake {
            images: vec![
                image("c", AssetKind::Card, "old-card.png", 10),
                image("d", AssetKind::Details, "details.png", 20),
            ],
            ..Fake::default()
        };
        let calls = push(&fake, FILE, &request(false, false));
        assert_eq!(calls[2..4], ["remove c", "upload card card.png"]);
        assert!(!calls.iter().any(|c| c == "remove d" || c.starts_with("upload details")));
    }

    #[test]
    fn an_event_already_in_review_is_left_alone() {
        let fake = Fake {
            events: vec![Event {
                id: EventId("e1".into()),
                reference_name: "Major update 1.2.0".into(),
                state: "WAITING_FOR_REVIEW".into(),
            }],
            ..Fake::default()
        };
        assert!(push(&fake, FILE, &request(true, false)).is_empty());
    }

    #[test]
    fn no_review_prepares_the_event_and_touches_no_submission() {
        let req = EventRequest { no_review: true, ..request(true, false) };
        let calls = push(&Fake::default(), FILE, &req);
        assert_eq!(calls.len(), 4, "{calls:?}");
        assert!(!calls.iter().any(|c| c.starts_with("queue")));
    }

    const WITHOUT_LINK: &str = r#"{"locales":{"fr-FR":{
        "name":"N","short_description":"S","long_description":"L",
        "card":"card.png","details":"details.png"}}}"#;

    #[test]
    fn an_event_without_a_link_is_refused_before_any_call_to_apple() {
        let fake = Fake::default();
        let file = EventFile::parse(WITHOUT_LINK, "1.2.0").expect("fichier valide");
        let start = Day::parse("2026-12-14").expect("date valide");
        let failure = run_with(&context(), &fake, &app(), &file, &request(false, false), start, &localized(&file))
            .expect_err("Apple refuserait la revue");
        assert_eq!(failure.code, Some("invalid-event-file"));
        assert!(fake.calls().is_empty(), "{:?}", fake.calls());
    }

    #[test]
    fn without_review_an_event_needs_no_link() {
        let req = EventRequest { no_review: true, ..request(false, false) };
        let calls = push(&Fake::default(), WITHOUT_LINK, &req);
        assert!(!calls.is_empty());
    }

    fn named(state: &str) -> Fake {
        Fake {
            events: vec![Event { id: EventId("e1".into()), reference_name: "N".into(), state: state.into() }],
            ..Fake::default()
        }
    }

    #[test]
    fn a_draft_is_withdrawn_from_review_then_deleted() {
        let fake = named("READY_FOR_REVIEW");
        delete_with(&context(), &fake, &app(), "N", false).expect("supprimé");
        assert_eq!(fake.calls(), ["withdraw e1", "delete e1"]);
    }

    #[test]
    fn an_event_that_left_for_review_is_never_deleted() {
        for state in ["WAITING_FOR_REVIEW", "IN_REVIEW", "APPROVED", "PUBLISHED"] {
            let fake = named(state);
            let refused = delete_with(&context(), &fake, &app(), "N", false).expect_err("refusé");
            assert_eq!(refused.code, Some("event-locked"), "{state}");
            assert!(fake.calls().is_empty(), "{state}");
        }
    }

    #[test]
    fn deleting_an_absent_event_or_in_a_dry_run_writes_nothing() {
        let fake = named("DRAFT");
        delete_with(&context(), &fake, &app(), "another name", false).expect("absent");
        delete_with(&context(), &fake, &app(), "N", true).expect("essai");
        assert!(fake.calls().is_empty());
    }

    #[test]
    fn a_dry_run_writes_nothing() {
        assert!(push(&Fake::default(), FILE, &request(true, true)).is_empty());
    }

    #[test]
    fn without_named_territories_the_event_goes_everywhere() {
        let everywhere = FILE.replace(r#""territories":["FRA"],"#, "");
        let calls = push(&Fake::default(), &everywhere, &request(false, false));
        assert_eq!(calls[0], "territories");
        assert!(calls[1].ends_with(" FRA,USA"), "{}", calls[1]);
    }

    #[test]
    fn the_first_day_is_the_flag_or_today_plus_the_delay() {
        let file = EventFile::parse(FILE, "1.2.0").expect("fichier valide");
        let today = Day::parse("2026-12-11").expect("date valide");
        assert_eq!(first_day(&request(false, false), &file, today).expect("défaut").date(), "2026-12-14");
        let dated = EventRequest { start: Some("2027-01-05".into()), ..request(false, false) };
        assert_eq!(first_day(&dated, &file, today).expect("drapeau").date(), "2027-01-05");
        let wrong = EventRequest { start: Some("05/01/2027".into()), ..request(false, false) };
        assert!(first_day(&wrong, &file, today).is_err());
    }
}
