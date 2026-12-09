//! Le jeton JWT d'App Store Connect — ES256, vingt minutes au plus.
//!
//! JWT = *JSON Web Token* : trois morceaux base64 séparés par des points —
//! un en-tête (`alg`, `kid`), des revendications (*claims* : `iss`, `exp`…),
//! et une signature des deux premiers par la clé privée `.p8`. Apple vérifie
//! la signature avec la clé publique qu'il garde : aucun mot de passe ne
//! circule, et un jeton volé meurt en vingt minutes.
//!
//! `asc.py` en est l'implémentation de référence ; les valeurs viennent de là.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde::Serialize;

use crate::domain::Error;

/// **Le plafond d'Apple, pas un réglage.** Au-delà de vingt minutes, l'API
/// refuse le jeton. On ne peut donc pas monter cette valeur pour couvrir une
/// attente plus longue : il faut renouveler (voir `client.rs`).
pub const LIFETIME: Duration = Duration::from_secs(20 * 60);

/// On reforge avec cette avance, pour qu'une requête partie juste avant
/// l'échéance n'arrive pas après.
pub const MARGIN: Duration = Duration::from_secs(2 * 60);

/// Les trois secrets, tels que les scripts Python les lisaient.
#[derive(Clone)]
pub struct Credentials {
    pub key_id: String,
    pub issuer_id: String,
    /// Le contenu PEM du `.p8` — `-----BEGIN PRIVATE KEY-----…`.
    pub private_key: String,
}

// `Debug` écrit à la main : un `{:?}` distrait ne doit jamais imprimer la clé.
impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("key_id", &self.key_id)
            .field("issuer_id", &self.issuer_id)
            .field("private_key", &"<redacted>")
            .finish()
    }
}

#[derive(Serialize)]
struct Claims<'a> {
    iss: &'a str,
    iat: u64,
    exp: u64,
    aud: &'static str,
}

/// Un jeton signé, et l'instant où il cesse de valoir.
pub struct Token {
    pub value: String,
    pub expires: SystemTime,
}

pub fn forge(c: &Credentials) -> Result<Token, Error> {
    let now = SystemTime::now();
    let iat = now
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Credentials("the system clock is before 1970".into()))?
        .as_secs();
    let claims = Claims { iss: &c.issuer_id, iat, exp: iat + LIFETIME.as_secs(), aud: "appstoreconnect-v1" };
    let mut header = Header::new(Algorithm::ES256);
    header.kid = Some(c.key_id.clone());

    // `from_ec_pem` lit le PKCS#8 que rend Apple (`BEGIN PRIVATE KEY`).
    let key = EncodingKey::from_ec_pem(c.private_key.as_bytes())
        .map_err(|e| Error::Credentials(format!("the private key is not a valid ES256 .p8: {e}")))?;
    let value = jsonwebtoken::encode(&header, &claims, &key)
        .map_err(|e| Error::Credentials(format!("cannot sign the token: {e}")))?;
    Ok(Token { value, expires: now + LIFETIME })
}

/// Un PEM collé dans une variable d'environnement perd parfois ses retours à
/// la ligne — ils deviennent la séquence littérale `\n`. On les rend.
///
/// Et un secret de CI porte parfois la clé **encodée en base64** (fixture
/// Pinkha `LaCleDAPI`) : sans `BEGIN`, on tente de la décoder.
pub fn normalize_pem(raw: &str) -> String {
    use base64::Engine;
    let raw = raw.trim();
    if !raw.contains("BEGIN") {
        let compact: String = raw.split_whitespace().collect();
        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(compact)
            && let Ok(text) = String::from_utf8(bytes)
            && text.contains("BEGIN")
        {
            return text;
        }
    }
    if !raw.contains('\n') && raw.contains("\\n") { raw.replace("\\n", "\n") } else { raw.to_owned() }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Une clé P-256 **jetable**, générée pour ces épreuves
    /// (`openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256`).
    /// Elle n'a jamais été enregistrée chez Apple et n'ouvre rien.
    pub const TEST_KEY: &str = include_str!("../../tests/fixtures/test-key.p8");

    fn creds() -> Credentials {
        Credentials {
            key_id: "ABC123DEFG".into(),
            issuer_id: "00000000-0000-0000-0000-000000000000".into(),
            private_key: TEST_KEY.into(),
        }
    }

    #[test]
    fn the_token_carries_what_apple_reads() {
        let t = forge(&creds()).expect("jeton");
        assert_eq!(t.value.split('.').count(), 3, "un JWT a trois morceaux");
        let header = jsonwebtoken::decode_header(&t.value).expect("en-tête");
        assert_eq!(header.alg, Algorithm::ES256);
        assert_eq!(header.kid.as_deref(), Some("ABC123DEFG"));
    }

    #[test]
    fn an_unreadable_key_is_a_credentials_error() {
        let mut c = creds();
        c.private_key = "not a key".into();
        assert!(matches!(forge(&c), Err(Error::Credentials(_))));
    }

    #[test]
    fn debug_never_prints_the_key() {
        let shown = format!("{:?}", creds());
        assert!(!shown.contains("BEGIN"));
        assert!(shown.contains("<redacted>"));
    }

    #[test]
    fn a_base64_key_is_decoded() {
        use base64::Engine;
        let encoded = base64::engine::general_purpose::STANDARD.encode(TEST_KEY);
        let mut c = creds();
        c.private_key = normalize_pem(&encoded);
        assert!(forge(&c).is_ok());
    }

    #[test]
    fn normalize_restores_newlines() {
        assert_eq!(normalize_pem("a\\nb"), "a\nb");
        assert_eq!(normalize_pem("a\nb"), "a\nb");
    }
}
