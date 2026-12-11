//! `domain::Error` → `ui::Failure` : chaque situation en trois lignes —
//! *quoi*, *pourquoi*, *comment réparer* (charte de cocker, §6).
//!
//! Le domaine décrit **ce qui s'est passé** ; ce module décide **comment le
//! dire**. Les séparer permet au domaine de rester muet sur le terminal, et
//! à `--json` d'employer les mêmes codes stables (`no-editable-version`…).

use crate::domain::{AppleDetail, Error, StateFamily, VersionState};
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
                .hint("if the reason names a role, widen the key's role (App Manager or Admin); otherwise Apple does not allow this operation")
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

        Error::BuildNotFound { number, platform, waited_minutes } => {
            Failure::new(format!("Build {number} is not at Apple for {}", platform.label()))
                .reason(if *waited_minutes == 0 {
                    "it was named by hand and does not exist — no point waiting".to_owned()
                } else {
                    format!("still not processed after {waited_minutes} minutes")
                })
                // La phrase de `asc.py` que le premier portage avait perdue : le
                // numéro est daté, et relancer UN job en fabrique un autre — la
                // cause du 1er décembre 2026 (vingt-trois minutes à attendre un
                // build qui n'existait pas).
                .hint(
                    "the number is dated YYMMDD.hhmm and re-running a single job makes a new one — check it in the \
                     upload job; an upload rejected at processing never appears (see App Store Connect's email)",
                )
                .code("build-not-found")
        }

        Error::BuildFailed { number, state } => Failure::new(format!("Apple rejected build {number}"))
            .reason(format!("processing state {state}"))
            .hint("read the email App Store Connect sent about this build")
            .code("build-failed"),

        Error::BetaGroupMissing { wanted, present } => Failure::new(format!("No beta group named \"{wanted}\""))
            .reason(if present.is_empty() { "the app has no beta group".into() } else { format!("groups: {}", present.join(", ")) })
            .hint("create the group in App Store Connect — that is where you decide whether it is public")
            .code("beta-group-missing"),

        Error::AmbiguousBetaGroups(ids) => Failure::new("Several beta groups share that name")
            .reason(format!("{} — which one gets the build cannot be guessed", ids.join(", ")))
            .hint("rename them per platform, e.g. \"Beta macOS\"")
            .code("ambiguous-beta-groups"),

        // La raison dépend de l'état : une version en revue n'est pas
        // « approuvée », et elle se libère autrement (mesuré le 10 décembre
        // 2026 sur ONT 1.0.10, `WAITING_FOR_REVIEW`).
        Error::VersionTaken { number, state } => {
            let in_review = VersionState(state.clone()).family() == StateFamily::InReview;
            Failure::new(format!("Version {number} is already {state}"))
                .reason(if in_review {
                    "it is in review: no build can be attached to it until it leaves review"
                } else {
                    "Apple accepts no new build under an approved number"
                })
                .hint(if in_review {
                    "wait for Apple's verdict, or withdraw it from review in App Store Connect"
                } else {
                    "raise the version number, then build again"
                })
                .code("version-taken")
        }

        Error::NoScreenshots(platform) => Failure::new(format!("The {} listing has no screenshots", platform.label()))
            .reason("Apple would refuse the review — after the build, the signing and the upload")
            .hint(format!("pommier listing push --file <store.json> --platform {} --screenshots", platform.label().to_lowercase()))
            .code("no-screenshots"),

        Error::InvalidStoreFile(why) => Failure::new("The store file is not valid")
            .reason(why.clone())
            .hint("see the format in pommier listing push -h")
            .code("invalid-store-file"),

        Error::InvalidEventFile(why) => Failure::new("The event file is not valid")
            .reason(why.clone())
            .hint("see the format in pommier event push -h")
            .code("invalid-event-file"),

        Error::TextTooLong(lines) => Failure::new("Some texts are longer than Apple allows")
            .reason(lines.join("\n"))
            .hint("Apple would refuse them with a 409 that names neither the field nor the limit")
            .code("text-too-long"),

        Error::MissingEnv(name) => Failure::new(format!("${name} is not set"))
            .reason("the store file reads this value from the environment")
            .hint(format!("export {name}=… (a secret in CI)"))
            .code("missing-env"),

        Error::WhatsNewMissing { locale, version } => {
            Failure::new(format!("No \"what's new\" text for {locale}, version {version}"))
                .reason("Apple refuses an update whose what's new is empty")
                .hint(format!("add whats_new.\"{version}\" (or whats_new.default) under locales.{locale}"))
                .code("whats-new-missing")
        }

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
    fn a_version_in_review_is_not_called_approved() {
        let f = translate(&Error::VersionTaken { number: "1.0.10".into(), state: "WAITING_FOR_REVIEW".into() });
        assert!(f.reason.as_deref().is_some_and(|r| r.contains("in review")));
        let f = translate(&Error::VersionTaken { number: "1.0.9".into(), state: "READY_FOR_SALE".into() });
        assert!(f.reason.as_deref().is_some_and(|r| r.contains("approved")));
    }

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
