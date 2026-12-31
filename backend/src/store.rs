//! Subscription files.

use std::time::Duration;

use crate::{
    platform::{Error, Platform, Result},
    subscriptions::Subscription,
};

const ATTEMPTS: u64 = 5;

fn key(user_id: &str) -> String {
    format!("users/{user_id}/subscriptions.json")
}

/// The list, plus the version (`etag`) of the file it came from.
pub async fn load(
    platform: &impl Platform,
    user_id: &str,
) -> Result<(Vec<Subscription>, Option<String>)> {
    let Some(file) = platform.get(&key(user_id)).await? else {
        return Ok((Vec::new(), None));
    };
    let list = serde_json::from_slice(&file.body).map_err(|err| Error(err.to_string()))?;
    Ok((list, Some(file.etag)))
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
    change: impl Fn(&mut Vec<Subscription>) -> T + Send,
) -> Result<Option<T>> {
    for attempt in 1..=ATTEMPTS {
        let (mut list, etag) = load(platform, user_id).await?;
        let before = list.clone();
        let outcome = change(&mut list);
        if list == before {
            return Ok(Some(outcome));
        }

        let body = serde_json::to_vec(&list).map_err(|err| Error(err.to_string()))?;
        match platform.put_if(&key(user_id), body, etag.as_deref()).await {
            Ok(true) => return Ok(Some(outcome)),
            // `false`: the file changed under us. `Err` includes R2's
            // one-write-per-second limit. Both are worth another try.
            Ok(false) | Err(_) => platform.sleep(Duration::from_millis(300 * attempt)).await,
        }
    }

    Ok(None)
}
