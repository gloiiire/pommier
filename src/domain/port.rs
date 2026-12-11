//! Le **port** — ce que le domaine attend d'App Store Connect.
//!
//! Un *trait* : la forme d'un service, sans son implémentation. Le pont avec
//! TS : une `interface` que l'adaptateur `implements`. L'adaptateur réel est
//! `asc::Asc` (HTTP) ; une épreuve écrit un faux sans réseau ni clé — c'est
//! ce que faisait `epreuves.py` avec ses `FauxClient`, mais ici le
//! compilateur vérifie que le faux a la bonne forme.
//!
//! **Chaque méthode rend `Result<_, Error>`** : un seul canal d'échec, écrit
//! dans la signature (voir l'en-tête de `domain/mod.rs`).

use super::showcase::{
    ExistingPlacement, Image, ImageId, LibraryId, Placement, PlacementId, Reservation, UploadOperation,
};
use super::{App, Error, Localizations, Platform, Version, VersionId};

pub trait AppStore {
    // ── Lecture ──────────────────────────────────────────────────────────

    /// Toutes les apps que la clé voit.
    fn apps(&self) -> Result<Vec<App>, Error>;

    /// L'app de ce bundle — exactement celle-là, ou `AppNotFound`.
    fn app(&self, bundle_id: &str) -> Result<App, Error>;

    /// **Toutes** les versions de l'app, pages suivies. Ordre non garanti.
    fn versions(&self, app: &App) -> Result<Vec<Version>, Error>;

    /// Les localisations d'une version, pages suivies.
    fn localizations(&self, version: &VersionId) -> Result<Localizations, Error>;

    /// L'Asset Library de l'app.
    fn library(&self, app: &App) -> Result<LibraryId, Error>;

    /// Les images de la bibliothèque, pages suivies.
    fn images(&self, library: &LibraryId) -> Result<Vec<Image>, Error>;

    fn image(&self, id: &ImageId) -> Result<Image, Error>;

    // ── Écriture ─────────────────────────────────────────────────────────

    /// Réserver une image : Apple rend son identifiant et où pousser les octets.
    fn reserve(&self, library: &LibraryId, file_name: &str, size: usize) -> Result<Reservation, Error>;

    /// Pousser un morceau — **sans** le jeton d'API (adresse signée).
    fn upload(&self, op: &UploadOperation, bytes: &[u8]) -> Result<(), Error>;

    /// Dire à Apple que tous les morceaux sont partis (`uploaded: true`).
    fn commit(&self, image: &ImageId) -> Result<(), Error>;

    fn place(&self, placement: &Placement) -> Result<(), Error>;

    /// Les placements d'une image — Apple ne lit pas la collection
    /// (`GET_COLLECTION` refusé), seulement image par image.
    fn placements(&self, image: &ImageId) -> Result<Vec<ExistingPlacement>, Error>;

    fn remove_placement(&self, id: &PlacementId) -> Result<(), Error>;

    /// Déposer des images en revue — en reprenant la soumission ouverte s'il
    /// y en a une. Rend l'état de la soumission après envoi.
    fn submit(&self, app: &App, platform: Platform, images: &[ImageId]) -> Result<String, Error>;
}

// ── Les ports des livraisons, de la fiche et de l'accessibilité ──────────
//
// Un trait par domaine plutôt qu'un seul géant (*interface segregation*) :
// `asc::Asc` les sert tous, et un faux de test n'écrit que celui qu'il
// éprouve.

use std::collections::BTreeMap;

use super::listing::VersionTexts;
use super::release::{BetaGroup, BetaGroupId, Build, BuildId};
use super::{Locale, LocalizationId};

/// Le contact et les notes que le relecteur d'Apple a sous les yeux.
#[derive(Debug, Clone, Default)]
pub struct ReviewContact {
    pub first_name: String,
    pub last_name: String,
    pub email: String,
    pub phone: String,
    pub demo_account_required: bool,
    /// `None` : ne pas toucher aux notes existantes.
    pub notes: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ReviewDetail {
    pub id: String,
    pub notes: String,
}

/// Une localisation de version, avec ses nouveautés actuelles.
#[derive(Debug, Clone)]
pub struct LocalizedVersion {
    pub id: LocalizationId,
    pub locale: Locale,
    pub whats_new: String,
}

pub trait Releases {
    /// Le build de ce numéro **sur cette plateforme** — l'achat universel
    /// range les builds de l'iPhone et du Mac sous le même numéro daté.
    fn build(&self, app: &App, number: &str, platform: Platform) -> Result<Option<Build>, Error>;
    /// Le `CFBundleShortVersionString` que porte le binaire.
    fn build_version_string(&self, build: &BuildId) -> Result<String, Error>;

    fn beta_groups(&self, app: &App) -> Result<Vec<BetaGroup>, Error>;
    /// Pose les notes de test sur chaque langue du build, ou crée `fallback`.
    /// Rend le nombre de langues posées.
    fn set_beta_notes(&self, build: &BuildId, fallback: &Locale, notes: &str) -> Result<usize, Error>;
    /// 409 toléré : le build est déjà dans le groupe, ce qui est le but.
    fn add_to_beta_group(&self, group: &BetaGroupId, build: &BuildId) -> Result<(), Error>;
    fn beta_review_state(&self, build: &BuildId) -> Result<Option<String>, Error>;
    /// `Ok(None)` : Apple juge la revue inutile (version déjà revue, ou un
    /// build du même train déjà en revue) — le build part quand même.
    fn request_beta_review(&self, build: &BuildId) -> Result<Option<String>, Error>;

    fn create_version(&self, app: &App, platform: Platform, number: &str) -> Result<VersionId, Error>;
    fn rename_version(&self, version: &VersionId, number: &str) -> Result<(), Error>;
    fn review_detail(&self, version: &VersionId) -> Result<Option<ReviewDetail>, Error>;
    fn save_review_detail(
        &self,
        version: &VersionId,
        existing: Option<&str>,
        contact: &ReviewContact,
    ) -> Result<(), Error>;
    /// Réessaie tant qu'Apple n'a pas propagé le build (fixture Pinkha
    /// `LeRattachementAttendLaPropagation`).
    fn attach_build(&self, version: &VersionId, build: &BuildId) -> Result<(), Error>;
    fn localized_versions(&self, version: &VersionId) -> Result<Vec<LocalizedVersion>, Error>;
    fn set_whats_new(&self, localization: &LocalizationId, text: &str) -> Result<(), Error>;
    /// `None` : la question n'a pas pu être posée. **Ne rien trouver n'est
    /// pas trouver zéro.**
    fn screenshot_count(&self, version: &VersionId) -> Option<usize>;
    /// Ouvre (ou reprend) la soumission de la plateforme, y dépose la
    /// version, l'envoie. Rend l'état d'arrivée.
    /// `images` : les images de l'Asset Library à joindre **à la même**
    /// soumission — Apple n'en accepte qu'une ouverte par plateforme, la
    /// vitrine part donc avec la version.
    fn submit_version(
        &self,
        app: &App,
        platform: Platform,
        version: &VersionId,
        images: &[super::showcase::ImageId],
    ) -> Result<String, Error>;
}

pub trait Listing {
    /// Écrit les textes de la version dans cette langue — en créant la
    /// localisation si la version ne l'a pas encore.
    fn write_version_texts(
        &self,
        version: &VersionId,
        locale: &Locale,
        texts: &VersionTexts,
    ) -> Result<LocalizationId, Error>;
    /// Le sous-titre et la politique de confidentialité vivent sur
    /// `appInfoLocalizations`, au niveau de l'app. `Ok(false)` : aucune
    /// fiche d'app modifiable — rien n'est écrit.
    fn write_app_info(
        &self,
        app: &App,
        locale: &Locale,
        subtitle: Option<&str>,
        privacy_url: Option<&str>,
    ) -> Result<bool, Error>;
    fn set_content_rights(&self, app: &App, value: &str) -> Result<(), Error>;
    /// Catégorie et questionnaire d'âge vivent sur la fiche d'app modifiable.
    /// `Ok(false)` : aucune n'est modifiable.
    fn set_category(&self, app: &App, category: &str) -> Result<bool, Error>;
    fn set_age_rating(&self, app: &App, answers: &serde_json::Map<String, serde_json::Value>) -> Result<bool, Error>;
    /// Le palier à zéro du territoire, de maintenant à toujours.
    fn set_free(&self, app: &App, base_territory: &str) -> Result<(), Error>;
    /// Remplace le jeu de ce type par ces fichiers (nom, octets). Une
    /// version hérite des captures de la précédente : créer à côté
    /// empilerait un second jeu, et Apple servirait l'ancien.
    fn replace_screenshots(
        &self,
        localization: &LocalizationId,
        display_type: &str,
        files: &[(String, Vec<u8>)],
    ) -> Result<usize, Error>;
}

/// Une déclaration d'accessibilité, telle qu'Apple la rend.
#[derive(Debug, Clone)]
pub struct Declaration {
    pub id: String,
    pub device_family: String,
    pub state: String,
    /// **Les noms viennent du serveur**, jamais d'ici : ils ne sont
    /// documentés nulle part (ni référence, ni spec OpenAPI 4.6.1).
    pub flags: BTreeMap<String, bool>,
    /// Les attributs **non** booléens (« hors drapeaux » dans
    /// `accessibilite.py`) — montrés en `--verbose`, jamais écrits.
    pub others: BTreeMap<String, String>,
}

pub trait Accessibility {
    fn accessibility_url(&self, app: &App) -> Result<Option<String>, Error>;
    fn set_accessibility_url(&self, app: &App, url: &str) -> Result<(), Error>;
    /// Le code HTTP de l'adresse, redirections suivies.
    fn probe(&self, url: &str) -> Result<u16, Error>;
    fn declarations(&self, app: &App) -> Result<Vec<Declaration>, Error>;
    fn publish_declaration(&self, id: &str, flags: &BTreeMap<String, bool>) -> Result<(), Error>;
}

// ── Les événements in-app ────────────────────────────────────────────────

use super::event::{AssetKind, Event, EventId, EventImage, EventSettings, EventTexts};

pub trait Events {
    /// Tous les événements de l'app, pages suivies. Ordre non garanti.
    fn events(&self, app: &App) -> Result<Vec<Event>, Error>;
    /// Les codes de tous les territoires d'Apple (`FRA`, `USA`…).
    fn territories(&self) -> Result<Vec<String>, Error>;
    fn create_event(&self, app: &App, settings: &EventSettings) -> Result<EventId, Error>;
    fn update_event(&self, event: &EventId, settings: &EventSettings) -> Result<(), Error>;
    /// Écrit les textes dans cette langue — en créant la localisation si
    /// l'événement ne l'a pas encore.
    fn write_event_texts(&self, event: &EventId, locale: &Locale, texts: &EventTexts) -> Result<LocalizationId, Error>;
    fn event_images(&self, localization: &LocalizationId) -> Result<Vec<EventImage>, Error>;
    fn remove_event_image(&self, id: &str) -> Result<(), Error>;
    fn upload_event_image(
        &self,
        localization: &LocalizationId,
        kind: AssetKind,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<(), Error>;
    /// Dépose l'événement dans la soumission ouverte de la plateforme (ou en
    /// ouvre une) — celle que la version rejoindra, puisqu'Apple n'en accepte
    /// qu'une. `send` : l'envoyer aussitôt. Rend l'état de la soumission.
    fn queue_event(&self, app: &App, platform: Platform, event: &EventId, send: bool) -> Result<String, Error>;
    /// Retire l'événement de la soumission ouverte qui le porte. `Ok(false)` :
    /// aucune ne le portait.
    fn withdraw_event(&self, app: &App, event: &EventId) -> Result<bool, Error>;
    fn delete_event(&self, event: &EventId) -> Result<(), Error>;
}
