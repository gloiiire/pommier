//! `pommier versions` — les versions de l'app, et les langues de celles
//! qu'on peut encore toucher.
//!
//! Lecture seule : c'est la commande qui prouve la chaîne entière (clé →
//! jeton → Apple → domaine) sans rien écrire.

use serde_json::{Value, json};

use super::{Context, Outcome};
use crate::domain::port::AppStore;
use crate::domain::{Platform, StateFamily, Version, newest_first};
use crate::ui::{Failure, Icon, Spinner, empty, line, sub_line};

pub fn run(ctx: &Context, platform: Option<Platform>, limit: usize) -> Result<Outcome, Failure> {
    let store = ctx.store()?;
    let bundle_id = ctx.bundle_id()?;

    let spinner = (!ctx.json && !ctx.quiet).then(|| Spinner::launch(format!("Reading {bundle_id}")));
    let read = || -> Result<_, Failure> {
        let app = store.app(&bundle_id)?;
        let mut versions = store.versions(&app)?;
        newest_first(&mut versions);
        versions.retain(|v| platform.is_none_or(|p| v.platform == Some(p)));
        versions.truncate(limit);
        // Les langues ne se lisent que pour les versions vivantes : celles
        // d'une version publiée ne servent à aucune décision, et coûteraient
        // un appel chacune.
        let mut rows = Vec::new();
        for v in versions {
            let locales = match v.state.family() {
                StateFamily::Editable | StateFamily::InReview => Some(store.localizations(&v.id)?.codes()),
                _ => None,
            };
            rows.push((v, locales));
        }
        Ok((app, rows))
    };
    let outcome = read();
    if let Some(s) = spinner {
        s.stop();
    }
    let (app, rows) = outcome?;

    let primary = app.primary_locale.as_ref().map(|l| l.code().to_owned());
    ctx.result(line(
        Icon::Item,
        "App",
        &app.name,
        &app.bundle_id,
        primary.as_deref().map(|p| format!("primary {p}")).as_deref(),
    ));
    if rows.is_empty() {
        ctx.result(empty("No version yet", "create one in App Store Connect"));
    }
    for (v, locales) in &rows {
        let family = v.state.family();
        let icon = match family {
            StateFamily::Editable => Icon::Action,
            StateFamily::InReview => Icon::Item,
            StateFamily::Taken => Icon::Success,
            StateFamily::Unknown => Icon::Warning,
        };
        let platform = v.platform.map(Platform::label).unwrap_or("?");
        ctx.result(line(icon, "Version", &v.number, family.label(), Some(&format!("{platform} · {}", v.state.0))));
        if let Some(codes) = locales {
            let list = codes.iter().map(|l| l.code()).collect::<Vec<_>>().join(", ");
            ctx.result(sub_line("locales", if list.is_empty() { "none" } else { &list }));
        }
    }

    ctx.emit(&json!({
        "app": {
            "id": app.id.0,
            "name": app.name,
            "bundle_id": app.bundle_id,
            "primary_locale": primary,
        },
        "versions": rows.iter().map(|(v, l)| version_json(v, l.as_deref())).collect::<Vec<_>>(),
    }));
    Ok(Outcome::Done)
}

pub fn version_json(v: &Version, locales: Option<&[crate::domain::Locale]>) -> Value {
    json!({
        "id": v.id.0,
        "number": v.number,
        "platform": v.platform.map(Platform::apple_code),
        "state": v.state.0,
        "family": match v.state.family() {
            StateFamily::Editable => "editable",
            StateFamily::InReview => "in_review",
            StateFamily::Taken => "released",
            StateFamily::Unknown => "unknown",
        },
        "created": v.created,
        "locales": locales.map(|ls| ls.iter().map(|l| l.code().to_owned()).collect::<Vec<_>>()),
    })
}
