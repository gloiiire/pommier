//! La **vitrine** — les images de l'Asset Library et leurs placements.
//!
//! Depuis le 5 octobre 2026, une fiche App Store porte des images au-delà de
//! ses captures : un en-tête de page produit, une image de résultats de
//! recherche. Elles vivent à **deux niveaux**, et il faut les deux :
//!
//! ```text
//!   App ──► Asset Library ──► Image            ← téléversée UNE fois, pour l'app
//!                               │
//!                               ▼ placement (kind)
//!   Version ──► Localization (fr-FR) ◄──┘      ← posée par VERSION et par LANGUE
//! ```
//!
//! > Invariant : **une image dans la bibliothèque n'est pas une image sur la
//! > fiche.** Sans placement sur une localisation nommée, Apple la garde,
//! > approuvée, et ne la montre nulle part — c'est ce que l'interface dit à
//! > sa façon : « Browse approved assets to select a header asset » s'affiche
//! > sur la page d'une *version*, pas sur celle de l'app.
//!
//! ## Ce qui est connu, et d'où
//!
//! La référence publique d'Apple et sa spec OpenAPI sont **incomplètes** sur
//! cette API. Tout ce qui suit a été arraché à des réponses du serveur
//! (`bibliotheque.py`, 8 décembre 2026) :
//!
//! | fait | source |
//! |---|---|
//! | `category` et `assetLibrary`, pas `assetCategory`/`appAssetLibrary` | un 409 qui les a nommés |
//! | pas d'empreinte MD5, contrairement aux captures | la requête est refusée avec |
//! | le jeton d'API ne part pas aux adresses de téléversement | elles sont signées |
//! | un placement exige `image` **et** `appStoreVersionLocalization` | « missing a required combination of fields » |
//! | un placement sur une image déjà `APPROVED` est accepté | run ONT 48425475873, 9 déc. 2026 |

use super::LocalizationId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryId(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageId(pub String);

/// Où une image se pose sur la fiche — `AppAssetLibraryPlacementType`.
///
/// **Deux valeurs, et c'est délibéré.** L'énumération d'Apple en porte dix ;
/// les autres sont publicitaires (`SEARCH_RESULTS_ADS_ASSET`,
/// `TODAY_TAB_ADS_ASSET`) et engagent autre chose qu'une fiche. Aucune ne
/// désigne une image « bonne partout » : c'est pourquoi
/// `universelle-5244x2950.png` d'ONT reste en bibliothèque, sans placement.
/// **Un journal qui n'annonce que deux placements est conforme, pas tronqué.**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacementKind {
    /// L'en-tête de la page produit — 3840×1646.
    Header,
    /// L'image des résultats de recherche — 3840×2560.
    SearchResults,
}

impl PlacementKind {
    pub fn apple_code(self) -> &'static str {
        match self {
            PlacementKind::Header => "PRODUCT_PAGE_HEADER_ASSET",
            PlacementKind::SearchResults => "APP_STORE_SEARCH_RESULTS_ASSET",
        }
    }
}

/// L'état d'une image, tel qu'Apple l'écrit (`AppAssetLibraryAssetState`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageState(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFamily {
    /// Réservée, octets pas encore reçus ou pas encore traités.
    InTransit,
    /// Traitée, prête à partir en revue.
    Ready,
    /// Déjà partie en revue, ou acceptée : **ne pas la redéposer**.
    Submitted,
    Rejected,
    /// `ARCHIVED` — retirée du service par App Store Connect.
    Retired,
    Unknown,
}

impl ImageFamily {
    /// Laquelle garder quand plusieurs images portent le même nom : la plus
    /// avancée d'abord. `None` : à ne jamais réutiliser.
    pub fn reuse_rank(self) -> Option<u8> {
        match self {
            ImageFamily::Submitted => Some(0),
            ImageFamily::Ready => Some(1),
            ImageFamily::InTransit => Some(2),
            ImageFamily::Unknown => Some(3),
            ImageFamily::Rejected | ImageFamily::Retired => None,
        }
    }
}

impl ImageState {
    pub fn family(&self) -> ImageFamily {
        match self.0.as_str() {
            "AWAITING_UPLOAD" | "UPLOAD_COMPLETE" | "PROCESSING" => ImageFamily::InTransit,
            // `READY_FOR_REVIEW` est **prête à soumettre**, pas partie : chez
            // Pinkha, des images placées y étaient, et le filtre qui la rangeait
            // parmi les « parties » a écrit « rien à joindre » à tort. Non
            // mesuré directement ; une image déjà jointe rend un 409, toléré.
            "PREPARE_FOR_SUBMISSION" | "READY_FOR_REVIEW" => ImageFamily::Ready,
            "WAITING_FOR_REVIEW" | "IN_REVIEW" | "ACCEPTED" | "APPROVED" => ImageFamily::Submitted,
            // Retirée du service : ni à réutiliser, ni à redéposer.
            "ARCHIVED" => ImageFamily::Retired,
            "REJECTED" | "FAILED" => ImageFamily::Rejected,
            _ => ImageFamily::Unknown,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Image {
    pub id: ImageId,
    pub file_name: String,
    pub state: ImageState,
}

/// Un morceau du téléversement, rendu par Apple à la réservation.
#[derive(Debug, Clone)]
pub struct UploadOperation {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub offset: usize,
    pub length: usize,
}

#[derive(Debug, Clone)]
pub struct Reservation {
    pub image: ImageId,
    pub operations: Vec<UploadOperation>,
}

/// Un placement à poser : quelle image, quel rôle, sur quelle localisation.
#[derive(Debug, Clone)]
pub struct Placement {
    pub image: ImageId,
    pub kind: PlacementKind,
    pub localization: LocalizationId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacementId(pub String);

/// Un placement déjà posé, tel qu'Apple le rend depuis l'image
/// (`appAssetLibraryImages/{id}/placements`, avec
/// `include=appStoreVersionLocalization` — sans, aucune relation).
#[derive(Debug, Clone)]
pub struct ExistingPlacement {
    pub id: PlacementId,
    pub kind: String,
    pub localization: Option<LocalizationId>,
    pub state: String,
}

impl ExistingPlacement {
    pub fn occupies(&self, kind: PlacementKind, localization: &LocalizationId) -> bool {
        self.kind == kind.apple_code() && self.localization.as_ref() == Some(localization) && self.state == "ACTIVE"
    }
}

/// **Un emplacement n'accepte qu'une image par type.** Poser un deuxième
/// en-tête sur la même localisation rend, mesuré le 10 décembre 2026 :
///
/// ```text
/// 409 · This placement group allows at most 1 PRODUCT_PAGE_HEADER_ASSET
///       placements. Delete a placement from the group, then try again.
///       (STATE_ERROR.ASSETS_PER_PLACEMENT_LIMIT_EXCEEDED)
/// ```
///
/// Poser n'est donc **pas** idempotent : la deuxième fois échoue. Le Python
/// avalait ce refus ; pommier le reconnaît et regarde qui occupe la place.
pub const SLOT_TAKEN: &str = "STATE_ERROR.ASSETS_PER_PLACEMENT_LIMIT_EXCEEDED";

pub fn is_slot_taken(e: &super::Error) -> bool {
    matches!(e, super::Error::Apple { status: 409, details, raw, .. }
        if raw.contains(SLOT_TAKEN) || details.iter().any(|d| d.code == SLOT_TAKEN))
}

/// Ce qu'il faut faire d'un fichier local, face à la bibliothèque.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Absent de la bibliothèque : le téléverser.
    Upload,
    /// Déjà là sous ce nom : le réutiliser tel quel (idempotence).
    Reuse(ImageId),
}

/// Le même nom de fichier ne se téléverse pas deux fois.
///
/// **L'idempotence est à ce prix** : une image reposée à chaque livraison
/// s'empilerait en double, et Apple servirait l'une des deux sans dire
/// laquelle.
///
/// **Et un nom ne désigne pas une seule image.** La bibliothèque réelle
/// d'ONT porte huit `01.png` (mesuré le 10 décembre 2026) : des lots
/// successifs, certains `ARCHIVED`. Prendre « le premier homonyme » aurait
/// pu réutiliser une image retirée du service. On garde donc la plus
/// avancée, et jamais une image refusée ou archivée.
pub fn decide(present: &[Image], file_name: &str) -> Decision {
    present
        .iter()
        .filter(|i| i.file_name == file_name)
        .filter_map(|i| i.state.family().reuse_rank().map(|rank| (rank, i)))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, i)| Decision::Reuse(i.id.clone()))
        .unwrap_or(Decision::Upload)
}

/// Les morceaux d'Apple tiennent-ils dans le fichier ?
///
/// Si une opération déborde, découper `bytes[offset..offset + length]`
/// paniquerait. On le vérifie **avant** d'envoyer le premier octet.
pub fn operations_fit(ops: &[UploadOperation], size: usize) -> bool {
    !ops.is_empty() && ops.iter().all(|o| o.offset.checked_add(o.length).is_some_and(|end| end <= size))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(id: &str, name: &str, state: &str) -> Image {
        Image { id: ImageId(id.into()), file_name: name.into(), state: ImageState(state.into()) }
    }

    #[test]
    fn a_present_image_is_reused_even_when_approved() {
        let p = [image("1", "en-tete.png", "APPROVED")];
        assert_eq!(decide(&p, "en-tete.png"), Decision::Reuse(ImageId("1".into())));
        assert_eq!(decide(&p, "recherche.png"), Decision::Upload);
    }

    #[test]
    fn a_rejected_image_is_retried() {
        let p = [image("1", "en-tete.png", "REJECTED")];
        assert_eq!(decide(&p, "en-tete.png"), Decision::Upload);
        // … mais une copie valide sous le même nom l'emporte.
        let p = [image("1", "en-tete.png", "REJECTED"), image("2", "en-tete.png", "APPROVED")];
        assert_eq!(decide(&p, "en-tete.png"), Decision::Reuse(ImageId("2".into())));
    }

    /// La bibliothèque réelle d'ONT : huit homonymes, dont des archivés.
    #[test]
    fn among_homonyms_the_most_advanced_is_reused_never_an_archived_one() {
        let p = [
            image("old", "01.png", "ARCHIVED"),
            image("new", "01.png", "PREPARE_FOR_SUBMISSION"),
            image("live", "01.png", "APPROVED"),
        ];
        assert_eq!(decide(&p, "01.png"), Decision::Reuse(ImageId("live".into())));
        let only_archived = [image("old", "01.png", "ARCHIVED")];
        assert_eq!(decide(&only_archived, "01.png"), Decision::Upload);
    }

    #[test]
    fn overflowing_operations_are_refused() {
        let op = |offset, length| UploadOperation {
            method: "PUT".into(),
            url: String::new(),
            headers: vec![],
            offset,
            length,
        };
        assert!(operations_fit(&[op(0, 10), op(10, 5)], 15));
        assert!(!operations_fit(&[op(0, 10), op(10, 6)], 15));
        assert!(!operations_fit(&[], 15));
        assert!(!operations_fit(&[op(usize::MAX, 2)], 15));
    }

    #[test]
    fn state_families() {
        assert_eq!(ImageState("APPROVED".into()).family(), ImageFamily::Submitted);
        assert_eq!(ImageState("PREPARE_FOR_SUBMISSION".into()).family(), ImageFamily::Ready);
        assert_eq!(ImageState("UPLOAD_COMPLETE".into()).family(), ImageFamily::InTransit);
        assert_eq!(ImageState("SOMETHING_NEW".into()).family(), ImageFamily::Unknown);
    }
}
