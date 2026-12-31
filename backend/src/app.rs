//! Routes and handlers, using our own request and response types so that any
//! web server can call them.

use chrono::DateTime;
use serde::Serialize;
use url::Url;

use crate::{
    auth,
    keys::KeyCache,
    platform::{Platform, Result},
    store,
    subscriptions::{self, AddRequest, MAX_PER_REQUEST},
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
}

impl Response {
    pub fn text(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            headers: vec![("Content-Type", "text/plain; charset=utf-8")],
            body: message.into().into_bytes(),
        }
    }

    fn json(value: &impl Serialize) -> Self {
        match serde_json::to_vec(value) {
            Ok(body) => Self {
                status: 200,
                headers: vec![("Content-Type", "application/json")],
                body,
            },
            Err(_) => Self::text(500, "internal error"),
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
            Response::text(500, "internal error")
        })
}

fn log(message: &str) {
    #[cfg(target_arch = "wasm32")]
    worker::console_error!("{message}");
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("error: {message}");
}

async fn route(
    platform: &impl Platform,
    config: &Config,
    keys: &KeyCache,
    request: Request,
) -> Result<Response> {
    match (request.method.as_str(), request.url.path()) {
        ("GET" | "POST", "/v1/subscriptions") => {
            // Everything under /v1 needs a signed-in user.
            let Some(user_id) = signed_in_user(platform, config, keys, &request).await? else {
                return Ok(
                    Response::text(401, "sign in required").with("WWW-Authenticate", "Bearer")
                );
            };
            match request.method.as_str() {
                "POST" => add_subscriptions(platform, &request, &user_id).await,
                _ => list_subscriptions(platform, &request, &user_id).await,
            }
        }
        (_, "/v1/subscriptions") => Ok(Response::text(405, "method not allowed")),
        _ => Ok(Response::text(404, "not found")),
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

async fn add_subscriptions(
    platform: &impl Platform,
    request: &Request,
    user_id: &str,
) -> Result<Response> {
    let Ok(body) = serde_json::from_slice::<AddRequest>(&request.body) else {
        return Ok(Response::text(
            400,
            "expected JSON with a `subscriptions` list",
        ));
    };
    if body.subscriptions.len() > MAX_PER_REQUEST {
        return Ok(Response::text(413, "too many subscriptions in one request"));
    }
    let Some(now) = DateTime::from_timestamp_millis(platform.now_ms() as i64) else {
        return Ok(Response::text(500, "clock out of range"));
    };

    let response = store::update(platform, user_id, |list| {
        subscriptions::add(list, &body.subscriptions, now)
    })
    .await?;

    Ok(match response {
        Some(response) => Response::json(&response),
        None => Response::text(503, "busy, please retry").with("Retry-After", "2"),
    })
}

async fn list_subscriptions(
    platform: &impl Platform,
    request: &Request,
    user_id: &str,
) -> Result<Response> {
    let (list, _) = store::load(platform, user_id).await?;
    Ok(match subscriptions::page(&list, &request.url) {
        Ok(page) => Response::json(&page),
        Err(message) => Response::text(400, message),
    })
}
