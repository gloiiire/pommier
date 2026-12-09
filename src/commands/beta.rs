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
