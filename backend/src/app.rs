//! Routes and handlers, using our own request and response types so that any
//! web server can call them.

use chrono::{DateTime, Utc};
use futures_util::future::join_all;
use serde::Serialize;
use serde_json::json;
use url::Url;
use uuid::Uuid;

use crate::{
    auth, feed,
    keys::KeyCache,
    platform::{Error, Platform, Result},
    store,
    subscriptions::{self, AddRequest, Change, Lookup, MAX_PER_REQUEST, Refusal},
};

pub struct Config {
    pub auth0_domain: String,
    pub auth0_audience: String,
    /// Where to get the signing keys. Only tests need to change this.
    pub jwks_url: Option<String>,
}

pub struct Request {
    pub method: String,
    pub url: Url,
    pub authorization: Option<String>,
    pub body: Vec<u8>,
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(&'static str, &'static str)>,
    pub body: Vec<u8>,
    /// Work to do after replying: see `look_up_guids`.
    pub follow_up: Option<FollowUp>,
}

pub struct FollowUp {
    user_id: String,
    lookups: Vec<Lookup>,
}

impl Response {
    pub fn error(status: u16, message: &str) -> Self {
        let mut response = Self::json(&json!({ "code": status, "message": message }));
        response.status = status;
        response
    }

    fn json(value: &impl Serialize) -> Self {
        // Our own types always convert; an empty body would mean a bug.
        Self {
            status: 200,
            headers: vec![("Content-Type", "application/json")],
            body: serde_json::to_vec(value).unwrap_or_default(),
            follow_up: None,
        }
    }

    fn with(mut self, name: &'static str, value: &'static str) -> Self {
        self.headers.push((name, value));
        self
    }
}

pub async fn handle(
    platform: &impl Platform,
    config: &Config,
    keys: &KeyCache,
    request: Request,
) -> Response {
    route(platform, config, keys, request)
        .await
        .unwrap_or_else(|error| {
            // The details go to the log, not to the caller.
            log(&error.0);
            Response::error(500, "internal error")
        })
}

fn log(message: &str) {
    #[cfg(target_arch = "wasm32")]
    worker::console_error!("{message}");
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("error: {message}");
}

/// Which `/v1` address was asked for.
enum Route<'a> {
    Subscriptions,
    Subscription(&'a str),
    Deletion(&'a str),
}

fn parse(path: &str) -> Option<Route<'_>> {
    let parts: Vec<&str> = path.strip_prefix("/v1/")?.split('/').collect();
    match parts[..] {
        ["subscriptions"] => Some(Route::Subscriptions),
        ["subscriptions", guid] => Some(Route::Subscription(guid)),
        ["deletions", id] => Some(Route::Deletion(id)),
        _ => None,
    }
}

async fn route(
    platform: &impl Platform,
    config: &Config,
    keys: &KeyCache,
    request: Request,
) -> Result<Response> {
    let method = request.method.as_str();
    let Some(route) = parse(request.url.path()) else {
        return Ok(Response::error(404, "not found"));
    };
    let allowed = matches!(
        (&route, method),
        (Route::Subscriptions, "GET" | "POST")
            | (Route::Subscription(_), "GET" | "PATCH" | "DELETE")
            | (Route::Deletion(_), "GET")
    );
    if !allowed {
        return Ok(Response::error(405, "method not allowed"));
    }

    // Everything under /v1 needs a signed-in user.
    let Some(user_id) = signed_in_user(platform, config, keys, &request).await? else {
        return Ok(Response::error(401, "sign in required").with("WWW-Authenticate", "Bearer"));
    };

    match route {
        Route::Subscriptions if method == "POST" => {
            add_subscriptions(platform, &request, user_id).await
        }
        Route::Subscriptions => list_subscriptions(platform, &request, &user_id).await,
        Route::Subscription(text) => {
            let Ok(guid) = Uuid::parse_str(text) else {
                return Ok(Response::error(404, "not found"));
            };
            match method {
                "PATCH" => change_subscription(platform, &request, &user_id, guid).await,
                "DELETE" => delete_subscription(platform, &user_id, guid).await,
                _ => get_subscription(platform, &user_id, guid).await,
            }
        }
        Route::Deletion(id) => deletion_status(platform, &user_id, id).await,
    }
}

/// `Ok(None)` means the caller has no valid token.
async fn signed_in_user(
    platform: &impl Platform,
    config: &Config,
    keys: &KeyCache,
    request: &Request,
) -> Result<Option<String>> {
    let header = request.authorization.as_deref().unwrap_or_default();
    let Some(token) = header.strip_prefix("Bearer ") else {
        return Ok(None);
    };
    let Ok(key_id) = auth::key_id(token) else {
        return Ok(None);
    };

    let issuer = format!("https://{}/", config.auth0_domain);
    let jwks_url = config
        .jwks_url
        .clone()
        .unwrap_or_else(|| format!("{issuer}.well-known/jwks.json"));
    let keys = keys.get(platform, &jwks_url, &key_id).await?;

    Ok(auth::verify(token, &keys, &issuer, &config.auth0_audience)
        .ok()
        .map(|claims| auth::user_id(&claims.sub)))
}

fn now(platform: &impl Platform) -> Result<DateTime<Utc>> {
    DateTime::from_timestamp_millis(platform.now_ms() as i64)
        .ok_or_else(|| Error("clock out of range".into()))
}

fn busy() -> Response {
    Response::error(503, "busy, please retry").with("Retry-After", "2")
}

fn refused(refusal: Refusal) -> Response {
    match refusal {
        Refusal::NotFound => Response::error(404, "no such subscription"),
        Refusal::Gone => Response::error(410, "Subscription has been deleted"),
        Refusal::Invalid(message) => Response::error(400, message),
    }
}

async fn add_subscriptions(
    platform: &impl Platform,
    request: &Request,
    user_id: String,
) -> Result<Response> {
    let Ok(body) = serde_json::from_slice::<AddRequest>(&request.body) else {
        return Ok(Response::error(
            400,
            "expected JSON with a `subscriptions` list",
        ));
    };
    if body.subscriptions.len() > MAX_PER_REQUEST {
        return Ok(Response::error(
            413,
            "too many subscriptions in one request",
        ));
    }
    let now = now(platform)?;

    let added = store::update(platform, &user_id, |library| {
        subscriptions::add(&mut library.subscriptions, &body.subscriptions, now)
    })
    .await?;

    let Some(mut added) = added else {
        return Ok(busy());
    };
    let lookups = std::mem::take(&mut added.lookups);
    let mut response = Response::json(&added);
    if !lookups.is_empty() {
        response.follow_up = Some(FollowUp { user_id, lookups });
    }
    Ok(response)
}

/// Reads each new feed for its own `podcast:guid`. The caller already has a
/// reply, so a feed that can't be read just keeps the GUID we made.
pub async fn look_up_guids(platform: &impl Platform, work: FollowUp) {
    // A few at a time, with one write for each group.
    for group in work.lookups.chunks(5) {
        let fetched = join_all(group.iter().map(|lookup| async move {
            let response = platform.fetch_feed(&lookup.feed_url).await.ok()?;
            let guid = feed::podcast_guid(&response.body).filter(|_| response.status == 200)?;
            Some((lookup, guid))
        }))
        .await;
        let found: Vec<(&Lookup, Uuid)> = fetched.into_iter().flatten().collect();
        if found.is_empty() {
            continue;
        }

        let saved = match now(platform) {
            Ok(now) => {
                store::update(platform, &work.user_id, |library| {
                    for (lookup, guid) in &found {
                        let list = &mut library.subscriptions;
                        subscriptions::adopt_feed_guid(list, lookup, *guid, now);
                    }
                })
                .await
            }
            Err(error) => Err(error),
        };
        if let Err(error) = saved {
            log(&error.0);
        }
    }
}

async fn list_subscriptions(
    platform: &impl Platform,
    request: &Request,
    user_id: &str,
) -> Result<Response> {
    let (library, _) = store::load(platform, user_id).await?;
    Ok(
        match subscriptions::page(&library.subscriptions, &request.url) {
            Ok(page) => Response::json(&page),
            Err(message) => Response::error(400, message),
        },
    )
}

async fn get_subscription(platform: &impl Platform, user_id: &str, guid: Uuid) -> Result<Response> {
    let (library, _) = store::load(platform, user_id).await?;
    Ok(match subscriptions::get(&library.subscriptions, guid) {
        Ok(subscription) => Response::json(&subscription),
        Err(refusal) => refused(refusal),
    })
}

async fn change_subscription(
    platform: &impl Platform,
    request: &Request,
    user_id: &str,
    guid: Uuid,
) -> Result<Response> {
    let Ok(change) = serde_json::from_slice::<Change>(&request.body) else {
        return Ok(Response::error(400, "expected a JSON object"));
    };
    let now = now(platform)?;
    let outcome = store::update(platform, user_id, |library| {
        subscriptions::change(&mut library.subscriptions, guid, &change, now)
    })
    .await?;

    Ok(match outcome {
        Some(Ok(changed)) => Response::json(&changed),
        Some(Err(refusal)) => refused(refusal),
        None => busy(),
    })
}

async fn delete_subscription(
    platform: &impl Platform,
    user_id: &str,
    guid: Uuid,
) -> Result<Response> {
    let now = now(platform)?;
    let outcome = store::update(platform, user_id, |library| {
        subscriptions::delete(&mut library.subscriptions, guid, now)
            .map(|()| library.record_deletion())
    })
    .await?;

    Ok(match outcome {
        Some(Ok(id)) => {
            let mut response = Response::json(&json!({
                "deletion_id": id,
                "message": "Deletion request was received and will be processed",
            }));
            response.status = 202;
            response
        }
        Some(Err(refusal)) => refused(refusal),
        None => busy(),
    })
}

/// A deletion is finished in the same write that records it, so a known one has
/// always succeeded.
async fn deletion_status(platform: &impl Platform, user_id: &str, id: &str) -> Result<Response> {
    let (library, _) = store::load(platform, user_id).await?;
    Ok(match id.parse() {
        Ok(id) if library.has_deletion(id) => Response::json(&json!({
            "deletion_id": id,
            "status": "SUCCESS",
            "message": "Subscription deleted successfully",
        })),
        _ => Response::error(404, "no such deletion"),
    })
}
