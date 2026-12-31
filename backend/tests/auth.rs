use std::{
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode, jwk::JwkSet};
use rsa::{RsaPrivateKey, pkcs1::EncodeRsaPrivateKey, traits::PublicKeyParts};
use serde_json::{Value, json};
use unopod::auth::{AuthError, user_id, verify};

const ISSUER: &str = "https://tenant.example/";
const AUDIENCE: &str = "https://api.example";

/// A throwaway key pair, made once per test run.
fn keys() -> &'static (EncodingKey, JwkSet) {
    static KEYS: OnceLock<(EncodingKey, JwkSet)> = OnceLock::new();
    KEYS.get_or_init(|| {
        let private = RsaPrivateKey::new(&mut rand::thread_rng(), 2048).unwrap();
        let public = private.to_public_key();
        let jwks = serde_json::from_value(json!({ "keys": [{
            "kty": "RSA", "kid": "test", "use": "sig", "alg": "RS256",
            "n": URL_SAFE_NO_PAD.encode(public.n().to_bytes_be()),
            "e": URL_SAFE_NO_PAD.encode(public.e().to_bytes_be()),
        }]}))
        .unwrap();
        let der = private.to_pkcs1_der().unwrap();
        (EncodingKey::from_rsa_der(der.as_bytes()), jwks)
    })
}

fn token(kid: &str, change: impl Fn(&mut Value)) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let mut claims = json!({
        "sub": "auth0|abc", "iss": ISSUER, "aud": [AUDIENCE], "exp": now + 600,
    });
    change(&mut claims);

    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(kid.into());
    encode(&header, &claims, &keys().0).unwrap()
}

fn check(token: &str) -> Result<String, AuthError> {
    verify(token, &keys().1, ISSUER, AUDIENCE).map(|claims| claims.sub)
}

#[test]
fn accepts_a_good_token() {
    assert_eq!(check(&token("test", |_| {})).unwrap(), "auth0|abc");
}

#[test]
fn rejects_expired_wrong_or_missing_claims() {
    let bad = [
        token("test", |c| c["exp"] = json!(1_000)),
        token("test", |c| c["iss"] = json!("https://evil.example/")),
        token("test", |c| c["aud"] = json!("https://other.example")),
        token("test", |c| {
            c.as_object_mut().unwrap().remove("aud");
        }),
    ];
    for t in bad {
        assert_eq!(check(&t), Err(AuthError::Invalid));
    }
}

#[test]
fn rejects_unknown_keys_and_tampering() {
    assert_eq!(check(&token("other", |_| {})), Err(AuthError::UnknownKey));

    let good = token("test", |_| {});
    let other = token("test", |c| c["sub"] = json!("auth0|someone-else"));
    // Someone else's claims with our signature.
    let forged = format!(
        "{}.{}",
        other.rsplit_once('.').unwrap().0,
        good.rsplit_once('.').unwrap().1
    );
    assert_eq!(check(&forged), Err(AuthError::Invalid));
    assert_eq!(check("not a token"), Err(AuthError::Invalid));
}

#[test]
fn user_ids_are_stable_and_path_safe() {
    let id = user_id("google-oauth2|123");
    assert_eq!(id, user_id("google-oauth2|123"));
    assert_eq!(id.len(), 64);
    assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
}
