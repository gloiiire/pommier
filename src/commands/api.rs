//! `pommier api <chemin>` — une lecture brute de l'API, comme `gh api`.
//!
//! **GET seulement.** Elle sert à voir ce qu'Apple répond vraiment — la
//! seule source fiable sur une API dont la documentation est incomplète —
//! sans risquer d'écrire. Le jeton est signé et renouvelé comme partout.

use super::{Context, Outcome};
use crate::ui::Failure;

pub fn run(ctx: &Context, path: &str, query: &[String]) -> Result<Outcome, Failure> {
    let pairs: Vec<(&str, &str)> = query
        .iter()
        .map(|q| {
            q.split_once('=').ok_or_else(|| {
                Failure::new(format!("`{q}` is not key=value")).hint("-f 'filter[app]=123'").code("usage")
            })
        })
        .collect::<Result<_, _>>()?;
    let store = ctx.store()?;
    let path = if path.starts_with("v1/") || path.starts_with("v2/") || path.starts_with("https://") {
        path.to_owned()
    } else {
        format!("v1/{}", path.trim_start_matches('/'))
    };
    let value = store.client.get(&path, &pairs)?;
    println!("{}", serde_json::to_string_pretty(&value).unwrap_or_default());
    Ok(Outcome::Done)
}
