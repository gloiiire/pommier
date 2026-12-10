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
    let raw = raw.trim();
    if !raw.contains("BEGIN")
        && let Some(pem) = decode_base64_pem(raw)
    {
        return pem;
    }
    if !raw.contains('\n') && raw.contains("\\n") { raw.replace("\\n", "\n") } else { raw.to_owned() }
}

/// **Tolérant comme Python et Ruby, pas strict comme `base64 --decode`.**
/// Le secret de Pinkha fut écrit pour fastlane, dont `Base64.decode64` ignore
/// tout caractère hors de l'alphabet ; `base64.b64decode` aussi
/// (`validate=False`). Un décodeur strict le refusait — `InvalidKeyFormat`
/// sur la CI de Pinkha le 10 décembre 2026, avec une clé qu'Apple accepte.
///
/// La tolérance ne coûte rien : le résultat n'est retenu que s'il contient
/// `BEGIN`, donc du bruit ne devient jamais une clé.
///
/// Deux lectures, dans l'ordre : celle de Python (on jette ce qui n'est pas
/// de l'alphabet), puis la même après avoir retiré les séquences littérales
/// `\n` et `\r` — un `\` y est du bruit, mais le `n` qui le suit est une
/// lettre de l'alphabet, que la première lecture garderait.
fn decode_base64_pem(raw: &str) -> Option<String> {
    let without_escapes = raw.replace("\\n", "").replace("\\r", "");
    [raw, without_escapes.as_str()].into_iter().find_map(|candidate| {
        let text = String::from_utf8(lenient_base64(candidate)?).ok()?;
        text.contains("BEGIN").then_some(text)
    })
}

fn lenient_base64(text: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
    // `=` n'est légitime qu'en fin de texte : on le retire partout, et le
    // décodeur accepte alors un texte avec ou sans remplissage.
    let alphabet_only: String = text.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/')).collect();
    let config = GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true);
    GeneralPurpose::new(&base64::alphabet::STANDARD, config).decode(alphabet_only).ok()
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

    fn encoded_key() -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(TEST_KEY)
    }

    /// Le secret de Pinkha, fait pour fastlane : la clé en base64, avec des
    /// caractères hors de l'alphabet. Python et Ruby les ignorent ; un
    /// décodeur strict rendait `InvalidKeyFormat`.
    #[test]
    fn a_base64_key_with_stray_characters_is_decoded_like_python() {
        let clean = encoded_key();
        let (head, tail) = clean.split_at(clean.len() / 2);
        let dirty = format!("{head}\r\n.\\ \t{tail}\r\n");
        assert_eq!(normalize_pem(&dirty), TEST_KEY);
        let mut c = creds();
        c.private_key = normalize_pem(&dirty);
        assert!(forge(&c).is_ok());
    }

    #[test]
    fn a_base64_key_without_padding_is_decoded() {
        let clean = encoded_key();
        assert_eq!(normalize_pem(clean.trim_end_matches('=')), TEST_KEY);
    }

    /// Un `\n` littéral : le `\` est du bruit, le `n` une lettre de
    /// l'alphabet. La lecture de Python garderait le `n` et rendrait du bruit ;
    /// la seconde lecture retire la séquence entière.
    #[test]
    fn a_base64_key_split_by_literal_newlines_is_decoded() {
        let clean = encoded_key();
        let wrapped: Vec<String> =
            clean.as_bytes().chunks(64).map(|c| String::from_utf8_lossy(c).into_owned()).collect();
        assert_eq!(normalize_pem(&wrapped.join("\\n")), TEST_KEY);
    }

    /// La tolérance ne fabrique pas de clé : du texte qui ne décode pas en un
    /// PEM est rendu tel quel, et `forge` le refuse ensuite par son nom.
    #[test]
    fn noise_never_becomes_a_key() {
        assert_eq!(normalize_pem("not a key at all"), "not a key at all");
        assert_eq!(normalize_pem("QUJDREVG.!!"), "QUJDREVG.!!", "« ABCDEF » décodé n'est pas un PEM");
        let mut c = creds();
        c.private_key = normalize_pem("QUJDREVG.!!");
        assert!(matches!(forge(&c), Err(Error::Credentials(_))));
    }

    #[test]
    fn normalize_restores_newlines() {
        assert_eq!(normalize_pem("a\\nb"), "a\nb");
        assert_eq!(normalize_pem("a\nb"), "a\nb");
    }
}
