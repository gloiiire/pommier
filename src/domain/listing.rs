//! La **fiche** — ce que la page App Store dit, écrit dans le dépôt de l'app.
//!
//! Les scripts Python portaient leurs textes en dur (`FICHE`, `NOUVEAUTES`,
//! `NOTES`). pommier sert plusieurs apps : le texte vit donc dans un fichier
//! du dépôt consommateur — il se relit en diff, se corrige en pull request,
//! et ne se perd pas.
//!
//! ```json
//! {
//!   "locales": {
//!     "fr-FR": {
//!       "subtitle": "…", "description": "…", "promotional_text": "…",
//!       "keywords": "…", "support_url": "…", "marketing_url": "…",
//!       "privacy_policy_url": "…",
//!       "whats_new": { "1.0.10": "…", "default": "…" }
//!     }
//!   },
//!   "content_rights": "DOES_NOT_USE_THIRD_PARTY_CONTENT",
//!   "review": {
//!     "contact_first_name": "…", "contact_last_name": "…",
//!     "contact_email": "$ASC_CONTACT_EMAIL", "contact_phone": "$ASC_CONTACT_PHONE",
//!     "demo_account_required": false, "notes": "…"
//!   },
//!   "screenshots": { "IOS": { "APP_IPHONE_67": "Captures/iphone-6.9" } }
//! }
//! ```
//!
//! **Une valeur qui commence par `$` se lit dans l'environnement.** Un dépôt
//! public ne porte ni courriel ni téléphone ; la CI les passe en secrets.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Deserialize;

use super::Error;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreFile {
    #[serde(default)]
    pub locales: BTreeMap<String, LocaleText>,
    pub content_rights: Option<String>,
    /// `appCategories` : `PRODUCTIVITY`, `REFERENCE`, `BOOKS`…
    pub category: Option<String>,
    /// Le questionnaire d'âge, **tel qu'Apple nomme ses champs**
    /// (`ageRatingDeclarations`) — passé tel quel, rien n'est deviné ici.
    pub age_rating: Option<serde_json::Map<String, serde_json::Value>>,
    pub price: Option<Price>,
    pub review: Option<ReviewInfo>,
    /// Plateforme Apple (`IOS`, `MAC_OS`) → type d'affichage
    /// (`APP_IPHONE_67`…) → dossier de PNG, relatif au fichier.
    #[serde(default)]
    pub screenshots: BTreeMap<String, BTreeMap<String, PathBuf>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocaleText {
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub promotional_text: Option<String>,
    pub keywords: Option<String>,
    pub support_url: Option<String>,
    pub marketing_url: Option<String>,
    pub privacy_policy_url: Option<String>,
    /// Numéro de version → texte ; `default` sert aux versions absentes.
    #[serde(default)]
    pub whats_new: BTreeMap<String, String>,
}

/// Le prix. Seule la gratuité est prise en charge : un prix payant engage
/// des paliers par territoire, et aucune app servie n'en a besoin.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Price {
    /// `free` — toute autre valeur est refusée à la lecture du fichier.
    pub tier: String,
    /// Le territoire de référence (`FRA`) ; pour une app gratuite, il ne
    /// change rien au prix, mais Apple l'exige.
    pub base_territory: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewInfo {
    pub contact_first_name: String,
    pub contact_last_name: String,
    pub contact_email: String,
    /// Format international obligatoire — « +33 6 … ». Apple refuse le reste.
    pub contact_phone: String,
    #[serde(default)]
    pub demo_account_required: bool,
    /// Semées dans un champ **vide** seulement — voir `submit`.
    pub notes: Option<String>,
}

/// Les longueurs qu'Apple impose, en caractères.
///
/// **Un dépassement est refusé sans être expliqué** : un 409 qui ne nomme ni
/// le champ ni la limite. On mesure donc avant d'envoyer.
pub const LIMITS: [(&str, usize); 5] =
    [("subtitle", 30), ("promotional_text", 170), ("keywords", 100), ("description", 4000), ("whats_new", 4000)];

impl LocaleText {
    /// Les nouveautés de **cette** version, sinon `default`.
    pub fn whats_new_for(&self, version: &str) -> Option<&str> {
        self.whats_new.get(version).or_else(|| self.whats_new.get("default")).map(String::as_str)
    }

    fn fields(&self) -> Vec<(&'static str, &str)> {
        let single = [
            ("subtitle", &self.subtitle),
            ("promotional_text", &self.promotional_text),
            ("keywords", &self.keywords),
            ("description", &self.description),
        ];
        let singles = single.into_iter().filter_map(|(name, value)| value.as_deref().map(|v| (name, v)));
        singles.chain(self.whats_new.values().map(|t| ("whats_new", t.as_str()))).collect()
    }
}

impl StoreFile {
    pub fn parse(text: &str) -> Result<StoreFile, Error> {
        let file: StoreFile = serde_json::from_str(text).map_err(|e| Error::InvalidStoreFile(e.to_string()))?;
        file.check()?;
        Ok(file)
    }

    /// Tout ce qui se vérifie sans Apple : les codes de langue, et chaque
    /// texte contre sa limite — en nommant le champ et l'excédent.
    pub fn check(&self) -> Result<(), Error> {
        let mut too_long = Vec::new();
        for (code, text) in &self.locales {
            code.parse::<super::Locale>()?;
            for (field, value) in text.fields() {
                let limit = LIMITS.iter().find(|(f, _)| *f == field).map(|(_, l)| *l).unwrap_or(usize::MAX);
                let n = value.chars().count();
                if n > limit {
                    too_long.push(format!("{code} {field}: {n} characters for {limit} allowed (+{})", n - limit));
                }
            }
        }
        if let Some(p) = &self.price
            && p.tier != "free"
        {
            return Err(Error::InvalidStoreFile(format!("price.tier `{}`: only `free` is supported", p.tier)));
        }
        if too_long.is_empty() { Ok(()) } else { Err(Error::TextTooLong(too_long)) }
    }
}

/// Ce qu'on écrit sur une localisation de **version** (le sous-titre, lui,
/// vit sur la fiche de l'app).
#[derive(Debug, Clone, Default)]
pub struct VersionTexts {
    pub description: Option<String>,
    pub keywords: Option<String>,
    pub marketing_url: Option<String>,
    pub promotional_text: Option<String>,
    pub support_url: Option<String>,
    /// `None` sur la première version d'une plateforme — Apple refuse qu'elle
    /// en porte.
    pub whats_new: Option<String>,
}

impl VersionTexts {
    pub fn from_locale(t: &LocaleText, whats_new: Option<String>) -> Self {
        VersionTexts {
            description: t.description.clone(),
            keywords: t.keywords.clone(),
            marketing_url: t.marketing_url.clone(),
            promotional_text: t.promotional_text.clone(),
            support_url: t.support_url.clone(),
            whats_new,
        }
    }
}

/// `$NOM` → la variable d'environnement ; toute autre valeur, telle quelle.
pub fn resolve(value: &str) -> Result<String, Error> {
    match value.strip_prefix('$') {
        Some(name) => {
            std::env::var(name).ok().filter(|v| !v.trim().is_empty()).ok_or_else(|| Error::MissingEnv(name.to_owned()))
        }
        None => Ok(value.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_over_its_limit_is_named_with_its_excess() {
        let json = r#"{"locales":{"fr-FR":{"subtitle":"un sous-titre bien trop long pour Apple"}}}"#;
        match StoreFile::parse(json) {
            Err(Error::TextTooLong(lines)) => {
                assert!(lines[0].starts_with("fr-FR subtitle: ") && lines[0].contains("for 30 allowed (+"))
            }
            other => panic!("attendu TextTooLong, reçu {other:?}"),
        }
    }

    #[test]
    fn limits_count_characters_not_bytes() {
        let json = format!(r#"{{"locales":{{"fr-FR":{{"subtitle":"{}"}}}}}}"#, "é".repeat(30));
        assert!(StoreFile::parse(&json).is_ok());
    }

    #[test]
    fn unknown_fields_and_bad_locales_are_refused() {
        assert!(matches!(
            StoreFile::parse(r#"{"locales":{"fr-FR":{"subtitel":"x"}}}"#),
            Err(Error::InvalidStoreFile(_))
        ));
        assert!(matches!(StoreFile::parse(r#"{"locales":{"fr_FR":{}}}"#), Err(Error::InvalidLocale(_))));
    }

    #[test]
    fn whats_new_falls_back_to_default_only() {
        let t = LocaleText {
            whats_new: [("1.0.10".to_string(), "dix".to_string()), ("default".to_string(), "repli".to_string())].into(),
            ..LocaleText::default()
        };
        assert_eq!(t.whats_new_for("1.0.10"), Some("dix"));
        assert_eq!(t.whats_new_for("1.0.11"), Some("repli"));
        assert_eq!(LocaleText::default().whats_new_for("1.0.11"), None);
    }

    #[test]
    fn dollar_values_come_from_the_environment() {
        assert_eq!(resolve("plain").expect("plain"), "plain");
        assert!(matches!(resolve("$POMMIER_SURELY_UNSET_VARIABLE"), Err(Error::MissingEnv(_))));
    }
}
