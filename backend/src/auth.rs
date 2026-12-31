//! Checking Auth0 access tokens. Fetching Auth0's public keys happens elsewhere,
//! so this can be tested without a network.

use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Debug, Deserialize)]
pub struct Claims {
    /// Auth0's name for the user, such as `google-oauth2|1234`.
    pub sub: String,
}

/// An `enum` is one of a fixed set of cases, and `match` must handle all of them.
#[derive(Debug, PartialEq)]
pub enum AuthError {
    /// The token names a key we don't have. Auth0 may have rotated its keys.
    UnknownKey,
    Invalid,
}

/// Which key signed this token.
pub fn key_id(token: &str) -> Result<String, AuthError> {
    let header = decode_header(token).map_err(|_| AuthError::Invalid)?;
    header.kid.ok_or(AuthError::Invalid)
}

pub fn verify(
    token: &str,
    keys: &JwkSet,
    issuer: &str,
    audience: &str,
) -> Result<Claims, AuthError> {
    let key = keys.find(&key_id(token)?).ok_or(AuthError::UnknownKey)?;
    let key = DecodingKey::from_jwk(key).map_err(|_| AuthError::Invalid)?;

    // Only RS256 is accepted, whatever the token's own header claims.
    let mut rules = Validation::new(Algorithm::RS256);
    rules.set_issuer(&[issuer]);
    rules.set_audience(&[audience]);
    rules.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    rules.validate_nbf = true;

    decode::<Claims>(token, &key, &rules)
        .map(|data| data.claims)
        .map_err(|_| AuthError::Invalid)
}

/// The folder name for a user. Hashing avoids odd characters and doesn't
/// reveal which login provider was used.
pub fn user_id(sub: &str) -> String {
    Sha256::digest(sub.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
