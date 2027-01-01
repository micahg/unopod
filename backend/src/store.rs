//! Subscription files.
//!
//! Deletion records live in the same file, so deleting is a single write.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{
    platform::{Error, Platform, Result},
    subscriptions::Subscription,
};

const ATTEMPTS: u64 = 5;
/// Old deletion records are dropped after this many.
const KEPT_DELETIONS: u64 = 100;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Library {
    pub subscriptions: Vec<Subscription>,
    /// The number of the latest deletion; they count up from 1.
    #[serde(default)]
    pub deletions: u64,
}

impl Library {
    pub fn record_deletion(&mut self) -> u64 {
        self.deletions += 1;
        self.deletions
    }

    pub fn has_deletion(&self, id: u64) -> bool {
        id >= 1 && id <= self.deletions && self.deletions - id < KEPT_DELETIONS
    }
}

/// Early files were just the list.
#[derive(Deserialize)]
#[serde(untagged)]
enum Stored {
    Current(Library),
    List(Vec<Subscription>),
}

fn key(user_id: &str) -> String {
    format!("users/{user_id}/subscriptions.json")
}

/// The contents, plus the version (`etag`) of the file they came from.
pub async fn load(platform: &impl Platform, user_id: &str) -> Result<(Library, Option<String>)> {
    let Some(file) = platform.get(&key(user_id)).await? else {
        return Ok((Library::default(), None));
    };
    let stored = serde_json::from_slice(&file.body).map_err(|err| Error(err.to_string()))?;
    let library = match stored {
        Stored::Current(library) => library,
        Stored::List(subscriptions) => Library {
            subscriptions,
            deletions: 0,
        },
    };
    Ok((library, Some(file.etag)))
}

/// Load, change, save. The save only happens if nobody else saved in between;
/// otherwise start again from their version.
///
/// Returns `None` if others kept getting in first.
///
/// `change` is a closure: a function passed in as a value.
pub async fn update<T: Send>(
    platform: &impl Platform,
    user_id: &str,
    change: impl Fn(&mut Library) -> T + Send,
) -> Result<Option<T>> {
    for attempt in 1..=ATTEMPTS {
        let (mut library, etag) = load(platform, user_id).await?;
        let before = library.clone();
        let outcome = change(&mut library);
        if library == before {
            return Ok(Some(outcome));
        }

        let body = serde_json::to_vec(&library).map_err(|err| Error(err.to_string()))?;
        match platform.put_if(&key(user_id), body, etag.as_deref()).await {
            Ok(true) => return Ok(Some(outcome)),
            // `false`: the file changed under us. `Err` includes R2's
            // one-write-per-second limit. Both are worth another try.
            Ok(false) | Err(_) => platform.sleep(Duration::from_millis(300 * attempt)).await,
        }
    }

    Ok(None)
}
