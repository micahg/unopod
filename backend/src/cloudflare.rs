//! Running as a Cloudflare Worker: R2 for files, and Cloudflare's own fetch,
//! clock and config.

use std::time::Duration;

use futures_util::StreamExt;

use worker::{
    Bucket, Conditional, Context, Date, Delay, Env, Fetch, Headers, Request, Response, Result, Url,
    event, send::SendFuture,
};

use crate::{
    app,
    keys::KeyCache,
    platform::{self, Fetched, MAX_FEED, Platform, StoredFile},
};

/// Lasts as long as this copy of the Worker does.
static KEYS: KeyCache = KeyCache::new();

#[event(fetch)]
async fn fetch(mut req: Request, env: Env, ctx: Context) -> Result<Response> {
    let config = app::Config {
        auth0_domain: env.var("AUTH0_DOMAIN")?.to_string(),
        auth0_audience: env.var("AUTH0_AUDIENCE")?.to_string(),
        jwks_url: env.var("AUTH0_JWKS_URL").ok().map(|v| v.to_string()),
    };
    let request = app::Request {
        method: req.method().to_string(),
        url: req.url()?,
        authorization: req.headers().get("Authorization")?,
        // A GET has no body to read.
        body: req.bytes().await.unwrap_or_default(),
    };
    let cloudflare = Cloudflare {
        bucket: env.bucket("BUCKET")?,
    };

    let response = app::handle(&cloudflare, &config, &KEYS, request).await;
    if let Some(work) = response.follow_up {
        // Keeps the Worker alive after the reply has been sent.
        ctx.wait_until(async move { app::look_up_guids(&cloudflare, work).await });
    }

    let headers = Headers::new();
    for (name, value) in response.headers {
        headers.set(name, value)?;
    }
    Ok(Response::from_bytes(response.body)?
        .with_status(response.status)
        .with_headers(headers))
}

struct Cloudflare {
    bucket: Bucket,
}

fn failed(error: worker::Error) -> platform::Error {
    platform::Error(error.to_string())
}

// A Worker has a single thread, so its JavaScript values can't promise `Send`.
// `SendFuture` makes that promise for them, which is safe for that reason.
impl Platform for Cloudflare {
    fn get(&self, key: &str) -> impl Future<Output = platform::Result<Option<StoredFile>>> + Send {
        SendFuture::new(async move {
            let Some(object) = self.bucket.get(key).execute().await.map_err(failed)? else {
                return Ok(None);
            };
            let etag = object.etag();
            let Some(body) = object.body() else {
                return Err(platform::Error("stored file has no body".into()));
            };
            Ok(Some(StoredFile {
                body: body.bytes().await.map_err(failed)?,
                etag,
            }))
        })
    }

    fn put_if(
        &self,
        key: &str,
        body: Vec<u8>,
        etag: Option<&str>,
    ) -> impl Future<Output = platform::Result<bool>> + Send {
        SendFuture::new(async move {
            let only_if = Conditional {
                etag_matches: etag.map(String::from),
                // No file yet: only create it if there is still none.
                etag_does_not_match: etag.is_none().then(|| "*".into()),
                uploaded_before: None,
                uploaded_after: None,
            };
            let saved = self.bucket.put(key, body).only_if(only_if).execute().await;
            Ok(saved.map_err(failed)?.is_some())
        })
    }

    fn fetch(&self, url: &str) -> impl Future<Output = platform::Result<Fetched>> + Send {
        SendFuture::new(async move {
            let url = Url::parse(url).map_err(|err| platform::Error(err.to_string()))?;
            let mut response = Fetch::Url(url).send().await.map_err(failed)?;
            Ok(Fetched {
                status: response.status_code(),
                body: response.bytes().await.map_err(failed)?,
            })
        })
    }

    // Cloudflare's network has no route to anyone's private addresses.
    fn fetch_feed(&self, url: &str) -> impl Future<Output = platform::Result<Fetched>> + Send {
        SendFuture::new(async move {
            let url = Url::parse(url).map_err(|err| platform::Error(err.to_string()))?;
            let mut response = Fetch::Url(url).send().await.map_err(failed)?;
            let status = response.status_code();
            let mut body = Vec::new();
            let mut stream = response.stream().map_err(failed)?;
            while let Some(chunk) = stream.next().await {
                body.extend(chunk.map_err(failed)?);
                if body.len() > MAX_FEED {
                    return Err(platform::Error("feed is too large".into()));
                }
            }
            Ok(Fetched { status, body })
        })
    }

    fn now_ms(&self) -> u64 {
        Date::now().as_millis()
    }

    fn sleep(&self, time: Duration) -> impl Future<Output = ()> + Send {
        SendFuture::new(Delay::from(time))
    }
}
