//! `pommier review` — où en sont nos revues, chez Apple. Port de `revue.py`.
//!
//! Lecture seule. Deux revues coexistent : celle de **bêta** (qui ouvre un
//! build aux testeurs externes) et celle de l'**App Store** (qui décide la
//! publication). Ce rapport lit les deux.
//!
//! **Écart délibéré avec `revue.py` :** le script imprimait le courriel et le
//! téléphone du contact de revue. Les journaux de CI d'un dépôt public sont
//! publics ; pommier dit « set » ou « empty », jamais la valeur.
//!
//! Le **motif** d'un refus n'est pas dans l'API : il vit dans le Centre de
//! résolution d'App Store Connect, et seul un humain connecté le lit.

use serde_json::{Value, json};

use super::{Context, Outcome};
use crate::asc::string;
use crate::domain::port::AppStore;
use crate::domain::{Platform, newest_first};
use crate::ui::{Failure, Icon, empty, line, sub_line};

fn filled(v: &Value, pointer: &str) -> &'static str {
    if string(v, pointer).is_some_and(|s| !s.trim().is_empty()) { "set" } else { "empty" }
}

fn chars(v: &Value, pointer: &str) -> usize {
    string(v, pointer).map(|s| s.trim().chars().count()).unwrap_or(0)
}

/// `--show-contact` : le contact en clair, **sur ton terminal seulement**.
/// Hors terminal (CI, `| tee`), il reste masqué même demandé : le journal de
/// CI d'un dépôt public est public.
fn contact_line(d: &Value, show: bool) -> Option<String> {
    if !show || !std::io::IsTerminal::is_terminal(&std::io::stdout()) {
        return None;
    }
    let field = |p: &str| string(d, p).unwrap_or_default();
    Some(format!(
        "{} {} · {} · {}",
        field("/attributes/contactFirstName"),
        field("/attributes/contactLastName"),
        field("/attributes/contactEmail"),
        field("/attributes/contactPhone")
    ))
}

pub fn run(ctx: &Context, platform: Platform, limit: usize, show_contact: bool) -> Result<Outcome, Failure> {
    let store = ctx.store()?;
    let app = store.app(&ctx.bundle_id()?)?;
    let c = &store.client;
    let app_id = app.id.0.as_str();

    // ── La fiche de revue de bêta
    let beta_detail = c.get("v1/betaAppReviewDetails", &[("filter[app]", app_id), ("limit", "1")])?;
    let beta_json = match beta_detail.pointer("/data/0") {
        None => {
            ctx.result(line(Icon::Warning, "Beta info", "—", "None", Some("no beta review information")));
            Value::Null
        }
        Some(d) => {
            let demo = d.pointer("/attributes/demoAccountRequired").and_then(Value::as_bool).unwrap_or(false);
            let notes = chars(d, "/attributes/betaAppReviewNotes");
            ctx.result(line(
                Icon::Item,
                "Beta info",
                "contact",
                filled(d, "/attributes/contactEmail"),
                Some(&format!(
                    "phone {} · demo account {} · notes {notes} chars",
                    filled(d, "/attributes/contactPhone"),
                    if demo { "required" } else { "no" }
                )),
            ));
            json!({ "contact_email": filled(d, "/attributes/contactEmail"), "contact_phone": filled(d, "/attributes/contactPhone"), "demo_account_required": demo, "notes_chars": notes })
        }
    };

    // ── Les builds et leur revue de bêta
    let limit_text = limit.to_string();
    let builds = c.get(
        "v1/builds",
        &[
            ("filter[app]", app_id),
            ("filter[preReleaseVersion.platform]", platform.apple_code()),
            ("sort", "-uploadedDate"),
            ("limit", &limit_text),
            ("include", "betaAppReviewSubmission"),
        ],
    )?;
    let included: Vec<Value> = builds.get("included").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut builds_json = Vec::new();
    let rows = builds.get("data").and_then(Value::as_array).cloned().unwrap_or_default();
    if rows.is_empty() {
        ctx.result(empty(&format!("No {} build yet", platform.label()), "upload one from Xcode or CI"));
    }
    for b in &rows {
        let link = string(b, "/relationships/betaAppReviewSubmission/data/id");
        let beta = link
            .and_then(|id| included.iter().find(|i| string(i, "/id").as_deref() == Some(id.as_str())))
            .and_then(|i| string(i, "/attributes/betaReviewState"))
            .unwrap_or_else(|| "—".into());
        let expired = b.pointer("/attributes/expired").and_then(Value::as_bool).unwrap_or(false);
        let number = string(b, "/attributes/version").unwrap_or_default();
        let processing = string(b, "/attributes/processingState").unwrap_or_default();
        let icon = if expired { Icon::Warning } else { Icon::Item };
        ctx.result(line(
            icon,
            "Build",
            &number,
            &processing,
            Some(&format!("beta review {beta}{}", if expired { " · expired" } else { "" })),
        ));
        builds_json
            .push(json!({ "number": number, "processing": processing, "beta_review": beta, "expired": expired }));
    }

    // ── Les versions App Store, leur fiche de revue et le build jugé
    let mut versions = store.versions(&app)?;
    newest_first(&mut versions);
    versions.retain(|v| v.platform.is_none_or(|p| p == platform));
    versions.truncate(3);
    let mut versions_json = Vec::new();
    for v in &versions {
        ctx.result(line(Icon::Item, "Version", &v.number, &v.state.0, Some(platform.label())));
        let detail = match c.get(&format!("v1/appStoreVersions/{}/appStoreReviewDetail", v.id.0), &[]) {
            Ok(d) => d.get("data").cloned().filter(|d| !d.is_null()),
            Err(crate::domain::Error::Apple { status: 404, .. }) => None,
            Err(e) => return Err(e.into()),
        };
        let detail_json = match &detail {
            Some(d) => {
                let demo = d.pointer("/attributes/demoAccountRequired").and_then(Value::as_bool).unwrap_or(false);
                ctx.result(sub_line(
                    "review",
                    &format!(
                        "contact {} · phone {} · notes {} chars · demo account {}",
                        filled(d, "/attributes/contactEmail"),
                        filled(d, "/attributes/contactPhone"),
                        chars(d, "/attributes/notes"),
                        if demo { "required" } else { "no" }
                    ),
                ));
                if let Some(c) = contact_line(d, show_contact) {
                    ctx.result(sub_line("contact", &c));
                }
                json!({ "contact_email": filled(d, "/attributes/contactEmail"), "contact_phone": filled(d, "/attributes/contactPhone"), "notes_chars": chars(d, "/attributes/notes"), "demo_account_required": demo })
            }
            None => {
                ctx.result(sub_line("review", "no review information"));
                Value::Null
            }
        };
        // Le build que le relecteur ouvrira. Une version peut rester attachée
        // à un build ancien pendant qu'on en livre dix autres — et c'est
        // celui-là, pas le dernier, qu'Apple juge.
        let judged = c.get(&format!("v1/appStoreVersions/{}/build", v.id.0), &[]).ok().and_then(|b| {
            let d = b.get("data").filter(|d| !d.is_null())?.clone();
            Some((
                string(&d, "/attributes/version").unwrap_or_default(),
                string(&d, "/attributes/uploadedDate").unwrap_or_default(),
            ))
        });
        match &judged {
            Some((n, date)) => ctx.result(sub_line("build", &format!("{n} — uploaded {date}"))),
            None => ctx.result(sub_line("build", "none attached")),
        }
        versions_json.push(json!({ "number": v.number, "state": v.state.0, "review": detail_json, "build": judged.map(|(n, d)| json!({ "number": n, "uploaded": d })) }));
    }

    // ── Les soumissions — ce qu'App Store Connect montre dans « App Review »
    let submissions = c.get(
        "v1/reviewSubmissions",
        &[("filter[app]", app_id), ("filter[platform]", platform.apple_code()), ("limit", "5")],
    )?;
    let mut submissions_json = Vec::new();
    for s in submissions.get("data").and_then(Value::as_array).cloned().unwrap_or_default() {
        let state = string(&s, "/attributes/state").unwrap_or_default();
        let date = string(&s, "/attributes/submittedDate").unwrap_or_else(|| "—".into());
        ctx.result(line(Icon::Item, "Submission", &state, &date, None));
        let id = string(&s, "/id").unwrap_or_default();
        let mut items_json = Vec::new();
        for item in c
            .get_all(
                &format!("v1/reviewSubmissions/{id}/items"),
                &[("limit", "50"), crate::asc::client::ITEM_RELATIONS],
            )
            .unwrap_or_default()
        {
            let item_state = string(&item, "/attributes/state").unwrap_or_else(|| "?".into());
            let kinds: Vec<String> = item
                .get("relationships")
                .and_then(Value::as_object)
                .map(|r| {
                    r.iter()
                        .filter(|(_, v)| v.get("data").is_some_and(|d| !d.is_null()))
                        .map(|(k, _)| k.clone())
                        .collect()
                })
                .unwrap_or_default();
            ctx.result(sub_line(
                "item",
                &format!("{item_state} · {}", if kinds.is_empty() { "—".into() } else { kinds.join(", ") }),
            ));
            items_json.push(json!({ "state": item_state, "contains": kinds }));
        }
        submissions_json.push(json!({ "state": state, "submitted": date, "items": items_json }));
    }

    ctx.emit(&json!({
        "platform": platform.apple_code(),
        "beta_review_information": beta_json,
        "builds": builds_json,
        "versions": versions_json,
        "submissions": submissions_json,
    }));
    Ok(Outcome::Done)
}
