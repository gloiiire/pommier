//! Les **livraisons** — builds, bêta, revue de l'App Store.
//!
//! Deux revues coexistent et se confondent facilement :
//!
//! ```text
//!   build ──► groupe de bêta externe ──► revue de BÊTA     ouvre aux testeurs
//!   build ──► version App Store     ──► revue de l'APP STORE  décide la publication
//! ```
//!
//! Elles ont leurs états, leurs délais et leurs refus propres.

use super::{Error, Platform, Version};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildId(pub String);

/// `processingState` d'un build : Apple le déchiffre, le valide et l'indexe
/// après le téléversement — cinq à trente minutes, parfois plus pour une
/// première parution sur une plateforme neuve (macOS, 3 décembre 2026).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Processing {
    Pending,
    Valid,
    Failed,
}

impl Processing {
    pub fn from_apple(s: &str) -> Self {
        match s {
            "VALID" => Processing::Valid,
            "FAILED" | "INVALID" => Processing::Failed,
            _ => Processing::Pending,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Build {
    pub id: BuildId,
    pub number: String,
    pub state: String,
    pub processing: Processing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BetaGroupId(pub String);

#[derive(Debug, Clone)]
pub struct BetaGroup {
    pub id: BetaGroupId,
    pub name: String,
    pub internal: bool,
}

/// Le groupe de ce nom — exactement un.
///
/// Cherché par son nom plutôt que par un identifiant en dur : un identifiant
/// dans un fichier de CI devient faux le jour où le groupe est recréé. Et
/// **deux homonymes sont une ambiguïté, pas une variante** : `beta.py`
/// ignorait si App Store Connect porte ses groupes par plateforme ; si oui,
/// « le premier venu » rattacherait le build du Mac au groupe de l'iPhone.
pub fn beta_group<'a>(groups: &'a [BetaGroup], name: &str) -> Result<&'a BetaGroup, Error> {
    let matches: Vec<&BetaGroup> = groups.iter().filter(|g| g.name == name).collect();
    match matches.as_slice() {
        [] => Err(Error::BetaGroupMissing {
            wanted: name.to_owned(),
            present: groups.iter().map(|g| g.name.clone()).collect(),
        }),
        [only] => Ok(only),
        several => Err(Error::AmbiguousBetaGroups(several.iter().map(|g| g.id.0.clone()).collect())),
    }
}

/// Apple refuse au-delà, par un 409 qui arrive **après** que le build est
/// monté — donc au pire moment.
pub const WHATS_NEW_LIMIT: usize = 4000;

/// Ce que les testeurs lisent dans TestFlight : le **sujet** d'un message de
/// commit, et lui seul. Le corps s'adresse à qui relit le code ; un testeur
/// veut savoir ce qu'il installe.
///
/// Compté en caractères, pas en octets : `é` vaut un caractère pour Apple et
/// deux octets pour Rust.
pub fn beta_notes(message: &str, fallback: &str) -> String {
    let subject = message.trim().split("\n\n").next().unwrap_or_default().trim();
    if subject.is_empty() {
        return fallback.to_owned();
    }
    if subject.chars().count() <= WHATS_NEW_LIMIT {
        return subject.to_owned();
    }
    let cut: String = subject.chars().take(WHATS_NEW_LIMIT - 1).collect();
    format!("{}…", cut.trim_end())
}

/// Ce qu'il faut faire de la version App Store avant d'y rattacher un build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionPlan {
    /// Une version modifiable porte déjà ce numéro.
    Reuse(super::VersionId),
    /// Une version modifiable porte un autre numéro : on la **renomme**.
    ///
    /// Le 4 décembre 2026, la fiche macOS traînait un brouillon `1.0.8` ; le
    /// binaire disait `1.0.9`. Reprendre sans vérifier le numéro a posé le
    /// binaire dans la mauvaise boîte, et Apple a refusé sans la nommer. On
    /// renomme plutôt que de créer : deux brouillons pour une plateforme
    /// feraient reprendre l'un des deux au hasard de l'ordre rendu.
    Rename { id: super::VersionId, from: String },
    /// Aucune version modifiable : la précédente est en vente. On crée.
    Create,
    /// Le numéro est déjà acquis (approuvé, en vente) : rien à poser.
    Taken { state: String },
}

/// La décision, prise sur les versions **de cette plateforme seulement**.
///
/// « Garder ce qui ne contredit pas » : une version sans `platform` est
/// gardée. Si Apple cessait de rendre ce champ, « garder ce qui correspond »
/// viderait la liste, et l'on créerait une version de plus à chaque passage.
pub fn plan_version(versions: &[Version], platform: Platform, number: &str) -> Result<VersionPlan, Error> {
    let mine: Vec<&Version> = versions.iter().filter(|v| v.platform.is_none_or(|p| p == platform)).collect();
    // **Un numéro acquis l'emporte sur tout.** Sans cette garde, un brouillon
    // 1.0.10 aurait été « renommé » en 1.0.9 — déjà en vente — parce qu'on
    // cherchait d'abord un brouillon (trouvé par `listing --dry-run`, le
    // 10 décembre 2026 ; `fiche.py` et `soumettre.py` avaient le même ordre).
    if let Some(v) = mine.iter().find(|v| v.number == number && v.state.family() == super::StateFamily::Taken) {
        return Ok(VersionPlan::Taken { state: v.state.0.clone() });
    }
    let editable: Vec<&&Version> = mine.iter().filter(|v| v.state.family() == super::StateFamily::Editable).collect();
    match editable.as_slice() {
        [v] if v.number == number => Ok(VersionPlan::Reuse(v.id.clone())),
        [v] => Ok(VersionPlan::Rename { id: v.id.clone(), from: v.number.clone() }),
        [] => match mine.iter().find(|v| v.number == number) {
            Some(v) => Ok(VersionPlan::Taken { state: v.state.0.clone() }),
            None => Ok(VersionPlan::Create),
        },
        several => Err(Error::AmbiguousVersions(several.iter().map(|v| v.number.clone()).collect())),
    }
}

/// La première version d'une plateforme ne porte pas de « nouveautés » —
/// Apple refuse qu'elle en ait, et refuse qu'une mise à jour n'en ait pas.
pub fn is_first_version(versions: &[Version], platform: Platform, this: &super::VersionId) -> bool {
    !versions.iter().any(|v| v.platform.is_none_or(|p| p == platform) && &v.id != this)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{VersionId, VersionState};

    fn v(id: &str, num: &str, platform: Option<Platform>, state: &str) -> Version {
        Version {
            id: VersionId(id.into()),
            number: num.into(),
            platform,
            state: VersionState(state.into()),
            created: String::new(),
        }
    }

    fn group(id: &str, name: &str, internal: bool) -> BetaGroup {
        BetaGroup { id: BetaGroupId(id.into()), name: name.into(), internal }
    }

    #[test]
    fn beta_group_by_exact_name_and_never_the_first_one() {
        let gs = [group("1", "Dev", true), group("2", "Beta", false)];
        assert_eq!(beta_group(&gs, "Beta").expect("Beta").id, BetaGroupId("2".into()));
        assert!(matches!(beta_group(&gs, "beta"), Err(Error::BetaGroupMissing { .. })));
        let twins = [group("1", "Beta", false), group("2", "Beta", false)];
        assert!(matches!(beta_group(&twins, "Beta"), Err(Error::AmbiguousBetaGroups(_))));
    }

    #[test]
    fn beta_notes_keep_the_subject_only_counted_in_characters() {
        assert_eq!(beta_notes("Sujet\n\nCorps long", "repli"), "Sujet");
        assert_eq!(beta_notes("  ", "repli"), "repli");
        let long = "é".repeat(5000);
        let notes = beta_notes(&long, "repli");
        assert_eq!(notes.chars().count(), WHATS_NEW_LIMIT);
        assert!(notes.ends_with('…'));
    }

    /// Le cas du 31 août 2026 : la version macOS modifiable ne doit jamais
    /// être reprise par une livraison iPhone.
    #[test]
    fn plan_ignores_the_other_platform() {
        let vs = [
            v("ios", "1.0.4", Some(Platform::Ios), "READY_FOR_SALE"),
            v("mac", "1.0", Some(Platform::MacOs), "PREPARE_FOR_SUBMISSION"),
        ];
        assert_eq!(plan_version(&vs, Platform::Ios, "1.0.5").expect("plan"), VersionPlan::Create);
        assert_eq!(
            plan_version(&vs, Platform::MacOs, "1.0").expect("plan"),
            VersionPlan::Reuse(VersionId("mac".into()))
        );
    }

    /// Le cas du 4 décembre 2026 : un brouillon au mauvais numéro se renomme.
    #[test]
    fn plan_renames_a_draft_with_the_wrong_number() {
        let vs = [v("d", "1.0.8", Some(Platform::MacOs), "PREPARE_FOR_SUBMISSION")];
        assert_eq!(
            plan_version(&vs, Platform::MacOs, "1.0.9").expect("plan"),
            VersionPlan::Rename { id: VersionId("d".into()), from: "1.0.8".into() }
        );
    }

    /// Le cas du 8 décembre 2026 : créer une version qui existe rend un 409
    /// qui ne nomme rien. C'est un état, pas une erreur.
    #[test]
    fn plan_reports_a_taken_number_instead_of_creating_it() {
        let vs = [v("a", "1.0.9", Some(Platform::Ios), "READY_FOR_SALE")];
        assert_eq!(
            plan_version(&vs, Platform::Ios, "1.0.9").expect("plan"),
            VersionPlan::Taken { state: "READY_FOR_SALE".into() }
        );
    }

    /// Le cas réel d'ONT : un brouillon 1.0.10, et 1.0.9 déjà en vente.
    #[test]
    fn a_released_number_is_never_given_to_a_draft() {
        let vs = [
            v("live", "1.0.9", Some(Platform::Ios), "READY_FOR_DISTRIBUTION"),
            v("draft", "1.0.10", Some(Platform::Ios), "PREPARE_FOR_SUBMISSION"),
        ];
        assert_eq!(
            plan_version(&vs, Platform::Ios, "1.0.9").expect("plan"),
            VersionPlan::Taken { state: "READY_FOR_DISTRIBUTION".into() }
        );
        assert_eq!(
            plan_version(&vs, Platform::Ios, "1.0.10").expect("plan"),
            VersionPlan::Reuse(VersionId("draft".into()))
        );
        assert_eq!(
            plan_version(&vs, Platform::Ios, "1.0.11").expect("plan"),
            VersionPlan::Rename { id: VersionId("draft".into()), from: "1.0.10".into() }
        );
    }

    #[test]
    fn plan_keeps_versions_without_platform() {
        let vs = [v("a", "1.0.9", None, "PREPARE_FOR_SUBMISSION")];
        assert_eq!(plan_version(&vs, Platform::Ios, "1.0.9").expect("plan"), VersionPlan::Reuse(VersionId("a".into())));
    }

    #[test]
    fn first_version_is_per_platform() {
        let vs = [
            v("ios", "1.0", Some(Platform::Ios), "READY_FOR_SALE"),
            v("mac", "1.0", Some(Platform::MacOs), "PREPARE_FOR_SUBMISSION"),
        ];
        assert!(is_first_version(&vs, Platform::MacOs, &VersionId("mac".into())));
        assert!(!is_first_version(&vs, Platform::Ios, &VersionId("new".into())));
    }
}
