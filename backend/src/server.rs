//! Running as an ordinary web server: S3-compatible storage for files, and
//! environment variables for config.

use std::{
    env,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use aws_config::BehaviorVersion;
use aws_sdk_s3::{Client, error::ProvideErrorMetadata, primitives::ByteStream};
use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri, header},
    response::IntoResponse,
    routing::{any, get},
};
use reqwest::{
    dns::{Addrs, Name, Resolve, Resolving},
    redirect,
};
use tower_http::services::{ServeDir, ServeFile};
use url::{Host, Url};

use crate::{
    app,
    keys::KeyCache,
    platform::{Error, Fetched, MAX_FEED, Platform, Result, StoredFile},
};

/// Largest request body accepted.
const MAX_BODY: usize = 1024 * 1024;

struct Server {
    s3: Client,
    bucket: String,
    http: reqwest::Client,
    feeds: Feeds,
}

/// Whether an address is on the public internet. Without this, a user could
/// make the pod request things inside the cluster.
pub fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_multicast()
                || ip.is_documentation()
                // "This network", carrier-grade NAT, benchmarking, reserved.
                || a == 0
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (18..20).contains(&b))
                || a >= 240)
        }
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(v4) => is_public(IpAddr::V4(v4)),
            // Only global unicast, 2000::/3, and not the tunnelling ranges
            // that carry an IPv4 address inside.
            None => {
                let [first, second, ..] = ip.segments();
                (first & 0xe000) == 0x2000
                    && first != 0x2002
                    && !(first == 0x2001 && (second == 0 || second == 0x0db8))
            }
        },
    }
}

/// Which addresses a feed may come from.
type Allowed = fn(IpAddr) -> bool;

/// An address written as numbers skips the name lookup, so check it here.
fn is_allowed(url: &Url, allowed: Allowed) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => allowed(ip.into()),
        Some(Host::Ipv6(ip)) => allowed(ip.into()),
        Some(Host::Domain(_)) => true,
        None => false,
    }
}

/// Looks names up as usual, then drops any address that isn't allowed. The
/// connection is made to exactly what this returns.
struct Filtered(Allowed);

impl Resolve for Filtered {
    fn resolve(&self, name: Name) -> Resolving {
        let allowed = self.0;
        Box::pin(async move {
            let found: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|address| allowed(address.ip()))
                .collect();
            if found.is_empty() {
                return Err("no allowed address".into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

/// Fetches addresses that users typed. The same check applies to the address
/// given, to name lookups and to every redirect.
pub struct Feeds {
    http: reqwest::Client,
    allowed: Allowed,
}

impl Feeds {
    pub fn new(allowed: fn(IpAddr) -> bool) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent("unopod")
            // A proxy would do its own name lookup.
            .no_proxy()
            .dns_resolver(Arc::new(Filtered(allowed)))
            .redirect(redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() > 5 || !is_allowed(attempt.url(), allowed) {
                    attempt.error("redirect refused")
                } else {
                    attempt.follow()
                }
            }))
            .build()
            .map_err(|err| Error(err.to_string()))?;
        Ok(Self { http, allowed })
    }

    pub async fn fetch(&self, url: &str) -> Result<Fetched> {
        let failed = |err: reqwest::Error| Error(err.to_string());
        let url = Url::parse(url).map_err(|err| Error(err.to_string()))?;
        if !is_allowed(&url, self.allowed) {
            return Err(Error("private address refused".into()));
        }
        let mut response = self.http.get(url).send().await.map_err(failed)?;
        let status = response.status().as_u16();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(failed)? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_FEED {
                return Err(Error("feed is too large".into()));
            }
        }
        Ok(Fetched { status, body })
    }
}

/// Built once and shared by every request.
struct Shared {
    server: Server,
    config: app::Config,
    keys: KeyCache,
}

fn required(name: &str) -> Result<String> {
    env::var(name).map_err(|_| Error(format!("{name} is not set")))
}

fn optional(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.is_empty())
}

pub async fn run() -> Result<()> {
    let config = app::Config {
        auth0_domain: required("AUTH0_DOMAIN")?,
        auth0_audience: required("AUTH0_AUDIENCE")?,
        jwks_url: optional("AUTH0_JWKS_URL"),
    };
    let address = optional("BIND_ADDRESS").unwrap_or_else(|| "0.0.0.0:8787".into());

    // Credentials and region come from the usual AWS variables or pod role.
    let aws = aws_config::load_defaults(BehaviorVersion::latest()).await;
    let mut s3 = aws_sdk_s3::config::Builder::from(&aws);
    // For S3-compatible stores such as R2 or LocalStack.
    if let Some(endpoint) = optional("S3_ENDPOINT") {
        s3 = s3.endpoint_url(endpoint).force_path_style(true);
    }

    // Only for tests and development.
    let allowed: Allowed = match optional("ALLOW_PRIVATE_FEEDS").as_deref() {
        Some("true") => |_| true,
        _ => is_public,
    };
    let server = Server {
        feeds: Feeds::new(allowed)?,
        s3: Client::from_conf(s3.build()),
        bucket: required("S3_BUCKET")?,
        http: reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|err| Error(err.to_string()))?,
    };
    // `Arc` lets many threads hold the same value.
    let shared = Arc::new(Shared {
        server,
        config,
        keys: KeyCache::new(),
    });

    // The built web app. Any other path gets `index.html`, so that reloading a
    // page inside the app works.
    let web = optional("STATIC_DIR")
        .map(|dir| ServeDir::new(&dir).fallback(ServeFile::new(format!("{dir}/index.html"))));

    let router = Router::new()
        // For Kubernetes health checks.
        .route("/healthz", get(|| async { "ok" }))
        .route("/v1/{*path}", any(handle));
    let router = match web {
        Some(web) => router.fallback_service(web),
        None => router.fallback(handle),
    }
    .with_state(shared);

    let listener = tokio::net::TcpListener::bind(&address)
        .await
        .map_err(|err| Error(format!("cannot listen on {address}: {err}")))?;
    println!("listening on {address}");
    axum::serve(listener, router)
        .with_graceful_shutdown(stop_requested())
        .await
        .map_err(|err| Error(err.to_string()))
}

/// Kubernetes sends `SIGTERM`; Ctrl-C sends `SIGINT`.
async fn stop_requested() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate()).expect("signal handler");
    tokio::select! {
        _ = terminate.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}

/// Translates between axum's types and the app's.
async fn handle(
    State(shared): State<Arc<Shared>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: axum::body::Body,
) -> axum::response::Response {
    let body: Bytes = match axum::body::to_bytes(body, MAX_BODY).await {
        Ok(body) => body,
        Err(_) => return (StatusCode::PAYLOAD_TOO_LARGE, "request is too large").into_response(),
    };
    let text = |name| {
        headers
            .get(name)
            .and_then(|value: &axum::http::HeaderValue| value.to_str().ok())
    };
    // A server only sees the path, so rebuild the full URL for paging links.
    // The ingress says whether the caller used HTTPS.
    let scheme = match headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
    {
        Some("https") => "https",
        _ => "http",
    };
    let host = text(header::HOST).unwrap_or("localhost");
    let path = uri.path_and_query().map_or("/", |p| p.as_str());
    let Ok(url) = Url::parse(&format!("{scheme}://{host}{path}")) else {
        return (StatusCode::BAD_REQUEST, "bad request URL").into_response();
    };

    let request = app::Request {
        method: method.to_string(),
        url,
        authorization: text(header::AUTHORIZATION).map(String::from),
        body: body.to_vec(),
    };
    let mut response = app::handle(&shared.server, &shared.config, &shared.keys, request).await;
    if let Some(work) = response.follow_up.take() {
        let shared = shared.clone();
        // Runs on its own, after the reply.
        tokio::spawn(async move { app::look_up_guids(&shared.server, work).await });
    }

    let status = StatusCode::from_u16(response.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut reply = (status, response.body).into_response();
    // Drop axum's guess at the content type in favour of the app's.
    reply.headers_mut().remove(header::CONTENT_TYPE);
    for (name, value) in response.headers {
        if let Ok(name) = header::HeaderName::from_bytes(name.as_bytes()) {
            reply
                .headers_mut()
                .insert(name, header::HeaderValue::from_static(value));
        }
    }
    reply
}

impl Platform for Server {
    async fn get(&self, key: &str) -> Result<Option<StoredFile>> {
        let found = self
            .s3
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await;
        let object = match found {
            Ok(object) => object,
            Err(err) if err.as_service_error().is_some_and(|e| e.is_no_such_key()) => {
                return Ok(None);
            }
            Err(err) => return Err(Error(format!("reading {key}: {err:?}"))),
        };
        let etag = object
            .e_tag()
            .ok_or_else(|| Error("stored file has no version".into()))?
            .to_string();
        let body = object
            .body
            .collect()
            .await
            .map_err(|err| Error(err.to_string()))?;
        Ok(Some(StoredFile {
            body: body.into_bytes().to_vec(),
            etag,
        }))
    }

    async fn put_if(&self, key: &str, body: Vec<u8>, etag: Option<&str>) -> Result<bool> {
        let put = self
            .s3
            .put_object()
            .bucket(&self.bucket)
            .key(key)
            .body(ByteStream::from(body));
        let put = match etag {
            Some(etag) => put.if_match(etag),
            None => put.if_none_match("*"),
        };
        match put.send().await {
            Ok(_) => Ok(true),
            // The condition failed, or another conditional write was in progress.
            Err(err)
                if matches!(
                    err.code(),
                    Some("PreconditionFailed" | "ConditionalRequestConflict")
                ) =>
            {
                Ok(false)
            }
            Err(err) => Err(Error(format!("writing {key}: {err:?}"))),
        }
    }

    async fn fetch(&self, url: &str) -> Result<Fetched> {
        let failed = |err: reqwest::Error| Error(err.to_string());
        let response = self.http.get(url).send().await.map_err(failed)?;
        Ok(Fetched {
            status: response.status().as_u16(),
            body: response.bytes().await.map_err(failed)?.to_vec(),
        })
    }

    async fn fetch_feed(&self, url: &str) -> Result<Fetched> {
        self.feeds.fetch(url).await
    }

    fn now_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_millis() as u64)
    }

    async fn sleep(&self, time: Duration) {
        tokio::time::sleep(time).await;
    }
}
