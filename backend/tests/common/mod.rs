//! A stand-in for Auth0's signing key, shared by the tests that sign in.

use std::{
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use rsa::{PrivateKey, pkcs1::EncodeRsaPrivateKey, traits::PublicKeyParts};
use serde_json::json;

pub const DOMAIN: &str = "tenant.example";
pub const AUDIENCE: &str = "https://api.example";

/// A throwaway signing key, and the public half as Auth0 would publish it.
fn keys() -> &'static (EncodingKey, String) {
    static KEYS: OnceLock<(EncodingKey, String)> = OnceLock::new();
    KEYS.get_or_init(|| {
        let private = PrivateKey::new(&mut rand::rng(), 2048).unwrap();
        let public = private.to_public_key();
        let jwks = json!({ "keys": [{
            "kty": "RSA", "kid": "test", "use": "sig", "alg": "RS256",
            "n": URL_SAFE_NO_PAD.encode(public.n_bytes()),
            "e": URL_SAFE_NO_PAD.encode(public.e_bytes()),
        }]});
        let der = private.to_pkcs1_der().unwrap();
        (EncodingKey::from_rsa_der(der.as_bytes()), jwks.to_string())
    })
}

pub fn jwks() -> String {
    keys().1.clone()
}

pub fn token(user: &str, audience: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let claims = json!({
        "sub": user, "iss": format!("https://{DOMAIN}/"), "aud": audience, "exp": now + 7200,
    });
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some("test".into());
    encode(&header, &claims, &keys().0).unwrap()
}
