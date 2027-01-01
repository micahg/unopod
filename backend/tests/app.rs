//! The app on a pretend platform, which can fail on demand. This covers what
//! real storage and a real network rarely do.

use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst},
    },
    time::Duration,
};

use serde_json::{Value, json};
use unopod::{
    app::{self, Config, Request, Response},
    auth::user_id,
    keys::KeyCache,
    platform::{Error, Fetched, Platform, Result, StoredFile},
};

mod common;
use common::{AUDIENCE, DOMAIN, jwks, token};

#[derive(Default)]
struct Fake {
    files: Mutex<HashMap<String, Vec<u8>>>,
    now: AtomicU64,
    storage_down: AtomicBool,
    auth_down: AtomicBool,
    /// How many of the next writes lose to someone else.
    conflicts: AtomicUsize,
    /// How many of the next writes fail outright.
    write_errors: AtomicUsize,
    waits: AtomicUsize,
    key_fetches: Mutex<Vec<String>>,
}

/// Counts down, reporting whether there was anything left.
fn take(count: &AtomicUsize) -> bool {
    count
        .try_update(SeqCst, SeqCst, |n| n.checked_sub(1))
        .is_ok()
}

impl Platform for Fake {
    async fn get(&self, key: &str) -> Result<Option<StoredFile>> {
        if self.storage_down.load(SeqCst) {
            return Err(Error("secret storage detail".into()));
        }
        Ok(self.files.lock().unwrap().get(key).map(|body| StoredFile {
            body: body.clone(),
            etag: "1".into(),
        }))
    }

    async fn put_if(&self, key: &str, body: Vec<u8>, _etag: Option<&str>) -> Result<bool> {
        if take(&self.write_errors) {
            return Err(Error("write failed".into()));
        }
        if take(&self.conflicts) {
            return Ok(false);
        }
        self.files.lock().unwrap().insert(key.into(), body);
        Ok(true)
    }

    async fn fetch(&self, url: &str) -> Result<Fetched> {
        self.key_fetches.lock().unwrap().push(url.into());
        let status = if self.auth_down.load(SeqCst) {
            500
        } else {
            200
        };
        Ok(Fetched {
            status,
            body: jwks().into_bytes(),
        })
    }

    async fn fetch_feed(&self, _url: &str) -> Result<Fetched> {
        Err(Error("publisher is down".into()))
    }

    fn now_ms(&self) -> u64 {
        self.now.load(SeqCst)
    }

    async fn sleep(&self, _time: Duration) {
        self.waits.fetch_add(1, SeqCst);
    }
}

struct World {
    fake: Fake,
    config: Config,
    keys: KeyCache,
}

fn world() -> World {
    World {
        fake: Fake::default(),
        config: Config {
            auth0_domain: DOMAIN.into(),
            auth0_audience: AUDIENCE.into(),
            jwks_url: None,
        },
        keys: KeyCache::new(),
    }
}

impl World {
    async fn call(&self, method: &str, path: &str, token: &str, body: &str) -> Response {
        let request = Request {
            method: method.into(),
            url: format!("https://x.example{path}").parse().unwrap(),
            authorization: Some(format!("Bearer {token}")),
            body: body.into(),
        };
        app::handle(&self.fake, &self.config, &self.keys, request).await
    }

    async fn add(&self) -> Response {
        let body = json!({ "subscriptions": [{ "feed_url": "https://a.example/rss" }] });
        let token = token("alice", AUDIENCE);
        self.call("POST", "/v1/subscriptions", &token, &body.to_string())
            .await
    }

    async fn list(&self) -> Response {
        let token = token("alice", AUDIENCE);
        self.call("GET", "/v1/subscriptions", &token, "").await
    }
}

fn body(response: &Response) -> Value {
    serde_json::from_slice(&response.body).unwrap()
}

#[tokio::test]
async fn reads_a_file_in_the_first_format() {
    let world = world();
    let old = json!([{
        "feed_url": "https://a.example/rss",
        "guid": "917393e3-1b1e-5cef-ace4-edaa54e1f810",
        "is_subscribed": true,
        "subscription_changed": "2026-12-01T00:00:00Z",
    }]);
    let key = format!("users/{}/subscriptions.json", user_id("alice"));
    let files = &world.fake.files;
    files
        .lock()
        .unwrap()
        .insert(key, old.to_string().into_bytes());

    assert_eq!(body(&world.list().await)["total"], 1);
    // It is still there after a write changes the format.
    world.add().await;
    assert_eq!(body(&world.list().await)["total"], 1);
}

#[tokio::test]
async fn retries_a_write_that_loses_or_fails() {
    let world = world();
    world.fake.conflicts.store(2, SeqCst);
    world.fake.write_errors.store(1, SeqCst);

    assert_eq!(world.add().await.status, 200);
    assert_eq!(world.fake.waits.load(SeqCst), 3);
    assert_eq!(body(&world.list().await)["total"], 1);
}

#[tokio::test]
async fn says_busy_when_writes_keep_losing() {
    let world = world();
    world.fake.conflicts.store(usize::MAX, SeqCst);

    let response = world.add().await;
    assert_eq!(response.status, 503);
    assert!(response.headers.contains(&("Retry-After", "2")));
}

#[tokio::test]
async fn hides_the_details_of_a_failure() {
    let world = world();
    world.fake.storage_down.store(true, SeqCst);

    let response = world.list().await;
    assert_eq!(response.status, 500);
    assert_eq!(body(&response)["message"], "internal error");
}

#[tokio::test]
async fn fails_when_signing_keys_cannot_be_fetched() {
    let world = world();
    world.fake.auth_down.store(true, SeqCst);
    assert_eq!(world.list().await.status, 500);
}

#[tokio::test]
async fn fetches_signing_keys_sparingly() {
    let world = world();
    let fetches = || world.fake.key_fetches.lock().unwrap().len();
    world.list().await;
    world.list().await;
    assert_eq!(fetches(), 1);
    assert_eq!(
        world.fake.key_fetches.lock().unwrap()[0],
        "https://tenant.example/.well-known/jwks.json"
    );

    world.fake.now.store(60 * 60 * 1000, SeqCst);
    world.list().await;
    assert_eq!(fetches(), 2);
}

#[tokio::test]
async fn keeps_the_subscription_when_the_feed_cannot_be_read() {
    let world = world();
    let mut response = world.add().await;
    let guid = body(&response)["success"][0]["guid"].clone();

    app::look_up_guids(&world.fake, response.follow_up.take().unwrap()).await;

    let list = body(&world.list().await);
    assert_eq!(list["subscriptions"][0]["guid"], guid);
    assert_eq!(list["subscriptions"][0]["new_guid"], Value::Null);
}
