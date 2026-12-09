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

use super::showcase::{Image, ImageId, LibraryId, Placement, Reservation, UploadOperation};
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

    /// Déposer des images en revue — en reprenant la soumission ouverte s'il
    /// y en a une. Rend l'état de la soumission après envoi.
    fn submit(&self, app: &App, platform: Platform, images: &[ImageId]) -> Result<String, Error>;
}
