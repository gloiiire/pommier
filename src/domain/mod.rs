//! Le **domaine** — ce que pommier sait d'App Store Connect, sans HTTP.
//!
//! C'est le centre de l'hexagone (*ports & adapters*) : rien ici ne connaît
//! `ureq`, le JSON d'Apple ni le terminal. L'adaptateur (`asc/`) traduit vers
//! ces types ; les commandes (`commands/`) ne parlent qu'à eux.
//!
//! ## Deux défauts des scripts Python, et ce qui les empêche ici
//!
//! **1. Un client qui échouait de deux façons.** Dans `asc.py`, `get()` levait
//! `requests.HTTPError` (une `Exception`) et `post()`/`patch()` levaient
//! `SystemExit` (une `BaseException`, *pas* une `Exception`). Rien dans leur
//! signature ne le disait. Le 8 décembre 2026, un 409 a traversé un
//! `except Exception` et fait tomber un job que `bibliotheque.py` promettait
//! de ne jamais faire tomber. Ici, **toute** opération du port rend
//! `Result<T, Error>` : il n'existe qu'un canal d'échec, et il est écrit dans
//! le type. Oublier de le traiter ne compile pas.
//!
//! **2. Un rang à la place d'un nom.** `ou_poser()` promettait « la
//! localisation française » et prenait `locs[0]` ; il prenait aussi
//! `versions[0]` sans tri. Apple ne garantit l'ordre d'aucun des deux. Le
//! défaut a été nommé séparément par la session Pinkha et par ONT MANAGER.
//!
//! Un type ne suffit pas à lui seul — `get("fr-FR").unwrap_or(first)`
//! réintroduirait le même repli silencieux. Ce qui le ferme, c'est la
//! **décision explicite** de ce qui arrive quand le nom manque :
//!
//! - `Localizations` n'expose **aucune position** : ni `Index`, ni `first()`.
//!   On cherche `by_code`, qui rend `Err(LocaleMissing)` en listant les
//!   présentes — jamais une autre langue à la place ;
//! - `editable_version()` refuse zéro version **et** deux, au lieu d'en
//!   prendre une ;
//! - les commandes **impriment** la version et la locale choisies.
//!
//! > Invariant : **on désigne par nom, jamais par rang ; un nom absent est
//! > une erreur, jamais un repli.**

pub mod event;
pub mod listing;
pub mod port;
pub mod release;
pub mod showcase;

use std::fmt;
use std::str::FromStr;

// ── Identifiants ─────────────────────────────────────────────────────────
//
// Des *newtypes* : un `String` enveloppé dans un type à lui. Le pont avec
// TS : un *branded type* (`type AppId = string & { __brand: "AppId" }`), mais
// vérifié sans astuce — passer un `VersionId` là où on attend un `AppId` ne
// compile pas.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppId(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionId(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalizationId(pub String);

// ── Locale ───────────────────────────────────────────────────────────────

/// Un code de langue d'App Store Connect : `fr-FR`, `en-US`, `zh-Hans`.
///
/// **Un type ouvert, pas une `enum` fermée.** Apple en accepte une
/// quarantaine et en ajoute ; une `enum` obligerait à republier pommier pour
/// chaque nouvelle langue. Ce qui compte n'est pas la liste, c'est qu'on ne
/// puisse chercher une localisation *que* par ce code.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Locale(String);

impl Locale {
    pub fn code(&self) -> &str {
        &self.0
    }
}

impl FromStr for Locale {
    type Err = Error;

    /// Forme acceptée : 2 ou 3 lettres minuscules, puis éventuellement `-` et
    /// une région (`FR`, `419`) ou une écriture (`Hans`). Comparaison exacte
    /// ensuite : `fr-fr` est refusé plutôt que deviné.
    fn from_str(s: &str) -> Result<Self, Error> {
        let mut parts = s.split('-');
        let language = parts.next().unwrap_or_default();
        let language_ok = (2..=3).contains(&language.len()) && language.chars().all(|c| c.is_ascii_lowercase());
        let rest_ok = parts.all(|p| {
            !p.is_empty()
                && p.chars().all(|c| c.is_ascii_alphanumeric())
                && p.chars().next().is_some_and(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        });
        if language_ok && rest_ok { Ok(Locale(s.to_owned())) } else { Err(Error::InvalidLocale(s.to_owned())) }
    }
}

impl fmt::Display for Locale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

// ── Plateforme ───────────────────────────────────────────────────────────

/// La plateforme **d'une version**, telle qu'App Store Connect la porte.
///
/// C'est la seule réponse fiable à « cette plateforme est-elle publiée ? ».
/// Côté iTunes Lookup, `supportedDevices` contient `MacDesktop-MacDesktop`
/// dès que l'app *iOS* est offerte sur Mac (« Designed for iPad ») — un
/// compte d'appareils y passe de 0 à 1 sans qu'aucune app macOS n'existe
/// (mesuré par la session ONT MacOS le 9 décembre 2026).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Ios,
    MacOs,
    TvOs,
    VisionOs,
}

impl Platform {
    /// La valeur exacte qu'Apple écrit et attend.
    pub fn apple_code(self) -> &'static str {
        match self {
            Platform::Ios => "IOS",
            Platform::MacOs => "MAC_OS",
            Platform::TvOs => "TV_OS",
            Platform::VisionOs => "VISION_OS",
        }
    }

    pub fn from_apple(s: &str) -> Option<Self> {
        match s {
            "IOS" => Some(Platform::Ios),
            "MAC_OS" => Some(Platform::MacOs),
            "TV_OS" => Some(Platform::TvOs),
            "VISION_OS" => Some(Platform::VisionOs),
            _ => None,
        }
    }

    /// Le nom lisible : `iOS`, `macOS`.
    pub fn label(self) -> &'static str {
        match self {
            Platform::Ios => "iOS",
            Platform::MacOs => "macOS",
            Platform::TvOs => "tvOS",
            Platform::VisionOs => "visionOS",
        }
    }
}

// ── État d'une version ───────────────────────────────────────────────────

/// Ce qu'on a le droit de faire d'une version, déduit de son état Apple.
///
/// Trois familles, parce que trois décisions différentes en dépendent :
/// poser un placement (`Editable`), attendre (`InReview`), ou constater que
/// le numéro est pris (`Taken` — cf. `version_libre.py`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateFamily {
    Editable,
    InReview,
    Taken,
    /// Un état qu'Apple a ajouté depuis — gardé visible, jamais deviné.
    Unknown,
}

impl StateFamily {
    pub fn label(self) -> &'static str {
        match self {
            StateFamily::Editable => "Editable",
            StateFamily::InReview => "In review",
            StateFamily::Taken => "Released",
            StateFamily::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionState(pub String);

impl VersionState {
    pub fn family(&self) -> StateFamily {
        match self.0.as_str() {
            "PREPARE_FOR_SUBMISSION" | "DEVELOPER_REJECTED" | "REJECTED" | "METADATA_REJECTED" | "INVALID_BINARY" => {
                StateFamily::Editable
            }
            "WAITING_FOR_REVIEW" | "IN_REVIEW" | "READY_FOR_REVIEW" | "WAITING_FOR_EXPORT_COMPLIANCE" => {
                StateFamily::InReview
            }
            // Dès l'approbation, le numéro est acquis au public : Apple n'en
            // reprendra pas de build (la liste `ACQUIS` de version_libre.py,
            // plus les noms neufs d'`appVersionState`).
            "ACCEPTED"
            | "PENDING_APPLE_RELEASE"
            | "PENDING_DEVELOPER_RELEASE"
            | "PROCESSING_FOR_APP_STORE"
            | "PROCESSING_FOR_DISTRIBUTION"
            | "READY_FOR_SALE"
            | "READY_FOR_DISTRIBUTION"
            | "REPLACED_WITH_NEW_VERSION" => StateFamily::Taken,
            _ => StateFamily::Unknown,
        }
    }
}

// ── Les objets ───────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct App {
    pub id: AppId,
    pub name: String,
    pub bundle_id: String,
    /// La langue principale déclarée dans App Store Connect.
    pub primary_locale: Option<Locale>,
}

#[derive(Debug, Clone)]
pub struct Version {
    pub id: VersionId,
    pub number: String,
    pub platform: Option<Platform>,
    pub state: VersionState,
    /// ISO 8601, tel qu'Apple le rend — se trie comme une chaîne.
    pub created: String,
}

#[derive(Debug, Clone)]
pub struct Localization {
    pub id: LocalizationId,
    pub locale: Locale,
}

/// Les localisations d'une version.
///
/// **Le champ est privé** : on ne peut ni indexer ni prendre « la première ».
/// Les seules portes sont `by_code` (pour agir) et `codes` (pour afficher).
#[derive(Debug, Clone)]
pub struct Localizations {
    items: Vec<Localization>,
}

impl Localizations {
    pub fn new(items: Vec<Localization>) -> Self {
        Localizations { items }
    }

    /// La localisation de ce code — ou une erreur qui liste celles qui
    /// existent. **Jamais une autre langue à la place.**
    pub fn by_code(&self, locale: &Locale) -> Result<&Localization, Error> {
        self.items
            .iter()
            .find(|l| &l.locale == locale)
            .ok_or_else(|| Error::LocaleMissing { wanted: locale.clone(), present: self.codes() })
    }

    /// Toutes, dans l'ordre des codes — pour `--all-locales`, qui nomme
    /// explicitement l'intention « partout ».
    pub fn all(&self) -> Vec<&Localization> {
        let mut v: Vec<&Localization> = self.items.iter().collect();
        v.sort_by(|a, b| a.locale.cmp(&b.locale));
        v
    }

    /// Les codes, **triés** — pour l'affichage, pas pour choisir.
    pub fn codes(&self) -> Vec<Locale> {
        self.all().into_iter().map(|l| l.locale.clone()).collect()
    }
}

/// La version qu'on peut encore modifier sur une plateforme.
///
/// Apple n'en tolère qu'une à la fois par plateforme. Si on en voit deux, ce
/// n'est pas à pommier de choisir : c'est une situation à montrer.
pub fn editable_version(versions: &[Version], platform: Platform) -> Result<&Version, Error> {
    let candidates: Vec<&Version> =
        versions.iter().filter(|v| v.platform == Some(platform) && v.state.family() == StateFamily::Editable).collect();
    match candidates.as_slice() {
        [] => Err(Error::NoEditableVersion(platform)),
        [only] => Ok(only),
        several => Err(Error::AmbiguousVersions(several.iter().map(|v| v.number.clone()).collect())),
    }
}

/// Les versions d'une plateforme qui portent ce numéro et l'ont **acquis**.
///
/// La question de `version_libre.py` : « ce numéro est-il déjà approuvé ? ».
/// Une version soumise puis rejetée accepte un nouveau build sous le même
/// numéro — seuls les états `Taken` bloquent.
pub fn taken_by<'a>(versions: &'a [Version], platform: Platform, number: &str) -> Option<&'a Version> {
    versions
        .iter()
        .find(|v| v.platform == Some(platform) && v.number == number && v.state.family() == StateFamily::Taken)
}

/// Les versions les plus récentes d'abord, par date de création.
///
/// Apple ne garantit pas l'ordre de la liste ; on ne s'en remet donc jamais
/// à lui pour dire laquelle est « la dernière ».
pub fn newest_first(versions: &mut [Version]) {
    versions.sort_by(|a, b| b.created.cmp(&a.created));
}

// ── Les erreurs ──────────────────────────────────────────────────────────

/// Une erreur décrite par **Apple**, en entier — `source.pointer` compris :
/// c'est lui qui nomme le champ fautif, souvent mieux que la documentation.
#[derive(Debug, Clone)]
pub struct AppleDetail {
    pub code: String,
    pub title: String,
    pub detail: String,
    pub field: Option<String>,
}

/// **Le seul canal d'échec du programme.** Chaque variante est une
/// situation distincte qu'on traduit en message dans `errors.rs`.
#[derive(Debug)]
pub enum Error {
    /// La clé ne signe pas, l'horloge est fausse — rien n'est parti.
    Credentials(String),
    /// La requête n'a pas eu de réponse : réseau, DNS, délai.
    Transport {
        path: String,
        cause: String,
    },
    /// Apple a répondu par un refus — gardé **en entier**.
    Apple {
        status: u16,
        method: String,
        path: String,
        details: Vec<AppleDetail>,
        raw: String,
    },
    /// Apple a répondu 2xx, mais pas ce qu'on attendait.
    UnreadableResponse {
        path: String,
        cause: String,
    },
    // ── Le domaine
    AppNotFound(String),
    InvalidLocale(String),
    LocaleMissing {
        wanted: Locale,
        present: Vec<Locale>,
    },
    NoEditableVersion(Platform),
    AmbiguousVersions(Vec<String>),
    // ── Les livraisons
    BuildNotFound {
        number: String,
        platform: Platform,
        waited_minutes: u64,
    },
    BuildFailed {
        number: String,
        state: String,
    },
    BetaGroupMissing {
        wanted: String,
        present: Vec<String>,
    },
    AmbiguousBetaGroups(Vec<String>),
    VersionTaken {
        number: String,
        state: String,
    },
    NoScreenshots(Platform),
    // ── La fiche
    InvalidStoreFile(String),
    InvalidEventFile(String),
    TextTooLong(Vec<String>),
    MissingEnv(String),
    WhatsNewMissing {
        locale: String,
        version: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loc(id: &str, code: &str) -> Localization {
        Localization { id: LocalizationId(id.into()), locale: code.parse().expect("code de test valide") }
    }

    fn version(num: &str, platform: Platform, state: &str, created: &str) -> Version {
        Version {
            id: VersionId(format!("v-{num}")),
            number: num.into(),
            platform: Some(platform),
            state: VersionState(state.into()),
            created: created.into(),
        }
    }

    /// Le cas qui n'a jamais été éprouvé nulle part : plusieurs langues, la
    /// française n'étant **pas** la première rendue.
    #[test]
    fn by_code_finds_french_even_when_second() {
        let locs = Localizations::new(vec![loc("a", "en-US"), loc("b", "fr-FR"), loc("c", "he")]);
        let fr: Locale = "fr-FR".parse().expect("fr-FR");
        assert_eq!(locs.by_code(&fr).expect("fr-FR existe").id, LocalizationId("b".into()));
    }

    /// Le cas que le type seul ne fermait pas : la locale **absente**. Pas de
    /// repli sur une autre — une erreur qui dit ce qui existe.
    #[test]
    fn by_code_fails_and_names_what_exists() {
        let locs = Localizations::new(vec![loc("a", "en-US")]);
        let fr: Locale = "fr-FR".parse().expect("fr-FR");
        match locs.by_code(&fr) {
            Err(Error::LocaleMissing { present, .. }) => {
                assert_eq!(present.iter().map(Locale::code).collect::<Vec<_>>(), ["en-US"]);
            }
            other => panic!("attendu LocaleMissing, reçu {other:?}"),
        }
    }

    #[test]
    fn locale_rejects_what_it_does_not_recognise() {
        for good in ["fr-FR", "en-US", "he", "zh-Hans", "es-419"] {
            assert!(good.parse::<Locale>().is_ok(), "{good} devrait passer");
        }
        for bad in ["", "fr-fr", "FR", "fr_FR", "fr-", "français"] {
            assert!(bad.parse::<Locale>().is_err(), "{bad} devrait échouer");
        }
    }

    #[test]
    fn editable_version_ignores_other_platforms_and_states() {
        let vs = [
            version("1.0.9", Platform::Ios, "READY_FOR_DISTRIBUTION", "a"),
            version("1.1", Platform::MacOs, "PREPARE_FOR_SUBMISSION", "b"),
            version("1.0.10", Platform::Ios, "PREPARE_FOR_SUBMISSION", "c"),
        ];
        assert_eq!(editable_version(&vs, Platform::Ios).expect("une").number, "1.0.10");
        assert_eq!(editable_version(&vs, Platform::MacOs).expect("une").number, "1.1");
    }

    #[test]
    fn editable_version_refuses_zero_and_two() {
        let none = [version("1.0.9", Platform::Ios, "READY_FOR_DISTRIBUTION", "a")];
        assert!(matches!(editable_version(&none, Platform::Ios), Err(Error::NoEditableVersion(Platform::Ios))));
        let two = [
            version("1.0.10", Platform::Ios, "PREPARE_FOR_SUBMISSION", "a"),
            version("1.0.11", Platform::Ios, "REJECTED", "b"),
        ];
        assert!(matches!(editable_version(&two, Platform::Ios), Err(Error::AmbiguousVersions(_))));
    }

    /// Les trois cas de `version_libre.py` : approuvée bloque, rejetée non,
    /// et la même version sur une autre plateforme non plus.
    #[test]
    fn taken_by_only_blocks_released_numbers() {
        let vs = [
            version("1.0.5", Platform::Ios, "READY_FOR_SALE", "a"),
            version("1.0.6", Platform::Ios, "REJECTED", "b"),
            version("1.0.7", Platform::MacOs, "READY_FOR_DISTRIBUTION", "c"),
        ];
        assert!(taken_by(&vs, Platform::Ios, "1.0.5").is_some());
        assert!(taken_by(&vs, Platform::Ios, "1.0.6").is_none());
        assert!(taken_by(&vs, Platform::Ios, "1.0.7").is_none());
        assert!(taken_by(&vs, Platform::MacOs, "1.0.7").is_some());
    }

    /// La table de `version_libre.py`, état par état. **Bloquent** les états à
    /// partir de l'approbation (le numéro est acquis au public) ; **laissent
    /// passer** ceux où la version se retravaille encore — y refuser un
    /// téléversement empêcherait exactement la correction qu'un rejet appelle.
    #[test]
    fn every_version_state_blocks_or_passes_as_version_libre_did() {
        let blocking = [
            "ACCEPTED",
            "PENDING_APPLE_RELEASE",
            "PENDING_DEVELOPER_RELEASE",
            "PROCESSING_FOR_APP_STORE",
            "PROCESSING_FOR_DISTRIBUTION",
            "READY_FOR_SALE",
            "READY_FOR_DISTRIBUTION",
            "REPLACED_WITH_NEW_VERSION",
        ];
        let passing = [
            "PREPARE_FOR_SUBMISSION",
            "DEVELOPER_REJECTED",
            "REJECTED",
            "METADATA_REJECTED",
            "INVALID_BINARY",
            "WAITING_FOR_REVIEW",
            "IN_REVIEW",
            "READY_FOR_REVIEW",
            "WAITING_FOR_EXPORT_COMPLIANCE",
        ];
        for state in blocking {
            let vs = [version("1.0.5", Platform::Ios, state, "a")];
            assert!(taken_by(&vs, Platform::Ios, "1.0.5").is_some(), "{state} doit bloquer");
        }
        for state in passing {
            let vs = [version("1.0.5", Platform::Ios, state, "a")];
            assert!(taken_by(&vs, Platform::Ios, "1.0.5").is_none(), "{state} doit laisser passer");
        }
        // Un état qu'Apple ajouterait demain ne bloque pas : `version_libre.py`
        // ne bloquait que sur une liste fermée, et une panne de connaissance
        // ne doit pas arrêter une livraison.
        let unknown = [version("1.0.5", Platform::Ios, "SOMETHING_NEW", "a")];
        assert!(taken_by(&unknown, Platform::Ios, "1.0.5").is_none());
    }

    #[test]
    fn newest_first_sorts_by_creation_not_by_apple_order() {
        let mut vs = vec![
            version("1.0.9", Platform::Ios, "READY_FOR_SALE", "2026-11-01T00:00:00Z"),
            version("1.0.10", Platform::Ios, "PREPARE_FOR_SUBMISSION", "2026-12-09T00:00:00Z"),
            version("1.0.8", Platform::Ios, "READY_FOR_SALE", "2026-10-01T00:00:00Z"),
        ];
        newest_first(&mut vs);
        let order: Vec<&str> = vs.iter().map(|v| v.number.as_str()).collect();
        assert_eq!(order, ["1.0.10", "1.0.9", "1.0.8"]);
    }
}
