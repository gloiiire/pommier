//! `domain::Error` → `ui::Failure` : chaque situation en trois lignes —
//! *quoi*, *pourquoi*, *comment réparer* (charte de cocker, §6).
//!
//! Le domaine décrit **ce qui s'est passé** ; ce module décide **comment le
//! dire**. Les séparer permet au domaine de rester muet sur le terminal, et
//! à `--json` d'employer les mêmes codes stables (`no-editable-version`…).

use crate::domain::{AppleDetail, Error};
use crate::ui::Failure;

/// Les détails d'Apple, une ligne chacun, **sans rien couper** :
/// `· titre — détail  [/data/attributes/category]`.
pub fn render_details(details: &[AppleDetail]) -> String {
    details
        .iter()
        .map(|d| {
            let mut s = format!("· {}", d.title);
            if !d.detail.is_empty() && d.detail != d.title {
                s.push_str(" — ");
                s.push_str(&d.detail);
            }
            if let Some(f) = &d.field {
                s.push_str(&format!("  [{f}]"));
            }
            if !d.code.is_empty() {
                s.push_str(&format!("  ({})", d.code));
            }
            s
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn translate(e: &Error) -> Failure {
    match e {
        Error::Credentials(why) => Failure::new("Cannot sign the App Store Connect token")
            .reason(why.clone())
            .hint("pommier config key <AuthKey_XXXXXXXXXX.p8>")
            .code("bad-credentials"),

        Error::Transport { path, cause } => Failure::new("Cannot reach App Store Connect")
            .reason(format!("{path}: {cause}"))
            .hint("check the network, then run the same command again")
            .code("network"),

        // 401 : la signature est valide mais Apple ne reconnaît pas le trio.
        Error::Apple { status: 401, .. } => Failure::new("Apple refused the credentials (401)")
            .reason("the key id, the issuer id or the .p8 do not match — or the key was revoked")
            .hint("pommier config, then pommier config check")
            .code("unauthorized"),

        // 403 : la clé existe, mais son rôle ne permet pas l'opération.
        Error::Apple { status: 403, method, path, details, .. } => {
            Failure::new(format!("Apple forbids {method} {path} (403)"))
                .reason(if details.is_empty() {
                    "the key's role is too narrow".into()
                } else {
                    render_details(details)
                })
                .hint("give the API key the App Manager or Admin role in App Store Connect")
                .code("forbidden")
        }

        Error::Apple { status, method, path, details, raw } => {
            let why = if details.is_empty() { raw.trim().to_owned() } else { render_details(details) };
            Failure::new(format!("Apple refused {method} {path} ({status})"))
                .reason(if why.is_empty() { "no details in Apple's answer".into() } else { why })
                .code("apple-refused")
        }

        Error::UnreadableResponse { path, cause } => Failure::new(format!("Unexpected answer from Apple on {path}"))
            .reason(cause.clone())
            .hint("Apple may have changed this API — run with the same arguments and report the output")
            .code("unreadable-response"),

        Error::AppNotFound(bundle) => Failure::new(format!("No app with bundle id {bundle}"))
            .reason("the API key's team has no App Store Connect record for it")
            .hint("check the bundle id: pommier config app <bundle id>, or --app")
            .code("app-not-found"),

        Error::InvalidLocale(code) => Failure::new(format!("`{code}` is not a locale code"))
            .reason("App Store Connect writes them like fr-FR, en-US, he, zh-Hans")
            .code("invalid-locale"),

        Error::LocaleMissing { wanted, present, .. } => {
            let list = present.iter().map(|l| l.code()).collect::<Vec<_>>().join(", ");
            Failure::new(format!("The version has no {wanted} localization"))
                .reason(if list.is_empty() {
                    "it has no localization at all".into()
                } else {
                    format!("it has: {list}")
                })
                .hint("pass one of those with --locale, or add the language in App Store Connect")
                .code("locale-missing")
        }

        Error::NoEditableVersion(platform) => Failure::new(format!("No editable {} version", platform.label()))
            .reason("a placement attaches to a version's localization — none is in preparation")
            .hint("create the next version in App Store Connect, or pass --upload-only")
            .code("no-editable-version"),

        Error::AmbiguousVersions(numbers) => Failure::new("Several editable versions on the same platform")
            .reason(format!("{} — pommier will not pick one for you", numbers.join(", ")))
            .hint("remove or submit the extra one in App Store Connect")
            .code("ambiguous-versions"),
    }
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        translate(&e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apple_details_are_never_truncated() {
        let long = "x".repeat(500);
        let f = translate(&Error::Apple {
            status: 409,
            method: "POST".into(),
            path: "v1/appAssetLibraryPlacements".into(),
            details: vec![AppleDetail {
                code: "ENTITY_ERROR".into(),
                title: "The provided entity is missing a required combination of fields".into(),
                detail: long.clone(),
                field: Some("/data/relationships".into()),
            }],
            raw: String::new(),
        });
        let why = f.reason.expect("raison");
        assert!(why.contains(&long));
        assert!(why.contains("[/data/relationships]"));
        assert_eq!(f.code, Some("apple-refused"));
    }
}
