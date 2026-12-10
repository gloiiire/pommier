//! `pommier assets` — la vitrine dans l'Asset Library : téléverser, placer,
//! envoyer en revue. Le port de `bibliotheque.py`.
//!
//! ## L'ordre, et pourquoi
//!
//! ```text
//!   1. valider les fichiers              local, rien n'est parti
//!   2. résoudre version + localisations  lecture — échoue ICI si fr-FR manque
//!   3. téléverser ce qui manque          écriture
//!   4. placer                            écriture
//!   5. envoyer en revue (--submit)       écriture
//! ```
//!
//! **Tout refus prévisible arrive avant la première écriture.** Une locale
//! absente, une version introuvable, un fichier illisible : rien n'est
//! téléversé à moitié pour être ensuite incapable de le placer. C'est
//! l'inverse des « trois runs verts qui n'avaient rien posé » d'ONT : là, le
//! script rendait zéro faute de version modifiable.
//!
//! ## Différence assumée avec `bibliotheque.py`
//!
//! Le script Python rendait **toujours** zéro (« une vitrine manquante est une
//! ligne de journal, pas un binaire refusé »). pommier échoue honnêtement ;
//! c'est au workflow de dire qu'il tolère cet échec (`continue-on-error:
//! true`). La décision reste la même, mais elle est écrite là où on la lit,
//! au lieu d'être cachée dans l'outil.

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use super::{Context, Outcome};
use crate::domain::port::AppStore;
use crate::domain::showcase::{
    Decision, ImageFamily, ImageId, LibraryId, Placement, PlacementKind, decide, is_slot_taken, operations_fit,
};
use crate::domain::{App, Error, Locale, Localization, Platform, editable_version};
use crate::errors::render_details;
use crate::ui::{Failure, Icon, Spinner, duration, empty, line, sub_line};

/// L'attente du traitement d'une image : vingt tours de six secondes, comme
/// `bibliotheque.py`. Au-delà, l'image n'est pas perdue — elle est chez Apple.
const POLL_ROUNDS: u32 = 20;
const POLL_PAUSE: Duration = Duration::from_secs(6);

// ── assets status ────────────────────────────────────────────────────────

pub fn status(ctx: &Context, platform: Platform) -> Result<Outcome, Failure> {
    let store = ctx.store()?;
    let app = store.app(&ctx.bundle_id()?)?;
    let library = store.library(&app)?;
    let mut images = store.images(&library)?;
    images.sort_by(|a, b| a.file_name.cmp(&b.file_name));

    ctx.result(line(Icon::Item, "Library", &app.name, &library.0, None));
    if images.is_empty() {
        ctx.result(empty("No image in the Asset Library", "pommier assets push --header <file.png>"));
    }
    // **Une ligne par nom de fichier**, pas par image : la bibliothèque
    // d'ONT porte huit `01.png`, et trente-cinq lignes de `✓` ne se lisent
    // pas. L'état montré est celui de l'image qu'un `push` réutiliserait ;
    // les autres sont comptées à côté. `--json` garde la liste complète.
    let mut by_name: std::collections::BTreeMap<&str, Vec<&crate::domain::showcase::Image>> = Default::default();
    for i in &images {
        by_name.entry(i.file_name.as_str()).or_default().push(i);
    }
    for (name, same) in &by_name {
        let best = same.iter().filter_map(|i| i.state.family().reuse_rank().map(|r| (r, *i))).min_by_key(|(r, _)| *r);
        let (icon, status) = match best {
            Some((_, i)) => match i.state.family() {
                ImageFamily::Submitted | ImageFamily::Ready => (Icon::Success, i.state.0.clone()),
                ImageFamily::InTransit => (Icon::Action, i.state.0.clone()),
                _ => (Icon::Warning, i.state.0.clone()),
            },
            None => (Icon::Item, "Retired".to_owned()),
        };
        let detail = (same.len() > 1).then(|| {
            let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
            for i in same.iter() {
                *counts.entry(i.state.0.as_str()).or_default() += 1;
            }
            let parts: Vec<String> = counts.iter().map(|(state, n)| format!("{n} {state}")).collect();
            format!("×{} · {}", same.len(), parts.join(", "))
        });
        ctx.result(line(icon, "Image", name, &status, detail.as_deref()));
    }

    // Où une image se poserait **maintenant** — la question qui manquait à
    // trois runs d'ONT. Une absence ici n'est pas une erreur de `status`.
    let versions = store.versions(&app)?;
    let target = match editable_version(&versions, platform) {
        Ok(v) => {
            let codes = store.localizations(&v.id)?.codes();
            let list = codes.iter().map(Locale::code).collect::<Vec<_>>().join(", ");
            ctx.result(line(Icon::Action, "Version", &v.number, "Editable", Some(platform.label())));
            ctx.result(sub_line("locales", if list.is_empty() { "none" } else { &list }));
            json!({ "number": v.number, "id": v.id.0, "locales": codes.iter().map(|l| l.code().to_owned()).collect::<Vec<_>>() })
        }
        Err(Error::NoEditableVersion(_)) => {
            ctx.result(line(Icon::Warning, "Version", "—", "None editable", Some(platform.label())));
            ctx.say(sub_line("means", "placements cannot be set until the next version exists"));
            Value::Null
        }
        Err(e) => return Err(e.into()),
    };

    ctx.emit(&json!({
        "library": library.0,
        "images": images.iter().map(|i| json!({ "id": i.id.0, "file_name": i.file_name, "state": i.state.0 })).collect::<Vec<_>>(),
        "editable_version": target,
    }));
    Ok(Outcome::Done)
}

// ── assets push ──────────────────────────────────────────────────────────

/// Ce que l'utilisateur a demandé, tel que la CLI l'a lu.
pub struct PushRequest {
    pub header: Option<PathBuf>,
    pub search: Option<PathBuf>,
    /// Des images à verser à la bibliothèque **sans** placement (comme
    /// `universelle-5244x2950.png` d'ONT, qu'aucun type ne désigne).
    pub extra: Vec<PathBuf>,
    pub locales: Vec<String>,
    pub all_locales: bool,
    pub platform: Platform,
    pub upload_only: bool,
    pub submit: bool,
    pub dry_run: bool,
}

/// Un fichier à pousser, validé.
struct Asset {
    path: PathBuf,
    file_name: String,
    kind: Option<PlacementKind>,
}

/// Étape 1 — tout ce qui se vérifie sans réseau.
fn validate(req: &PushRequest) -> Result<Vec<Asset>, Failure> {
    let mut assets = Vec::new();
    let roles = [(&req.header, Some(PlacementKind::Header)), (&req.search, Some(PlacementKind::SearchResults))];
    for (path, kind) in roles {
        if let Some(p) = path {
            assets.push(asset(p, kind)?);
        }
    }
    for p in &req.extra {
        assets.push(asset(p, None)?);
    }
    if assets.is_empty() {
        return Err(Failure::new("Nothing to push")
            .hint("pommier assets push --header header.png --search search.png")
            .code("usage"));
    }
    // La bibliothèque déduplique **par nom de fichier** : deux chemins de
    // même nom deviendraient une seule image, sans qu'on sache laquelle.
    for (i, a) in assets.iter().enumerate() {
        if assets[..i].iter().any(|b| b.file_name == a.file_name) {
            return Err(Failure::new(format!("Two files are named {}", a.file_name))
                .reason("the Asset Library tells images apart by file name")
                .hint("rename one of them")
                .code("usage"));
        }
    }
    Ok(assets)
}

fn asset(path: &Path, kind: Option<PlacementKind>) -> Result<Asset, Failure> {
    let meta = std::fs::metadata(path)
        .map_err(|e| Failure::new(format!("Cannot read {}", path.display())).reason(e.to_string()).code("usage"))?;
    if !meta.is_file() {
        return Err(Failure::new(format!("{} is not a file", path.display())).code("usage"));
    }
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    if !matches!(ext.as_deref(), Some("png" | "jpg" | "jpeg")) {
        return Err(Failure::new(format!("{} is not a PNG or JPEG", path.display()))
            .reason("the Asset Library takes PNG and JPEG images")
            .code("usage"));
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| Failure::new(format!("{} has no usable file name", path.display())).code("usage"))?
        .to_owned();
    Ok(Asset { path: path.to_owned(), file_name, kind })
}

/// Étape 2 — les localisations visées, **par nom**, avec la version.
///
/// Sans `--locale` ni `--all-locales`, on prend la **langue principale de
/// l'app** : un nom qu'Apple porte, pas un rang — et on l'imprime.
fn targets(
    ctx: &Context,
    store: &impl AppStore,
    app: &App,
    req: &PushRequest,
) -> Result<(String, Vec<Localization>), Failure> {
    let versions = store.versions(app)?;
    let version = editable_version(&versions, req.platform)?;
    let localizations = store.localizations(&version.id)?;

    let chosen: Vec<Localization> = if req.all_locales {
        localizations.all().into_iter().cloned().collect()
    } else {
        let wanted: Vec<Locale> = if req.locales.is_empty() {
            let primary = app.primary_locale.clone().ok_or_else(|| {
                Failure::new("No locale given, and the app declares no primary locale")
                    .hint("pass --locale fr-FR (or --all-locales)")
                    .code("usage")
            })?;
            ctx.say(sub_line("locale", &format!("{primary} — the app's primary locale (pass --locale to change)")));
            vec![primary]
        } else {
            req.locales.iter().map(|l| l.parse()).collect::<Result<_, Error>>()?
        };
        wanted.iter().map(|l| localizations.by_code(l).cloned()).collect::<Result<_, Error>>()?
    };
    Ok((version.number.clone(), chosen))
}

/// Étape 3 — une image, de bout en bout : réserver, pousser, confirmer,
/// attendre. Rend l'identifiant et la famille d'état d'arrivée.
fn upload(store: &impl AppStore, library: &LibraryId, a: &Asset) -> Result<(ImageId, ImageFamily), Failure> {
    let bytes = std::fs::read(&a.path)
        .map_err(|e| Failure::new(format!("Cannot read {}", a.path.display())).reason(e.to_string()))?;
    let reservation = store.reserve(library, &a.file_name, bytes.len())?;
    // Vérifié **avant** le premier octet : un découpage hors du fichier
    // paniquerait au milieu du téléversement.
    if !operations_fit(&reservation.operations, bytes.len()) {
        return Err(Failure::new(format!("Apple's upload plan does not fit {}", a.file_name))
            .reason(format!("{} operations for {} bytes", reservation.operations.len(), bytes.len()))
            .code("unreadable-response"));
    }
    for op in &reservation.operations {
        store.upload(op, &bytes)?;
    }
    store.commit(&reservation.image)?;

    // **On attend l'état, on ne le suppose pas.** Une image restée en
    // `UPLOAD_COMPLETE` n'apparaît nulle part, et rien ne le dit.
    for round in 0..POLL_ROUNDS {
        let family = store.image(&reservation.image)?.state.family();
        if family != ImageFamily::InTransit {
            return Ok((reservation.image, family));
        }
        if round + 1 < POLL_ROUNDS {
            thread::sleep(POLL_PAUSE);
        }
    }
    Ok((reservation.image, ImageFamily::InTransit))
}

pub fn push(ctx: &Context, req: PushRequest) -> Result<Outcome, Failure> {
    // ── 1. Local — avant même de lire les identifiants
    let assets = validate(&req)?;
    push_with(ctx, &ctx.store()?, &req, &assets)
}

/// Générique sur le port : les épreuves y branchent un faux `AppStore`.
fn push_with(ctx: &Context, store: &impl AppStore, req: &PushRequest, assets: &[Asset]) -> Result<Outcome, Failure> {
    let wants_placement = assets.iter().any(|a| a.kind.is_some()) && !req.upload_only;

    // ── 2. Lecture
    let app = store.app(&ctx.bundle_id()?)?;
    ctx.say(line(Icon::Item, "App", &app.name, &app.bundle_id, None));
    let (version, localizations) = if wants_placement {
        let (number, locs) = targets(ctx, store, &app, req)?;
        let codes = locs.iter().map(|l| l.locale.code()).collect::<Vec<_>>().join(", ");
        ctx.say(line(
            Icon::Action,
            "Version",
            &number,
            "Editable",
            Some(&format!("{} · {codes}", req.platform.label())),
        ));
        (Some(number), locs)
    } else {
        (None, Vec::new())
    };
    let library = store.library(&app)?;
    let present = store.images(&library)?;

    if req.dry_run {
        return dry_run(ctx, assets, &present, version.as_deref(), &localizations);
    }

    // ── 3. Téléverser ce qui manque
    let mut images: Vec<(String, ImageId, Option<PlacementKind>, ImageFamily)> = Vec::new();
    let mut report_files = Vec::new();
    for a in assets {
        match decide(&present, &a.file_name) {
            Decision::Reuse(id) => {
                let state = present.iter().find(|i| i.id == id).map(|i| i.state.clone());
                let family = state.as_ref().map(|s| s.family()).unwrap_or(ImageFamily::Unknown);
                let shown = state.map(|s| s.0).unwrap_or_default();
                ctx.say(line(Icon::Success, "Image", &a.file_name, "Already there", Some(&shown)));
                report_files.push(json!({ "file": a.file_name, "id": id.0, "action": "reused", "state": shown }));
                images.push((a.file_name.clone(), id, a.kind, family));
            }
            Decision::Upload => {
                let spinner = (!ctx.json && !ctx.quiet).then(|| Spinner::launch(format!("Uploading {}", a.file_name)));
                let result = upload(store, &library, a);
                let took = spinner.map(Spinner::stop);
                let (id, family) = result?;
                let took = took.map(duration).unwrap_or_default();
                if family == ImageFamily::InTransit {
                    ctx.say(line(Icon::Warning, "Image", &a.file_name, "Still processing", Some(&took)));
                    ctx.say(sub_line("means", "Apple has it; check the Asset Library in a few minutes"));
                } else if family == ImageFamily::Rejected {
                    return Err(Failure::new(format!("Apple rejected {}", a.file_name))
                        .reason("the image failed Apple's processing — wrong size or format?")
                        .code("apple-refused"));
                } else {
                    ctx.say(line(Icon::Success, "Image", &a.file_name, "Uploaded", Some(&took)));
                }
                report_files.push(json!({ "file": a.file_name, "id": id.0, "action": "uploaded" }));
                images.push((a.file_name.clone(), id, a.kind, family));
            }
        }
    }

    // ── 4. Placer — une ligne par placement, la locale **nommée**
    //
    // Un échec n'arrête pas les suivants : chaque placement est indépendant,
    // et le rapport doit dire lesquels ont pris. L'état de l'image ne compte
    // pas — Apple accepte un placement sur une image déjà `APPROVED` (run
    // ONT 48425475873).
    let mut placements = Vec::new();
    let mut failed = 0usize;
    if wants_placement {
        for (file_name, id, kind, _) in &images {
            let Some(kind) = kind else { continue };
            for loc in &localizations {
                let placement = Placement { image: id.clone(), kind: *kind, localization: loc.id.clone() };
                match place_idempotent(store, &present, &placement) {
                    Ok(outcome) => {
                        let (status, was) = match &outcome {
                            Placed::Set => ("Set", None),
                            Placed::AlreadyThere => ("Already placed", None),
                            Placed::Replaced(old) => ("Replaced", Some(old.as_str())),
                        };
                        let detail = match was {
                            Some(old) => format!("{} · {file_name} (was {old})", loc.locale),
                            None => format!("{} · {file_name}", loc.locale),
                        };
                        ctx.say(line(Icon::Success, "Placement", kind.apple_code(), status, Some(&detail)));
                        placements.push(json!({
                            "file": file_name, "kind": kind.apple_code(), "locale": loc.locale.code(),
                            "ok": true, "action": status, "replaced": was,
                        }));
                    }
                    Err(e) => {
                        failed += 1;
                        let detail = match &e {
                            Error::Apple { status, details, raw, .. } => {
                                let d = render_details(details);
                                format!("{status} · {}", if d.is_empty() { raw.trim().to_owned() } else { d })
                            }
                            other => crate::errors::translate(other).what,
                        };
                        ctx.result(line(
                            Icon::Failure,
                            "Placement",
                            kind.apple_code(),
                            "Refused",
                            Some(&format!("{} · {file_name}", loc.locale)),
                        ));
                        // **En entier, sur ses propres lignes** : c'est la
                        // seule source qui nomme le champ fautif.
                        for l in detail.lines() {
                            ctx.result(format!("      {l}"));
                        }
                        placements.push(json!({
                            "file": file_name, "kind": kind.apple_code(), "locale": loc.locale.code(),
                            "ok": false, "error": detail,
                        }));
                    }
                }
            }
        }
    } else if req.upload_only && assets.iter().any(|a| a.kind.is_some()) {
        ctx.say(sub_line("placed", "nothing — --upload-only"));
    }

    // ── 5. Envoyer en revue ce qui ne l'est pas encore
    let mut submitted = Value::Null;
    if req.submit {
        let ready: Vec<ImageId> =
            images.iter().filter(|(_, _, _, f)| *f == ImageFamily::Ready).map(|(_, id, _, _)| id.clone()).collect();
        if ready.is_empty() {
            ctx.say(line(Icon::Success, "Review", "—", "Nothing new to send", None));
        } else {
            let state = store.submit(&app, req.platform, &ready)?;
            ctx.say(line(Icon::Success, "Review", &format!("{} image(s)", ready.len()), "Submitted", Some(&state)));
            submitted = json!({ "images": ready.iter().map(|i| i.0.clone()).collect::<Vec<_>>(), "state": state });
        }
    }

    ctx.emit(&json!({
        "version": version,
        "files": report_files,
        "placements": placements,
        "submitted": submitted,
    }));

    if failed > 0 {
        return Err(Failure::new(format!("{failed} placement(s) refused by Apple"))
            .reason("see Apple's answer under each ✗ above")
            .hint("the images are in the Asset Library; fix the cause and run the same command again")
            .code("apple-refused"));
    }
    Ok(Outcome::Done)
}

/// Ce qu'un placement a donné.
#[derive(Debug, PartialEq, Eq)]
enum Placed {
    Set,
    /// La même image occupait déjà la place : rien à faire. C'est ce qui rend
    /// `push` rejouable — un deuxième passage ne doit pas échouer.
    AlreadyThere,
    /// Une autre image occupait la place ; son placement a été retiré.
    Replaced(String),
}

/// Poser, et sur « place déjà prise » (`SLOT_TAKEN`), regarder qui l'occupe.
///
/// Apple ne lit pas la collection des placements, seulement image par image :
/// on interroge donc les images vivantes de la bibliothèque, et l'on ne
/// supprime que **le** placement qui occupe exactement ce type sur cette
/// localisation.
fn place_idempotent(
    store: &impl AppStore,
    present: &[crate::domain::showcase::Image],
    p: &Placement,
) -> Result<Placed, Error> {
    let refusal = match store.place(p) {
        Ok(()) => return Ok(Placed::Set),
        Err(e) if is_slot_taken(&e) => e,
        Err(e) => return Err(e),
    };
    if store.placements(&p.image)?.iter().any(|e| e.occupies(p.kind, &p.localization)) {
        return Ok(Placed::AlreadyThere);
    }
    let others = present.iter().filter(|i| i.id != p.image && i.state.family().reuse_rank().is_some());
    for image in others {
        if let Some(old) = store.placements(&image.id)?.into_iter().find(|e| e.occupies(p.kind, &p.localization)) {
            store.remove_placement(&old.id)?;
            store.place(p)?;
            return Ok(Placed::Replaced(image.file_name.clone()));
        }
    }
    // Personne de visible n'occupe la place : on rend le refus d'Apple tel quel.
    Err(refusal)
}

/// `--dry-run` : ce qui serait fait, sans rien écrire.
fn dry_run(
    ctx: &Context,
    assets: &[Asset],
    present: &[crate::domain::showcase::Image],
    version: Option<&str>,
    localizations: &[Localization],
) -> Result<Outcome, Failure> {
    let mut plan = Vec::new();
    for a in assets {
        let action = match decide(present, &a.file_name) {
            Decision::Reuse(_) => "reuse",
            Decision::Upload => "upload",
        };
        ctx.say(line(Icon::Action, "Image", &a.file_name, &format!("would {action}"), None));
        if let Some(kind) = a.kind {
            for loc in localizations {
                ctx.say(sub_line(
                    "place",
                    &format!("{} on {} {}", kind.apple_code(), version.unwrap_or("?"), loc.locale),
                ));
            }
        }
        plan.push(json!({
            "file": a.file_name,
            "action": action,
            "kind": a.kind.map(PlacementKind::apple_code),
            "locales": a.kind.map(|_| localizations.iter().map(|l| l.locale.code().to_owned()).collect::<Vec<_>>()),
        }));
    }
    ctx.say("\n dry run — nothing was changed".into());
    ctx.emit(&json!({ "dry_run": true, "version": version, "plan": plan }));
    Ok(Outcome::Done)
}

#[cfg(test)]
mod tests {
    //! L'orchestration de `push`, contre un faux App Store qui **journalise
    //! chaque écriture**. Ce que ces épreuves gardent : l'ordre (« tout refus
    //! prévisible avant la première écriture ») et le choix par nom.

    use std::cell::RefCell;

    use super::*;
    use crate::config::{Config, File};
    use crate::domain::showcase::{Image, ImageState, Reservation, UploadOperation};
    use crate::domain::{AppId, Localization, LocalizationId, Localizations, Version, VersionId, VersionState};

    struct FakeStore {
        versions: Vec<Version>,
        localizations: Vec<(&'static str, &'static str)>,
        images: Vec<Image>,
        refuse_placement_on: Option<&'static str>,
        /// Les places occupées : (image, type, localisation).
        occupied: RefCell<Vec<(String, String, String)>>,
        writes: RefCell<Vec<String>>,
    }

    impl FakeStore {
        fn new() -> Self {
            FakeStore {
                versions: vec![Version {
                    id: VersionId("v-1.0.10".into()),
                    number: "1.0.10".into(),
                    platform: Some(Platform::Ios),
                    state: VersionState("PREPARE_FOR_SUBMISSION".into()),
                    created: "2026-12-09".into(),
                }],
                // fr-FR n'est PAS rendue en premier — le cas jamais éprouvé.
                localizations: vec![("loc-en", "en-US"), ("loc-fr", "fr-FR")],
                images: vec![],
                refuse_placement_on: None,
                occupied: RefCell::new(vec![]),
                writes: RefCell::new(vec![]),
            }
        }
        fn log(&self, w: String) {
            self.writes.borrow_mut().push(w);
        }
        fn writes(&self) -> Vec<String> {
            self.writes.borrow().clone()
        }
    }

    impl AppStore for FakeStore {
        fn apps(&self) -> Result<Vec<App>, Error> {
            Ok(vec![self.app("com.example.App")?])
        }
        fn app(&self, bundle_id: &str) -> Result<App, Error> {
            Ok(App {
                id: AppId("app".into()),
                name: "Test".into(),
                bundle_id: bundle_id.into(),
                primary_locale: Some("fr-FR".parse()?),
            })
        }
        fn versions(&self, _: &App) -> Result<Vec<Version>, Error> {
            Ok(self.versions.clone())
        }
        fn localizations(&self, _: &VersionId) -> Result<Localizations, Error> {
            let items = self
                .localizations
                .iter()
                .map(|(id, code)| Ok(Localization { id: LocalizationId((*id).into()), locale: code.parse()? }))
                .collect::<Result<_, Error>>()?;
            Ok(Localizations::new(items))
        }
        fn library(&self, _: &App) -> Result<LibraryId, Error> {
            Ok(LibraryId("lib".into()))
        }
        fn images(&self, _: &LibraryId) -> Result<Vec<Image>, Error> {
            Ok(self.images.clone())
        }
        fn image(&self, id: &ImageId) -> Result<Image, Error> {
            Ok(Image { id: id.clone(), file_name: String::new(), state: ImageState("PREPARE_FOR_SUBMISSION".into()) })
        }
        fn reserve(&self, _: &LibraryId, file_name: &str, size: usize) -> Result<Reservation, Error> {
            self.log(format!("reserve {file_name}"));
            let op =
                UploadOperation { method: "PUT".into(), url: String::new(), headers: vec![], offset: 0, length: size };
            Ok(Reservation { image: ImageId(format!("img-{file_name}")), operations: vec![op] })
        }
        fn upload(&self, _: &UploadOperation, _: &[u8]) -> Result<(), Error> {
            self.log("upload".into());
            Ok(())
        }
        fn commit(&self, image: &ImageId) -> Result<(), Error> {
            self.log(format!("commit {}", image.0));
            Ok(())
        }
        fn place(&self, p: &Placement) -> Result<(), Error> {
            self.log(format!("place {} {} {}", p.image.0, p.kind.apple_code(), p.localization.0));
            let slot = (p.kind.apple_code().to_string(), p.localization.0.clone());
            if self.occupied.borrow().iter().any(|(_, k, l)| (k, l) == (&slot.0, &slot.1)) {
                return Err(Error::Apple {
                    status: 409,
                    method: "POST".into(),
                    path: "v1/appAssetLibraryPlacements".into(),
                    details: vec![],
                    raw: crate::domain::showcase::SLOT_TAKEN.into(),
                });
            }
            if self.refuse_placement_on == Some(p.kind.apple_code()) {
                return Err(Error::Apple {
                    status: 409,
                    method: "POST".into(),
                    path: "v1/appAssetLibraryPlacements".into(),
                    details: vec![],
                    raw: "refused".into(),
                });
            }
            self.occupied.borrow_mut().push((p.image.0.clone(), slot.0, slot.1));
            Ok(())
        }
        fn placements(&self, image: &ImageId) -> Result<Vec<crate::domain::showcase::ExistingPlacement>, Error> {
            Ok(self
                .occupied
                .borrow()
                .iter()
                .filter(|(i, _, _)| i == &image.0)
                .map(|(i, k, l)| crate::domain::showcase::ExistingPlacement {
                    id: crate::domain::showcase::PlacementId(format!("{i}|{k}|{l}")),
                    kind: k.clone(),
                    localization: Some(LocalizationId(l.clone())),
                    state: "ACTIVE".into(),
                })
                .collect())
        }
        fn remove_placement(&self, id: &crate::domain::showcase::PlacementId) -> Result<(), Error> {
            self.log(format!("remove {}", id.0));
            self.occupied.borrow_mut().retain(|(i, k, l)| format!("{i}|{k}|{l}") != id.0);
            Ok(())
        }
        fn submit(&self, _: &App, _: Platform, images: &[ImageId]) -> Result<String, Error> {
            self.log(format!("submit {}", images.len()));
            Ok("WAITING_FOR_REVIEW".into())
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

    /// Un vrai fichier `.png` (le contenu importe peu : seul Apple le lit).
    fn png(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pommier-assets-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join(name);
        let _ = std::fs::write(&p, b"\x89PNG fake");
        p
    }

    fn request() -> PushRequest {
        PushRequest {
            header: Some(png("header.png")),
            search: None,
            extra: vec![],
            locales: vec![],
            all_locales: false,
            platform: Platform::Ios,
            upload_only: false,
            submit: false,
            dry_run: false,
        }
    }

    fn push(store: &FakeStore, req: PushRequest) -> Result<Outcome, Failure> {
        let assets = validate(&req)?;
        push_with(&ctx(), store, &req, &assets)
    }

    #[test]
    fn places_on_the_named_locale_not_the_first_one() {
        let store = FakeStore::new();
        let mut req = request();
        req.locales = vec!["fr-FR".into()];
        push(&store, req).expect("push");
        let places: Vec<String> = store.writes().into_iter().filter(|w| w.starts_with("place")).collect();
        assert_eq!(places, ["place img-header.png PRODUCT_PAGE_HEADER_ASSET loc-fr"]);
    }

    #[test]
    fn defaults_to_the_app_primary_locale_by_name() {
        let store = FakeStore::new();
        push(&store, request()).expect("push");
        assert!(store.writes().iter().any(|w| w.ends_with("loc-fr")));
        assert!(!store.writes().iter().any(|w| w.ends_with("loc-en")));
    }

    #[test]
    fn a_missing_locale_fails_before_any_write() {
        let store = FakeStore::new();
        let mut req = request();
        req.locales = vec!["he".into()];
        let f = push(&store, req).expect_err("he est absente");
        assert_eq!(f.code, Some("locale-missing"));
        assert!(store.writes().is_empty(), "rien ne doit partir : {:?}", store.writes());
    }

    #[test]
    fn no_editable_version_fails_before_any_write_unless_upload_only() {
        let mut store = FakeStore::new();
        store.versions[0].state = VersionState("READY_FOR_DISTRIBUTION".into());
        let f = push(&store, request()).expect_err("aucune version modifiable");
        assert_eq!(f.code, Some("no-editable-version"));
        assert!(store.writes().is_empty());

        let mut req = request();
        req.upload_only = true;
        push(&store, req).expect("--upload-only n'a pas besoin de version");
        assert!(store.writes().iter().any(|w| w.starts_with("reserve")));
        assert!(!store.writes().iter().any(|w| w.starts_with("place")));
    }

    #[test]
    fn an_approved_image_is_reused_and_still_placed() {
        let mut store = FakeStore::new();
        store.images = vec![Image {
            id: ImageId("img-old".into()),
            file_name: "header.png".into(),
            state: ImageState("APPROVED".into()),
        }];
        push(&store, request()).expect("push");
        assert_eq!(store.writes(), ["place img-old PRODUCT_PAGE_HEADER_ASSET loc-fr"]);
    }

    #[test]
    fn a_refused_placement_does_not_stop_the_others_but_fails_the_run() {
        let mut store = FakeStore::new();
        store.refuse_placement_on = Some("PRODUCT_PAGE_HEADER_ASSET");
        let mut req = request();
        req.search = Some(png("search.png"));
        let f = push(&store, req).expect_err("un placement refusé");
        assert_eq!(f.code, Some("apple-refused"));
        let places = store.writes().into_iter().filter(|w| w.starts_with("place")).count();
        assert_eq!(places, 2, "le second placement est tenté malgré le premier refus");
    }

    /// Le cas réel du 10 décembre 2026 : rejouer `push` sur une vitrine déjà
    /// posée ne doit pas échouer.
    #[test]
    fn pushing_twice_is_idempotent() {
        let mut store = FakeStore::new();
        store.images = vec![Image {
            id: ImageId("img-old".into()),
            file_name: "header.png".into(),
            state: ImageState("APPROVED".into()),
        }];
        push(&store, request()).expect("premier passage");
        push(&store, request()).expect("second passage : déjà posé, pas un échec");
        assert!(!store.writes().iter().any(|w| w.starts_with("remove")), "rien à retirer : c'est la même image");
    }

    /// Une autre image occupe la place : on retire **son** placement, puis on
    /// pose le nôtre — ce que le message d'Apple demande.
    #[test]
    fn a_slot_held_by_another_image_is_replaced() {
        let mut store = FakeStore::new();
        store.images = vec![Image {
            id: ImageId("img-other".into()),
            file_name: "ancien.png".into(),
            state: ImageState("APPROVED".into()),
        }];
        store.occupied.borrow_mut().push(("img-other".into(), "PRODUCT_PAGE_HEADER_ASSET".into(), "loc-fr".into()));
        push(&store, request()).expect("remplacement");
        let w = store.writes();
        assert!(w.contains(&"remove img-other|PRODUCT_PAGE_HEADER_ASSET|loc-fr".to_string()), "{w:?}");
        assert!(store.occupied.borrow().iter().any(|(i, _, _)| i == "img-header.png"));
    }

    #[test]
    fn dry_run_writes_nothing() {
        let store = FakeStore::new();
        let mut req = request();
        req.dry_run = true;
        req.submit = true;
        push(&store, req).expect("dry run");
        assert!(store.writes().is_empty());
    }

    #[test]
    fn submit_sends_only_ready_images() {
        let store = FakeStore::new();
        let mut req = request();
        req.submit = true;
        push(&store, req).expect("push");
        assert!(store.writes().contains(&"submit 1".to_string()));
    }

    #[test]
    fn two_files_with_the_same_name_are_refused() {
        let mut req = request();
        let dir = std::env::temp_dir().join(format!("pommier-twin-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let twin = dir.join("header.png");
        let _ = std::fs::write(&twin, b"x");
        req.extra = vec![twin];
        assert!(validate(&req).is_err());
    }
}
