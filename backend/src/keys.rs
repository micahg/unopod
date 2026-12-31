//! Auth0's public keys, fetched once and reused.

use std::sync::Mutex;

use jsonwebtoken::jwk::JwkSet;

use crate::platform::{Error, Platform, Result};

const REFRESH_AFTER_MS: u64 = 60 * 60 * 1000;
/// However many strange tokens arrive, ask Auth0 at most this often.
const MIN_GAP_MS: u64 = 60 * 1000;

/// Kept in memory, shared by all requests. A `Mutex` lets only one thread
/// touch the contents at a time.
pub struct KeyCache(Mutex<Option<(JwkSet, u64)>>);

impl KeyCache {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    pub async fn get(&self, platform: &impl Platform, url: &str, key_id: &str) -> Result<JwkSet> {
        let now = platform.now_ms();
        // The lock is released at the end of this line, before any waiting.
        let cached = self.0.lock().expect("key cache lock").clone();

        if let Some((keys, fetched)) = cached {
            let age = now.saturating_sub(fetched);
            let known = keys.find(key_id).is_some();
            if (known && age < REFRESH_AFTER_MS) || (!known && age < MIN_GAP_MS) {
                return Ok(keys);
            }
        }

        let response = platform.fetch(url).await?;
        if response.status != 200 {
            return Err(Error("could not fetch signing keys".into()));
        }
        let keys: JwkSet =
            serde_json::from_slice(&response.body).map_err(|err| Error(err.to_string()))?;
        *self.0.lock().expect("key cache lock") = Some((keys.clone(), now));
        Ok(keys)
    }
}

impl Default for KeyCache {
    fn default() -> Self {
        Self::new()
    }
}
