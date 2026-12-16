//! Le client HTTP d'App Store Connect — du transport, rien d'autre.
//!
//! Ce module ne sait pas ce qu'est une version ni une image : il envoie du
//! JSON, rend du JSON, et transforme chaque refus d'Apple en `Error::Apple`
//! **complète**. Le sens est dans `asc/mod.rs`.

use std::cell::RefCell;
use std::time::{Duration, SystemTime};

use serde_json::Value;

use super::token::{self, Credentials, Token};
use crate::domain::{AppleDetail, Error};

pub const API: &str = "https://api.appstoreconnect.apple.com";

/// Les items d'une soumission ne portent **aucune relation** sans `include`
/// (mesuré le 10 décembre 2026 : `relationships: null`). Sans ce paramètre,
/// le contrôle « déjà déposé ? » ne voit jamais rien — et redépose à chaque
/// passage. Le défaut existait aussi dans les scripts Python.
pub const ITEM_RELATIONS: (&str, &str) = ("include", "appStoreVersion,appAssetLibraryImage,appEvent");

/// Le plafond de pages suivies pour une même liste. Apple rend 200 éléments
/// par page au plus : 50 pages, c'est 10 000 objets — bien au-delà d'une app
/// réelle. La borne existe pour qu'un `links.next` qui boucle ne tourne pas à
/// l'infini.
const MAX_PAGES: usize = 50;

/// Les pauses avant chaque nouvel essai d'une **lecture** qui a échoué de
/// façon passagère : deux essais de plus, 2 puis 6 secondes plus tard.
///
/// Les 15 et 16 décembre 2026, deux jobs de Pinkha sont morts sur un `GET`
/// qui avait expiré chez Apple (« timed out reading response »), et ont
/// réussi à la relance manuelle. Une lecture se rejoue sans risque : elle ne
/// change rien. Une écriture, non — un `POST` dont la réponse s'est perdue a
/// pu créer l'objet, et le rejouer le créerait deux fois. Seul `GET` est
/// donc retenté.
const READ_RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(6)];

/// Un échec qu'un nouvel essai peut lever : le réseau, une limite de débit
/// (429), ou un serveur d'Apple momentanément en panne (5xx). Un refus
/// (400, 403, 404, 409…) dira la même chose au second essai.
fn is_transient(e: &Error) -> bool {
    match e {
        Error::Transport { .. } => true,
        Error::Apple { status, .. } => *status == 429 || (500..=599).contains(status),
        _ => false,
    }
}

pub struct Client {
    agent: ureq::Agent,
    credentials: Credentials,
    /// Le jeton courant. **`RefCell`** parce que les méthodes prennent
    /// `&self` (lire Apple ne « modifie » pas le client, vu de l'appelant)
    /// mais doivent pouvoir reforger le jeton à l'échéance : c'est de la
    /// mutabilité *intérieure*, vérifiée à l'exécution plutôt qu'à la
    /// compilation. Un seul fil l'emploie : pas besoin de `Mutex`.
    token: RefCell<Option<Token>>,
    /// Écrire `token renewed` à chaque reforge — utile dans un journal de CI.
    pub verbose: bool,
}

impl Client {
    pub fn new(credentials: Credentials) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .user_agent(concat!("pommier/", env!("CARGO_PKG_VERSION")))
            .build();
        Client { agent, credentials, token: RefCell::new(None), verbose: false }
    }

    /// Le jeton à joindre — reforgé si l'échéance approche.
    ///
    /// Appelé avant **chaque** requête : c'est la leçon de `asc.py` (run
    /// 46656397690, 1er décembre 2026), où un jeton forgé une seule fois
    /// tuait toute attente de plus de vingt minutes d'un `401` — qui
    /// accusait des identifiants pourtant valides.
    fn authorization(&self) -> Result<String, Error> {
        let mut current = self.token.borrow_mut();
        let stale = match current.as_ref() {
            None => true,
            Some(t) => SystemTime::now() + token::MARGIN >= t.expires,
        };
        if stale {
            if current.is_some() && self.verbose {
                eprintln!(" → token renewed");
            }
            *current = Some(token::forge(&self.credentials)?);
        }
        let value = current.as_ref().map(|t| t.value.as_str()).unwrap_or_default();
        Ok(format!("Bearer {value}"))
    }

    /// `path` est relatif (`v1/apps`) ou absolu (un `links.next` d'Apple).
    fn url(path: &str) -> String {
        if path.starts_with("https://") { path.to_owned() } else { format!("{API}/{}", path.trim_start_matches('/')) }
    }

    fn send(&self, method: &str, path: &str, query: &[(&str, &str)], body: Option<&Value>) -> Result<Value, Error> {
        let delays: &[Duration] = if method == "GET" { &READ_RETRY_DELAYS } else { &[] };
        retrying(delays, std::thread::sleep, |attempt| {
            if attempt > 0 && self.verbose {
                eprintln!(" → retry {attempt}/{} of {method} {}", delays.len(), strip_host(path));
            }
            self.send_once(method, path, query, body)
        })
    }

    fn send_once(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Value, Error> {
        let mut request = self.agent.request(method, &Self::url(path)).set("Authorization", &self.authorization()?);
        for (key, value) in query {
            request = request.query(key, value);
        }
        let started = std::time::Instant::now();
        let response = match body {
            Some(b) => request.send_json(b.clone()),
            None => request.call(),
        };
        if self.verbose {
            let status = match &response {
                Ok(r) => r.status().to_string(),
                Err(ureq::Error::Status(s, _)) => s.to_string(),
                Err(ureq::Error::Transport(_)) => "network error".into(),
            };
            trace(method, path, query, &status, started.elapsed());
        }
        match response {
            Ok(r) => read_json(r, path),
            Err(ureq::Error::Status(status, r)) => {
                let raw = r.into_string().unwrap_or_default();
                Err(Error::Apple {
                    status,
                    method: method.to_owned(),
                    path: strip_host(path),
                    details: apple_details(&raw),
                    raw,
                })
            }
            Err(ureq::Error::Transport(t)) => Err(Error::Transport { path: strip_host(path), cause: t.to_string() }),
        }
    }

    pub fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value, Error> {
        self.send("GET", path, query, None)
    }

    /// Tous les éléments de `data`, **pages suivies**.
    ///
    /// `bibliotheque.py` lisait une page de 200 et s'arrêtait : la 201ᵉ image
    /// aurait été déclarée absente, puis reposée en double. Ici, on suit
    /// `links.next` jusqu'au bout.
    pub fn get_all(&self, path: &str, query: &[(&str, &str)]) -> Result<Vec<Value>, Error> {
        let mut all = Vec::new();
        let mut page = self.get(path, query)?;
        for _ in 0..MAX_PAGES {
            if let Some(Value::Array(data)) = page.get_mut("data").map(Value::take) {
                all.extend(data);
            }
            let next = page.pointer("/links/next").and_then(Value::as_str).map(str::to_owned);
            match next {
                // La page suivante porte déjà ses paramètres dans son URL.
                Some(url) => page = self.get(&url, &[])?,
                None => return Ok(all),
            }
        }
        Err(Error::UnreadableResponse {
            path: path.to_owned(),
            cause: format!("more than {MAX_PAGES} pages — Apple's `links.next` seems to loop"),
        })
    }

    pub fn post(&self, path: &str, body: &Value) -> Result<Value, Error> {
        self.send("POST", path, &[], Some(body))
    }

    pub fn patch(&self, path: &str, body: &Value) -> Result<Value, Error> {
        self.send("PATCH", path, &[], Some(body))
    }

    /// 404 toléré : l'objet qu'on voulait absent l'est déjà.
    pub fn delete(&self, path: &str) -> Result<(), Error> {
        match self.send("DELETE", path, &[], None) {
            Err(Error::Apple { status: 404, .. }) => Ok(()),
            other => other.map(drop),
        }
    }

    /// Le code HTTP d'une adresse publique, redirections suivies — sans
    /// jeton : ce n'est pas Apple qu'on interroge.
    pub fn probe(&self, url: &str) -> Result<u16, Error> {
        match self.agent.head(url).timeout(Duration::from_secs(10)).call() {
            Ok(r) => Ok(r.status()),
            Err(ureq::Error::Status(status, _)) => Ok(status),
            Err(ureq::Error::Transport(t)) => Err(Error::Transport { path: url.to_owned(), cause: t.to_string() }),
        }
    }

    /// Pousser un morceau d'octets à une adresse de téléversement d'Apple.
    ///
    /// **Sans le jeton.** Ces adresses sont signées et temporaires ; y joindre
    /// `Authorization` fait refuser la requête. On n'envoie que les en-têtes
    /// qu'Apple a rendus avec l'adresse.
    pub fn upload(&self, method: &str, url: &str, headers: &[(String, String)], bytes: &[u8]) -> Result<(), Error> {
        let mut request = self.agent.request(method, url).timeout(Duration::from_secs(180));
        for (name, value) in headers {
            request = request.set(name, value);
        }
        let path = "upload operation".to_owned();
        let started = std::time::Instant::now();
        let response = request.send_bytes(bytes);
        if self.verbose {
            let status = match &response {
                Ok(r) => r.status().to_string(),
                Err(ureq::Error::Status(s, _)) => s.to_string(),
                Err(ureq::Error::Transport(_)) => "network error".into(),
            };
            // L'adresse signée n'est pas affichée : elle porte une signature
            // temporaire, et rien d'utile à lire.
            eprintln!(
                " · {method:<6} <upload URL> {} bytes  →  {status}  {} ms",
                bytes.len(),
                started.elapsed().as_millis()
            );
        }
        match response {
            Ok(_) => Ok(()),
            Err(ureq::Error::Status(status, r)) => {
                let raw = r.into_string().unwrap_or_default();
                Err(Error::Apple { status, method: method.to_owned(), path, details: Vec::new(), raw })
            }
            Err(ureq::Error::Transport(t)) => Err(Error::Transport { path, cause: t.to_string() }),
        }
    }
}

/// Lance `call` une fois, puis une fois de plus après chaque pause de
/// `delays` tant que l'échec est passager. `sleep` est passé en paramètre
/// pour que les épreuves ne dorment pas.
fn retrying<T>(
    delays: &[Duration],
    mut sleep: impl FnMut(Duration),
    mut call: impl FnMut(usize) -> Result<T, Error>,
) -> Result<T, Error> {
    let mut attempt = 0;
    loop {
        match call(attempt) {
            Err(e) if is_transient(&e) && attempt < delays.len() => {
                sleep(delays[attempt]);
                attempt += 1;
            }
            outcome => return outcome,
        }
    }
}

/// Une ligne de `--verbose` par appel, sur **stderr** (stdout reste aux
/// données) : `· GET v1/apps?limit=200  →  200  143 ms`.
///
/// Les scripts Python n'en montraient aucune ; c'est pourtant la seule vue
/// qui dise **ce qu'on a demandé à Apple**, et dans quel ordre — ce qui a
/// manqué à chaque débogage de l'Asset Library. Ni le jeton ni un corps n'y
/// figurent : seulement la méthode, le chemin et ses paramètres.
fn trace(method: &str, path: &str, query: &[(&str, &str)], status: &str, took: Duration) {
    let mut shown = strip_host(path);
    if let Some(q) = path.split_once('?').map(|(_, q)| q) {
        if !q.contains("cursor=") {
            shown = format!("{shown}?{q}");
        } else {
            shown.push_str("?…next page");
        }
    }
    if !query.is_empty() {
        let params: Vec<String> = query.iter().map(|(k, v)| format!("{k}={v}")).collect();
        shown = format!("{shown}?{}", params.join("&"));
    }
    eprintln!(" · {method:<6} {shown}  →  {status}  {} ms", took.as_millis());
}

/// `https://api.appstoreconnect.apple.com/v1/x?cursor=…` → `v1/x` : un
/// chemin lisible dans un message d'erreur, sans le curseur opaque.
fn strip_host(path: &str) -> String {
    let p = path.strip_prefix(API).unwrap_or(path).trim_start_matches('/');
    p.split('?').next().unwrap_or(p).to_owned()
}

/// Une réponse 2xx → JSON. Une relation créée rend **204 sans corps** :
/// c'est un succès, pas une réponse illisible.
fn read_json(r: ureq::Response, path: &str) -> Result<Value, Error> {
    let text =
        r.into_string().map_err(|e| Error::UnreadableResponse { path: strip_host(path), cause: e.to_string() })?;
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|e| Error::UnreadableResponse { path: strip_host(path), cause: e.to_string() })
}

/// Le tableau `errors` d'Apple, **en entier** — `source.pointer` compris.
///
/// `bibliotheque.py` a tronqué ce message à 70 caractères, et la coupe
/// tombait juste avant le nom du champ manquant. *Un message d'erreur qu'on
/// coupe est une mesure qu'on jette.* Ici, rien n'est coupé.
pub fn apple_details(raw: &str) -> Vec<AppleDetail> {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let text = |e: &Value, key: &str| e.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    let Some(errors) = v.get("errors").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut details = Vec::new();
    for e in errors {
        details.push(AppleDetail {
            code: text(e, "code"),
            title: text(e, "title"),
            detail: text(e, "detail"),
            field: e
                .pointer("/source/pointer")
                .or_else(|| e.pointer("/source/parameter"))
                .and_then(Value::as_str)
                .map(str::to_owned),
        });
        // **Les erreurs associées sont la vraie réponse.** « This resource
        // cannot be reviewed, please check associated errors » ne dit rien :
        // le champ manquant est dans `meta.associatedErrors`, rangé par
        // ressource. Le 11 décembre 2026, un événement refusé en revue ne
        // disait pas pourquoi, faute de les lire.
        let associated = e.pointer("/meta/associatedErrors").and_then(Value::as_object);
        for (resource, list) in associated.into_iter().flatten() {
            for a in list.as_array().into_iter().flatten() {
                details.push(AppleDetail {
                    code: text(a, "code"),
                    title: text(a, "title"),
                    detail: text(a, "detail"),
                    field: Some(resource.clone()),
                });
            }
        }
    }
    details
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timeout() -> Error {
        Error::Transport { path: "v1/builds".into(), cause: "timed out reading response".into() }
    }

    fn apple(status: u16) -> Error {
        Error::Apple { status, method: "GET".into(), path: "v1/x".into(), details: Vec::new(), raw: String::new() }
    }

    /// Rejoue `outcomes` dans l'ordre ; rend les pauses prises et le nombre
    /// d'appels.
    fn replay(delays: &[Duration], outcomes: Vec<Result<u8, Error>>) -> (Result<u8, Error>, Vec<Duration>, usize) {
        let mut outcomes = outcomes.into_iter();
        let mut slept = Vec::new();
        let mut calls = 0;
        let result = retrying(
            delays,
            |d| slept.push(d),
            |_| {
                calls += 1;
                outcomes.next().unwrap_or(Ok(0))
            },
        );
        (result, slept, calls)
    }

    #[test]
    fn a_read_that_timed_out_is_tried_again_after_a_growing_pause() {
        let (result, slept, calls) = replay(&READ_RETRY_DELAYS, vec![Err(timeout()), Err(apple(503)), Ok(7)]);
        assert_eq!(result.ok(), Some(7));
        assert_eq!(slept, READ_RETRY_DELAYS);
        assert_eq!(calls, 3);
    }

    #[test]
    fn after_the_last_pause_the_failure_is_returned_as_is() {
        let (result, slept, calls) =
            replay(&READ_RETRY_DELAYS, vec![Err(timeout()), Err(timeout()), Err(timeout()), Ok(7)]);
        assert!(matches!(result, Err(Error::Transport { .. })));
        assert_eq!((slept.len(), calls), (2, 3));
    }

    #[test]
    fn a_refusal_is_not_tried_again() {
        for status in [400, 401, 403, 404, 409, 422] {
            let (result, slept, calls) = replay(&READ_RETRY_DELAYS, vec![Err(apple(status)), Ok(7)]);
            assert!(matches!(result, Err(Error::Apple { .. })), "{status}");
            assert_eq!((slept.len(), calls), (0, 1), "{status}");
        }
        let (_, slept, _) = replay(&READ_RETRY_DELAYS, vec![Err(apple(429)), Ok(7)]);
        assert_eq!(slept.len(), 1, "429 : la limite de débit passe");
    }

    /// Une écriture n'a aucune pause : `send` lui passe une liste vide.
    #[test]
    fn a_write_is_never_tried_again() {
        let (result, slept, calls) = replay(&[], vec![Err(timeout()), Ok(7)]);
        assert!(matches!(result, Err(Error::Transport { .. })));
        assert_eq!((slept.len(), calls), (0, 1));
    }

    fn client() -> Client {
        Client::new(Credentials {
            key_id: "ABC123DEFG".into(),
            issuer_id: "00000000-0000-0000-0000-000000000000".into(),
            private_key: token::tests::TEST_KEY.into(),
        })
    }

    /// Le correctif du `401` du 1er décembre 2026 (run 46656397690) : un
    /// jeton qui expire dans moins de `MARGIN` est **reforgé** avant la
    /// requête, au lieu de partir et d'être refusé.
    #[test]
    fn a_token_close_to_expiry_is_reforged() {
        let c = client();
        let stale = "stale.token.value".to_string();
        *c.token.borrow_mut() =
            Some(Token { value: stale.clone(), expires: SystemTime::now() + Duration::from_secs(60) });
        let header = c.authorization().expect("autorisation");
        assert_ne!(header, format!("Bearer {stale}"), "un jeton à une minute de sa fin ne doit pas partir");
        assert!(header.starts_with("Bearer ey"), "un vrai JWT a été forgé");
    }

    #[test]
    fn a_fresh_token_is_reused() {
        let c = client();
        let first = c.authorization().expect("premier");
        let second = c.authorization().expect("second");
        assert_eq!(first, second, "pas de reforge sans raison");
    }

    /// L'attente d'un build doit dépasser la vie du jeton : sinon le
    /// renouvellement ne servirait à rien, et l'épreuve du dessus non plus.
    #[test]
    fn the_build_wait_outlives_the_token() {
        let wait = Duration::from_secs(crate::commands::build::DEFAULT_WAIT_MINUTES * 60);
        assert!(wait > token::LIFETIME, "{wait:?} ≤ {:?}", token::LIFETIME);
    }

    /// La réponse du 8 décembre 2026, qui a nommé `category` mieux que la doc.
    #[test]
    fn apple_errors_keep_the_faulty_field() {
        let raw = r#"{"errors":[
          {"status":"409","code":"ENTITY_ERROR.ATTRIBUTE.UNKNOWN",
           "title":"The provided entity includes an unknown attribute",
           "detail":"'assetCategory' is not an attribute on the resource 'appAssetLibraryImages'",
           "source":{"pointer":"/data/attributes/assetCategory"}},
          {"status":"409","code":"ENTITY_ERROR.ATTRIBUTE.REQUIRED",
           "title":"The provided entity is missing a required attribute",
           "detail":"You must provide a value for the attribute 'category'",
           "source":{"pointer":"/data/attributes/category"}}]}"#;
        let d = apple_details(raw);
        assert_eq!(d.len(), 2);
        assert_eq!(d[1].field.as_deref(), Some("/data/attributes/category"));
        assert!(d[0].detail.contains("assetCategory"));
    }

    #[test]
    fn a_non_json_body_yields_no_details() {
        assert!(apple_details("<html>502</html>").is_empty());
    }

    /// La forme mesurée le 11 décembre 2026 : l'erreur de tête ne dit rien,
    /// la cause est dans `meta.associatedErrors`, rangée par ressource.
    #[test]
    fn associated_errors_follow_the_error_that_points_at_them() {
        let raw = r#"{"errors":[{"code":"STATE_ERROR.ENTITY_STATE_INVALID","title":"not in valid state",
            "detail":"This resource cannot be reviewed, please check associated errors to see why.",
            "meta":{"associatedErrors":{"/v1/appEvents/42":[
                {"code":"ENTITY_ERROR.ATTRIBUTE.REQUIRED","title":"missing","detail":"You must provide a value for the attribute 'purpose'"}
            ]}}}]}"#;
        let d = apple_details(raw);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].code, "STATE_ERROR.ENTITY_STATE_INVALID");
        assert_eq!(d[1].field.as_deref(), Some("/v1/appEvents/42"));
        assert!(d[1].detail.contains("'purpose'"));
    }

    #[test]
    fn urls_and_paths() {
        assert_eq!(Client::url("v1/apps"), "https://api.appstoreconnect.apple.com/v1/apps");
        assert_eq!(Client::url("https://x/y?cursor=a"), "https://x/y?cursor=a");
        assert_eq!(strip_host("https://api.appstoreconnect.apple.com/v1/apps?cursor=Zz"), "v1/apps");
    }
}
