//! L'**événement in-app** — la carte « MAJOR UPDATE » de la recherche de
//! l'App Store, écrite dans le dépôt de l'app comme la fiche.
//!
//! ```json
//! {
//!   "reference_name": "Major update {version}",
//!   "badge": "MAJOR_UPDATE",
//!   "when": "minor",
//!   "deep_link": "myapp://whats-new",
//!   "purpose": "APPROPRIATE_FOR_ALL_USERS",
//!   "priority": "NORMAL",
//!   "purchase_requirement": "NO_COST_ASSOCIATED",
//!   "primary_locale": "fr-FR",
//!   "starts_in_days": 3,
//!   "duration_days": 14,
//!   "territories": ["FRA", "BEL"],
//!   "locales": {
//!     "fr-FR": {
//!       "name": "Version {version}",
//!       "short_description": "…",
//!       "long_description": "…",
//!       "card": "event/card.png",
//!       "details": "event/details.png"
//!     }
//!   }
//! }
//! ```
//!
//! Seul `locales` est obligatoire. `{version}` est remplacé partout par le
//! numéro passé à `--version`. `badge`, `purpose` et `priority` portent les
//! noms d'Apple, passés tels quels (`components.schemas.AppEvent`, spec
//! 4.6.1).
//!
//! **Un événement par version, retrouvé par son nom de référence.** Apple ne
//! relie pas un événement à une version : c'est `reference_name`, qui porte
//! le numéro, qui rend la commande rejouable sans doublon.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use super::{Error, Locale};

/// Les longueurs qu'Apple impose aux textes d'un événement, en caractères.
pub const NAME_LIMIT: usize = 30;
pub const SHORT_DESCRIPTION_LIMIT: usize = 50;
pub const LONG_DESCRIPTION_LIMIT: usize = 120;
/// Apple refuse un événement de plus de trente et un jours.
pub const MAX_DURATION_DAYS: u32 = 31;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventFile {
    #[serde(default = "default_reference_name")]
    pub reference_name: String,
    #[serde(default = "default_badge")]
    pub badge: String,
    #[serde(default)]
    pub when: Cadence,
    pub deep_link: Option<String>,
    #[serde(default = "default_purpose")]
    pub purpose: String,
    #[serde(default = "default_priority")]
    pub priority: String,
    /// L'événement demande-t-il un achat ? Apple l'exige avant la revue.
    #[serde(default = "default_purchase_requirement")]
    pub purchase_requirement: String,
    pub primary_locale: Option<String>,
    /// Le délai entre le passage de la commande et le début de l'événement :
    /// la revue d'Apple doit tenir dedans.
    #[serde(default = "default_starts_in_days")]
    pub starts_in_days: u32,
    #[serde(default = "default_duration_days")]
    pub duration_days: u32,
    /// Vide : tous les territoires d'Apple.
    #[serde(default)]
    pub territories: Vec<String>,
    pub locales: BTreeMap<String, EventLocale>,
}

fn default_reference_name() -> String {
    "Major update {version}".into()
}
fn default_badge() -> String {
    "MAJOR_UPDATE".into()
}
// **Trois champs qu'Apple laisse créer vides, puis exige en revue** : sans
// eux l'événement reste `DRAFT` et le dépôt en soumission est refusé par un
// 409 (mesuré le 11 décembre 2026). Ils ont donc une valeur par défaut.
fn default_purpose() -> String {
    "APPROPRIATE_FOR_ALL_USERS".into()
}
fn default_priority() -> String {
    "NORMAL".into()
}
fn default_purchase_requirement() -> String {
    "NO_COST_ASSOCIATED".into()
}
fn default_starts_in_days() -> u32 {
    3
}
fn default_duration_days() -> u32 {
    14
}

/// À quelles versions l'événement part.
///
/// **`minor` par défaut** : Apple réserve le badge « Major Update » aux mises
/// à jour notables, et un événement refusé retarde la soumission qui le
/// porte. Un correctif (`1.2.1`) n'en crée donc pas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cadence {
    /// Les versions `x.y.0` — et `x.y`, `x`.
    #[default]
    Minor,
    Always,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventLocale {
    pub name: String,
    pub short_description: String,
    pub long_description: String,
    /// La carte, 16:9 — relatif au fichier.
    pub card: PathBuf,
    /// La page dépliée, 9:16 — relatif au fichier.
    pub details: PathBuf,
}

impl EventFile {
    /// Lit le fichier, y pose le numéro de version, et vérifie tout ce qui se
    /// vérifie sans Apple.
    pub fn parse(text: &str, version: &str) -> Result<EventFile, Error> {
        let mut file: EventFile = serde_json::from_str(text).map_err(|e| Error::InvalidEventFile(e.to_string()))?;
        let fill = |s: &mut String| *s = s.replace("{version}", version);
        fill(&mut file.reference_name);
        for text in file.locales.values_mut() {
            fill(&mut text.name);
            fill(&mut text.short_description);
            fill(&mut text.long_description);
        }
        file.check()?;
        Ok(file)
    }

    fn check(&self) -> Result<(), Error> {
        let invalid = |why: String| Err(Error::InvalidEventFile(why));
        if self.locales.is_empty() {
            return invalid("`locales` is empty: an event needs at least one language".into());
        }
        if !(1..=MAX_DURATION_DAYS).contains(&self.duration_days) {
            return invalid(format!(
                "duration_days {}: Apple accepts 1 to {MAX_DURATION_DAYS} days",
                self.duration_days
            ));
        }
        if let Some(primary) = &self.primary_locale
            && !self.locales.contains_key(primary)
        {
            return invalid(format!("primary_locale `{primary}` is not one of `locales`"));
        }
        let mut too_long = Vec::new();
        for (code, text) in &self.locales {
            code.parse::<Locale>()?;
            let fields = [
                ("name", &text.name, NAME_LIMIT),
                ("short_description", &text.short_description, SHORT_DESCRIPTION_LIMIT),
                ("long_description", &text.long_description, LONG_DESCRIPTION_LIMIT),
            ];
            for (field, value, limit) in fields {
                let n = value.chars().count();
                if n == 0 {
                    return invalid(format!("{code} {field} is empty"));
                }
                if n > limit {
                    too_long.push(format!("{code} {field}: {n} characters for {limit} allowed (+{})", n - limit));
                }
            }
        }
        if too_long.is_empty() { Ok(()) } else { Err(Error::TextTooLong(too_long)) }
    }

    /// Cette version reçoit-elle un événement ?
    pub fn applies_to(&self, version: &str) -> bool {
        match self.when {
            Cadence::Always => true,
            Cadence::Minor => is_feature_release(version),
        }
    }
}

/// `1.2.0`, `1.2`, `2` : une version qui apporte du nouveau. `1.2.1` : un
/// correctif.
pub fn is_feature_release(version: &str) -> bool {
    version.split('.').nth(2).is_none_or(|patch| patch.chars().all(|c| c == '0'))
}

// ── Ce qu'Apple porte déjà ───────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventId(pub String);

#[derive(Debug, Clone)]
pub struct Event {
    pub id: EventId,
    pub reference_name: String,
    /// `eventState`, tel qu'Apple l'écrit.
    pub state: String,
}

impl Event {
    /// Apple n'accepte d'écriture que sur ces trois états. **Un état inconnu
    /// est tenu pour verrouillé** : ne pas écrire est le repli sûr.
    pub fn is_editable(&self) -> bool {
        matches!(self.state.as_str(), "DRAFT" | "READY_FOR_REVIEW" | "REJECTED")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventPlan {
    Create,
    Update(EventId),
    /// En revue, approuvé, publié, passé : on n'y touche pas.
    Kept {
        id: EventId,
        state: String,
    },
}

/// L'événement de ce nom de référence — un modifiable d'abord, sinon celui
/// qui est déjà parti.
pub fn plan_event(events: &[Event], reference_name: &str) -> EventPlan {
    let mut named = events.iter().filter(|e| e.reference_name == reference_name);
    let editable = named.clone().find(|e| e.is_editable());
    match editable.or_else(|| named.next()) {
        None => EventPlan::Create,
        Some(e) if e.is_editable() => EventPlan::Update(e.id.clone()),
        Some(e) => EventPlan::Kept { id: e.id.clone(), state: e.state.clone() },
    }
}

/// Ce qu'on écrit sur l'événement lui-même.
#[derive(Debug, Clone)]
pub struct EventSettings {
    pub reference_name: String,
    pub badge: String,
    pub deep_link: Option<String>,
    pub purpose: String,
    pub priority: String,
    pub purchase_requirement: String,
    pub primary_locale: Option<String>,
    pub territories: Vec<String>,
    /// Le début et la fin, en date-heure UTC (`2026-12-14T00:00:00Z`).
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone)]
pub struct EventTexts {
    pub name: String,
    pub short_description: String,
    pub long_description: String,
}

// ── Les visuels ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetKind {
    Card,
    Details,
}

impl AssetKind {
    pub fn apple_code(self) -> &'static str {
        match self {
            AssetKind::Card => "EVENT_CARD",
            AssetKind::Details => "EVENT_DETAILS_PAGE",
        }
    }

    pub fn from_apple(code: &str) -> Option<Self> {
        match code {
            "EVENT_CARD" => Some(AssetKind::Card),
            "EVENT_DETAILS_PAGE" => Some(AssetKind::Details),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AssetKind::Card => "card",
            AssetKind::Details => "details",
        }
    }

    /// Largeur et hauteur exigées, en pixels : 16:9 pour la carte, 9:16 pour
    /// la page dépliée.
    pub fn size(self) -> (u32, u32) {
        match self {
            AssetKind::Card => (1920, 1080),
            AssetKind::Details => (1080, 1920),
        }
    }
}

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// La taille d'un PNG, lue dans son en-tête `IHDR` : la signature (8 octets),
/// la longueur et le nom du bloc (8), puis largeur et hauteur en gros-boutiste.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.get(..8)? != PNG_SIGNATURE {
        return None;
    }
    let number = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    Some((number(16)?, number(20)?))
}

/// Un PNG aux mauvaises dimensions est refusé **ici** : Apple l'accepterait à
/// l'envoi, puis le laisserait en échec sans rien dire. Un autre format
/// (JPEG) passe sans mesure.
pub fn check_image(kind: AssetKind, bytes: &[u8]) -> Result<(), String> {
    let (width, height) = kind.size();
    match png_size(bytes) {
        Some(actual) if actual != (width, height) => {
            Err(format!("{}×{} pixels, the {} needs {width}×{height}", actual.0, actual.1, kind.label()))
        }
        _ => Ok(()),
    }
}

/// Un visuel déjà posé sur une localisation d'événement.
#[derive(Debug, Clone)]
pub struct EventImage {
    pub id: String,
    pub kind: Option<AssetKind>,
    pub file_name: String,
    pub size: usize,
    /// `assetDeliveryState.state` : `COMPLETE`, `FAILED`…
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImagePlan {
    /// Le même fichier est déjà en place : rien à envoyer.
    Keep,
    /// Envoyer, après avoir retiré ce qui occupe cet emplacement.
    Upload { remove: Vec<String> },
}

/// Faut-il renvoyer ce visuel ? Même nom, même taille, et arrivé entier :
/// non. Tout autre visuel du même emplacement est retiré d'abord.
pub fn plan_image(existing: &[EventImage], kind: AssetKind, file_name: &str, size: usize) -> ImagePlan {
    let same_slot: Vec<&EventImage> = existing.iter().filter(|i| i.kind == Some(kind)).collect();
    let delivered = |i: &&EventImage| matches!(i.state.as_str(), "COMPLETE" | "UPLOAD_COMPLETE");
    match same_slot.as_slice() {
        [one] if one.file_name == file_name && one.size == size && delivered(one) => ImagePlan::Keep,
        _ => ImagePlan::Upload { remove: same_slot.iter().map(|i| i.id.clone()).collect() },
    }
}

// ── Les dates ────────────────────────────────────────────────────────────

/// Un jour du calendrier, compté depuis le 1ᵉʳ janvier 1970.
///
/// pommier n'a pas de bibliothèque de dates, et n'en a besoin que pour ceci :
/// ajouter des jours à une date et l'écrire. Les deux conversions sont
/// l'algorithme de Howard Hinnant (`days_from_civil`, `civil_from_days`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day(i64);

impl Day {
    pub fn today() -> Day {
        let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default();
        Day(i64::try_from(seconds / 86_400).unwrap_or_default())
    }

    pub fn from_ymd(year: i64, month: u32, day: u32) -> Option<Day> {
        if !(1..=12).contains(&month) || day == 0 {
            return None;
        }
        let y = if month <= 2 { year - 1 } else { year };
        let era = y.div_euclid(400);
        let year_of_era = y.rem_euclid(400);
        let shifted_month = i64::from((month + 9) % 12);
        let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(day) - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        let candidate = Day(era * 146_097 + day_of_era - 719_468);
        // Le 31 février se calcule, mais n'existe pas : il retombe en mars.
        (candidate.ymd() == (year, month, day)).then_some(candidate)
    }

    /// `2026-12-14`, et rien d'autre.
    pub fn parse(text: &str) -> Option<Day> {
        let mut parts = text.split('-');
        let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() || year.len() != 4 || month.len() != 2 || day.len() != 2 {
            return None;
        }
        Day::from_ymd(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)
    }

    pub fn plus(self, days: u32) -> Day {
        Day(self.0 + i64::from(days))
    }

    pub fn ymd(self) -> (i64, u32, u32) {
        let z = self.0 + 719_468;
        let era = z.div_euclid(146_097);
        let day_of_era = z.rem_euclid(146_097);
        let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted_month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 };
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        (year, u32::try_from(month).unwrap_or_default(), u32::try_from(day).unwrap_or_default())
    }

    pub fn date(self) -> String {
        let (year, month, day) = self.ymd();
        format!("{year:04}-{month:02}-{day:02}")
    }

    /// Minuit UTC de ce jour, au format date-heure d'Apple.
    pub fn midnight_utc(self) -> String {
        format!("{}T00:00:00Z", self.date())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"{"locales":{"fr-FR":{
        "name":"Version {version}","short_description":"Du nouveau","long_description":"Ce que la {version} apporte",
        "card":"card.png","details":"details.png"}}}"#;

    fn event(id: &str, name: &str, state: &str) -> Event {
        Event { id: EventId(id.into()), reference_name: name.into(), state: state.into() }
    }

    fn image(id: &str, kind: AssetKind, name: &str, size: usize, state: &str) -> EventImage {
        EventImage { id: id.into(), kind: Some(kind), file_name: name.into(), size, state: state.into() }
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = PNG_SIGNATURE.to_vec();
        bytes.extend_from_slice(&[0, 0, 0, 13]);
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes
    }

    #[test]
    fn the_version_number_fills_the_name_and_the_texts() {
        let file = EventFile::parse(MINIMAL, "1.2.0").expect("fichier valide");
        assert_eq!(file.reference_name, "Major update 1.2.0");
        assert_eq!(file.badge, "MAJOR_UPDATE");
        assert_eq!(file.locales["fr-FR"].name, "Version 1.2.0");
        assert_eq!(file.locales["fr-FR"].long_description, "Ce que la 1.2.0 apporte");
        assert_eq!((file.starts_in_days, file.duration_days), (3, 14));
        assert_eq!(
            (file.purpose.as_str(), file.priority.as_str(), file.purchase_requirement.as_str()),
            ("APPROPRIATE_FOR_ALL_USERS", "NORMAL", "NO_COST_ASSOCIATED"),
            "sans eux Apple refuse la revue"
        );
    }

    /// La limite se mesure **après** le remplacement de `{version}` : c'est
    /// le texte envoyé qu'Apple compte.
    #[test]
    fn a_text_over_its_limit_is_named_once_the_version_is_in() {
        let json = MINIMAL.replace("Version {version}", "La grande mise à jour, la {version}");
        match EventFile::parse(&json, "1.2.0") {
            Err(Error::TextTooLong(lines)) => assert_eq!(lines, ["fr-FR name: 31 characters for 30 allowed (+1)"]),
            other => panic!("attendu TextTooLong, reçu {other:?}"),
        }
        assert!(EventFile::parse(&json, "2").is_ok(), "27 caractères avec un numéro court");
    }

    #[test]
    fn a_file_apple_would_refuse_is_refused_first() {
        let refused = |json: String| matches!(EventFile::parse(&json, "1.2.0"), Err(Error::InvalidEventFile(_)));
        assert!(refused(r#"{"locales":{}}"#.into()));
        assert!(refused(MINIMAL.replacen('{', r#"{"duration_days":32,"#, 1)));
        assert!(refused(MINIMAL.replacen('{', r#"{"duration_days":0,"#, 1)));
        assert!(refused(MINIMAL.replacen('{', r#"{"primary_locale":"en-US","#, 1)));
        assert!(refused(MINIMAL.replacen('{', r#"{"badg":"MAJOR_UPDATE","#, 1)));
        assert!(refused(MINIMAL.replace("Du nouveau", "")));
        assert!(EventFile::parse(&MINIMAL.replacen('{', r#"{"duration_days":31,"#, 1), "1.2.0").is_ok());
        assert!(matches!(EventFile::parse(&MINIMAL.replace("fr-FR", "fr_FR"), "1.2.0"), Err(Error::InvalidLocale(_))));
    }

    #[test]
    fn a_patch_release_gets_no_event_unless_the_file_says_always() {
        assert!(is_feature_release("1.2.0") && is_feature_release("1.2") && is_feature_release("2"));
        assert!(!is_feature_release("1.2.1") && !is_feature_release("1.0.10"));
        let minor = EventFile::parse(MINIMAL, "1.2.1").expect("fichier valide");
        assert!(!minor.applies_to("1.2.1") && minor.applies_to("1.3.0"));
        let always = EventFile::parse(&MINIMAL.replacen('{', r#"{"when":"always","#, 1), "1.2.1").expect("valide");
        assert!(always.applies_to("1.2.1"));
    }

    #[test]
    fn the_event_is_found_by_its_reference_name_never_by_rank() {
        let events = [event("a", "Major update 1.1.0", "PAST"), event("b", "Major update 1.2.0", "DRAFT")];
        assert_eq!(plan_event(&events, "Major update 1.2.0"), EventPlan::Update(EventId("b".into())));
        assert_eq!(plan_event(&events, "Major update 1.3.0"), EventPlan::Create);
        assert_eq!(
            plan_event(&events, "Major update 1.1.0"),
            EventPlan::Kept { id: EventId("a".into()), state: "PAST".into() }
        );
    }

    #[test]
    fn an_editable_event_wins_over_a_locked_one_of_the_same_name() {
        let events = [event("old", "N", "ARCHIVED"), event("new", "N", "REJECTED")];
        assert_eq!(plan_event(&events, "N"), EventPlan::Update(EventId("new".into())));
    }

    #[test]
    fn an_unknown_state_is_never_written_to() {
        assert!(!event("a", "N", "SOMETHING_NEW").is_editable());
        for state in ["WAITING_FOR_REVIEW", "IN_REVIEW", "ACCEPTED", "APPROVED", "PUBLISHED", "PAST", "ARCHIVED"] {
            assert!(!event("a", "N", state).is_editable(), "{state}");
        }
        for state in ["DRAFT", "READY_FOR_REVIEW", "REJECTED"] {
            assert!(event("a", "N", state).is_editable(), "{state}");
        }
    }

    #[test]
    fn a_png_is_measured_against_its_slot() {
        assert_eq!(png_size(&png(1920, 1080)), Some((1920, 1080)));
        assert_eq!(png_size(b"\xFF\xD8\xFF not a png"), None);
        assert!(check_image(AssetKind::Card, &png(1920, 1080)).is_ok());
        assert!(check_image(AssetKind::Details, &png(1080, 1920)).is_ok());
        assert_eq!(
            check_image(AssetKind::Card, &png(1080, 1920)),
            Err("1080×1920 pixels, the card needs 1920×1080".into())
        );
        assert!(check_image(AssetKind::Details, &png(1920, 1080)).is_err());
        assert!(check_image(AssetKind::Card, &png(1920, 1200)).is_err(), "la bonne largeur ne suffit pas");
        assert!(check_image(AssetKind::Card, &png(1280, 1080)).is_err(), "la bonne hauteur non plus");
        assert!(check_image(AssetKind::Card, b"\xFF\xD8\xFF jpeg").is_ok());
    }

    #[test]
    fn the_same_delivered_file_is_not_sent_twice() {
        let present = [
            image("c", AssetKind::Card, "card.png", 10, "COMPLETE"),
            image("d", AssetKind::Details, "details.png", 20, "COMPLETE"),
        ];
        assert_eq!(plan_image(&present, AssetKind::Card, "card.png", 10), ImagePlan::Keep);
        let replace = ImagePlan::Upload { remove: vec!["c".into()] };
        assert_eq!(plan_image(&present, AssetKind::Card, "card.png", 11), replace);
        assert_eq!(plan_image(&present, AssetKind::Card, "new.png", 10), replace);
        assert_eq!(plan_image(&[], AssetKind::Card, "card.png", 10), ImagePlan::Upload { remove: vec![] });
    }

    #[test]
    fn a_failed_or_doubled_image_is_replaced() {
        let failed = [image("c", AssetKind::Card, "card.png", 10, "FAILED")];
        assert_eq!(
            plan_image(&failed, AssetKind::Card, "card.png", 10),
            ImagePlan::Upload { remove: vec!["c".into()] }
        );
        let doubled = [
            image("c1", AssetKind::Card, "card.png", 10, "COMPLETE"),
            image("c2", AssetKind::Card, "card.png", 10, "COMPLETE"),
        ];
        assert_eq!(
            plan_image(&doubled, AssetKind::Card, "card.png", 10),
            ImagePlan::Upload { remove: vec!["c1".into(), "c2".into()] }
        );
    }

    #[test]
    fn days_cross_months_years_and_leap_days() {
        let day = |text: &str| Day::parse(text).expect("date valide");
        assert_eq!(day("1970-01-01"), Day(0));
        assert_eq!(day("2026-12-11").plus(3).midnight_utc(), "2026-12-14T00:00:00Z");
        assert_eq!(day("2026-12-25").plus(14).date(), "2027-01-08");
        assert_eq!(day("2028-02-28").plus(1).date(), "2028-02-29");
        assert_eq!(day("2027-02-28").plus(1).date(), "2027-03-01");
        assert_eq!(day("2000-02-29").plus(366).date(), "2001-03-01");
    }

    #[test]
    fn a_date_that_does_not_exist_is_refused() {
        for text in ["2027-02-29", "2026-13-01", "2026-00-10", "2026-12-00", "2026-12-32", "26-12-11", "2026/12/11"] {
            assert_eq!(Day::parse(text), None, "{text}");
        }
        assert!(Day::parse("2028-02-29").is_some());
    }
}
