//! `pommier config check` — la clé est-elle acceptée par Apple ?
//!
//! Deux étapes, nommées séparément parce qu'elles échouent pour des raisons
//! différentes : **signer** (local — la clé est-elle un `.p8` valide ?), puis
//! **être reconnu** (distant — Apple connaît-il ce trio ?). Un `401` après
//! une signature réussie désigne l'issuer ou le key id, pas le fichier.

use serde_json::json;

use super::{Context, Outcome};
use crate::asc::token;
use crate::domain::port::AppStore;
use crate::ui::{Failure, Icon, line, sub_line};

pub fn run(ctx: &Context) -> Result<Outcome, Failure> {
    let credentials = ctx.config.credentials()?;
    token::forge(&credentials)?;
    ctx.result(line(Icon::Success, "Token", &credentials.key_id, "Signed", Some("ES256, valid 20 min")));

    let store = ctx.store()?;
    // Avec une app configurée, on la cherche : c'est la preuve complète
    // (clé + équipe + bundle). Sans, la liste des apps suffit à prouver la clé.
    match ctx.bundle_id() {
        Ok(bundle_id) => {
            let app = store.app(&bundle_id)?;
            ctx.result(line(Icon::Success, "Apple", "accepted", "Authorized", None));
            ctx.result(line(Icon::Success, "App", &app.name, &app.bundle_id, Some(&format!("id {}", app.id.0))));
            ctx.emit(&json!({ "ok": true, "key_id": credentials.key_id, "app": { "id": app.id.0, "bundle_id": app.bundle_id } }));
        }
        Err(_) => {
            store.client.get("v1/apps", &[("limit", "1")])?;
            ctx.result(line(Icon::Success, "Apple", "accepted", "Authorized", None));
            ctx.say(sub_line("next", "pommier config app com.example.App"));
            ctx.emit(&json!({ "ok": true, "key_id": credentials.key_id, "app": null }));
        }
    }
    Ok(Outcome::Done)
}
