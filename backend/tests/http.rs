//! The same HTTP tests, run against both ways of hosting the backend.
//!
//!     cargo test --test http -- --ignored
//!
//! `server` needs Docker (for S3). `worker` needs `npm install`. Both need the web app built.
//! Neither touches a real Auth0 tenant or the internet.

use std::{
    net::TcpListener,
    os::unix::process::CommandExt,
    process::{Child, Command},
    time::{Duration, Instant},
};

use aws_sdk_s3::config::{BehaviorVersion, Credentials, Region};
use axum::{Router, routing::get};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};

mod common;
use common::{AUDIENCE, DOMAIN, jwks, token};

const FEED_GUID: &str = "917393e3-1b1e-5cef-ace4-edaa54e1f810";
const FEED_WITH_GUID: &str = r#"<?xml version="1.0"?>
<rss version="2.0" xmlns:podcast="https://podcastindex.org/namespace/1.0">
  <channel>
    <title>Show</title>
    <podcast:guid>917393e3-1b1e-5cef-ace4-edaa54e1f810</podcast:guid>
  </channel>
</rss>"#;
/// Built by `npm run build` in `web/`.
const WEB: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../web/dist");
/// The first version that enforces `If-Match`; 3.8 silently ignores it.
const S3_IMAGE: &str = "localstack/localstack:4.9.2";

/// Stands in for Auth0 and for a podcast publisher.
async fn fake_internet() -> String {
    let jwks = jwks();
    let router = Router::new()
        .route("/jwks.json", get(move || async move { jwks }))
        .route("/feed.xml", get(|| async { FEED_WITH_GUID }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await });
    url
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// The program under test. `Drop` runs when this goes out of scope, even if
/// a test fails, so nothing is left running.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        // The whole process group: `npx` starts further processes.
        let _ = Command::new("kill")
            .args(["-TERM", "--", &format!("-{}", self.0.id())])
            .status();
        let _ = self.0.wait();
    }
}

async fn wait_until_up(url: &str, running: &mut Running, limit: Duration) {
    let started = Instant::now();
    while reqwest::get(url).await.is_err() {
        if let Some(status) = running.0.try_wait().unwrap() {
            panic!("the program under test stopped: {status}");
        }
        assert!(started.elapsed() < limit, "nothing answered at {url}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// A throwaway S3 container.
struct S3(String);

impl Drop for S3 {
    fn drop(&mut self) {
        let _ = Command::new("docker").args(["stop", &self.0]).output();
    }
}

fn docker(args: &[&str]) -> String {
    let output = Command::new("docker").args(args).output().expect("docker");
    assert!(
        output.status.success(),
        "docker {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

/// Starts the container and makes a bucket. Returns its address.
async fn start_s3() -> (S3, String) {
    let container = S3(docker(&[
        "run",
        "-d",
        "--rm",
        "-e",
        "SERVICES=s3",
        "-p",
        "127.0.0.1::4566",
        S3_IMAGE,
    ]));
    let address = docker(&["port", &container.0, "4566"]);
    let endpoint = format!("http://{}", address.lines().next().unwrap());

    let config = aws_sdk_s3::Config::builder()
        .behavior_version(BehaviorVersion::latest())
        .endpoint_url(&endpoint)
        .region(Region::new("us-east-1"))
        .credentials_provider(Credentials::new("test", "test", None, None, "test"))
        .force_path_style(true)
        .build();
    let client = aws_sdk_s3::Client::from_conf(config);
    let started = Instant::now();
    while let Err(error) = client.create_bucket().bucket("unopod-test").send().await {
        assert!(started.elapsed() < Duration::from_secs(60), "{error:?}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    (container, endpoint)
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn server() {
    let internet = fake_internet().await;
    let (_s3, endpoint) = start_s3().await;
    let port = free_port();

    let child = Command::new(env!("CARGO_BIN_EXE_unopod"))
        .env("AUTH0_DOMAIN", DOMAIN)
        .env("AUTH0_AUDIENCE", AUDIENCE)
        .env("AUTH0_JWKS_URL", format!("{internet}/jwks.json"))
        .env("STATIC_DIR", WEB)
        // The fake publisher is on this machine.
        .env("ALLOW_PRIVATE_FEEDS", "true")
        .env("BIND_ADDRESS", format!("127.0.0.1:{port}"))
        .env("S3_BUCKET", "unopod-test")
        .env("S3_ENDPOINT", endpoint)
        .env("AWS_ACCESS_KEY_ID", "test")
        .env("AWS_SECRET_ACCESS_KEY", "test")
        .env("AWS_REGION", "us-east-1")
        .process_group(0)
        .spawn()
        .unwrap();
    let mut running = Running(child);
    let base = format!("http://127.0.0.1:{port}");
    wait_until_up(&base, &mut running, Duration::from_secs(30)).await;

    let huge = Client::new()
        .post(format!("{base}/v1/subscriptions"))
        .body(vec![b'x'; 2 * 1024 * 1024])
        .send()
        .await
        .unwrap();
    assert_eq!(huge.status(), StatusCode::PAYLOAD_TOO_LARGE);

    let health = reqwest::get(format!("{base}/healthz")).await.unwrap();
    assert_eq!(health.status(), StatusCode::OK);

    behaves_like_unopod(&base, &internet).await;
}

#[tokio::test]
#[ignore = "builds and runs the Worker with wrangler"]
async fn worker() {
    let internet = fake_internet().await;
    let port = free_port();
    // Fresh storage, so local development data is left alone.
    let storage = std::env::temp_dir().join(format!("unopod-test-{port}"));

    let child = Command::new("npx")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["wrangler", "dev", "--ip", "127.0.0.1"])
        .args(["--port", &port.to_string()])
        .args(["--inspector-port", &free_port().to_string()])
        .arg("--persist-to")
        .arg(&storage)
        .args(["--var", &format!("AUTH0_DOMAIN:{DOMAIN}")])
        .args(["--var", &format!("AUTH0_AUDIENCE:{AUDIENCE}")])
        .args(["--var", &format!("AUTH0_JWKS_URL:{internet}/jwks.json")])
        .process_group(0)
        .spawn()
        .unwrap();
    let mut running = Running(child);
    let base = format!("http://127.0.0.1:{port}");
    // The first run compiles the Worker.
    wait_until_up(&base, &mut running, Duration::from_secs(600)).await;

    behaves_like_unopod(&base, &internet).await;

    drop(running);
    let _ = std::fs::remove_dir_all(storage);
}

/// Everything here must hold wherever the backend is hosted.
async fn behaves_like_unopod(base: &str, internet: &str) {
    let client = Client::new();
    let list_url = format!("{base}/v1/subscriptions");
    let alice = token("auth0|alice", AUDIENCE);
    let bob = token("auth0|bob", AUDIENCE);

    let list = async |token: &str, query: &str| -> Value {
        let response = client
            .get(format!("{list_url}{query}"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        response.json().await.unwrap()
    };
    let add = async |token: &str, urls: &[&str]| -> (StatusCode, Value) {
        let wanted: Vec<Value> = urls.iter().map(|url| json!({ "feed_url": url })).collect();
        let response = client
            .post(&list_url)
            .bearer_auth(token)
            .json(&json!({ "subscriptions": wanted }))
            .send()
            .await
            .unwrap();
        let status = response.status();
        (status, response.json().await.unwrap_or_default())
    };

    // Signing in.
    let anonymous = client.get(&list_url).send().await.unwrap();
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(anonymous.headers()["www-authenticate"], "Bearer");
    for bad in ["rubbish".to_string(), token("auth0|alice", "https://other")] {
        let response = client.get(&list_url).bearer_auth(bad).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    // Routing.
    let posted = client.post(format!("{base}/v1/deletions/1")).send().await;
    assert_eq!(posted.unwrap().status(), StatusCode::METHOD_NOT_ALLOWED);
    for (method, path, expected) in [
        (
            Method::PUT,
            "/v1/subscriptions",
            StatusCode::METHOD_NOT_ALLOWED,
        ),
        (Method::GET, "/v1/nowhere", StatusCode::NOT_FOUND),
    ] {
        let response = client
            .request(method, format!("{base}{path}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
    }

    // Adding and listing.
    assert_eq!(list(&alice, "").await["total"], 0);
    let (status, added) = add(&alice, &["https://a.example/rss", "nonsense"]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(added["success"].as_array().unwrap().len(), 1);
    assert_eq!(added["failure"].as_array().unwrap().len(), 1);
    add(&alice, &["https://b.example/rss"]).await;

    let all = list(&alice, "").await;
    assert_eq!(all["total"], 2);
    let first = list(&alice, "?per_page=1").await;
    assert_eq!(first["next"], format!("{list_url}?page=2&per_page=1"));
    assert_eq!(
        list(&alice, "?since=2999-01-01T00:00:00Z").await["total"],
        0
    );
    // One user's list is not another's.
    assert_eq!(list(&bob, "").await["total"], 0);

    // Bad input.
    let response = client
        .post(&list_url)
        .bearer_auth(&alice)
        .body("not json")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let (status, _) = add(&alice, &["https://c.example/rss"; 101]).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

    // Writers at the same moment must not overwrite each other. Bob has no
    // file yet, so this covers creating it as well as replacing it.
    let results = tokio::join!(
        add(&bob, &["https://1.example/rss"]),
        add(&bob, &["https://2.example/rss"]),
        add(&bob, &["https://3.example/rss"]),
        add(&bob, &["https://4.example/rss"]),
    );
    for (status, _) in [results.0, results.1, results.2, results.3] {
        assert_eq!(status, StatusCode::OK);
    }
    assert_eq!(list(&bob, "").await["total"], 4);

    // One subscription: read, change, delete.
    let carol = token("auth0|carol", AUDIENCE);
    let send = async |method: Method, path: &str, body: Option<Value>| -> (StatusCode, Value) {
        let mut request = client
            .request(method, format!("{base}/v1/{path}"))
            .bearer_auth(&carol);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        (response.status(), response.json().await.unwrap_or_default())
    };
    let (_, added) = add(&carol, &["https://a.example/rss"]).await;
    let guid = added["success"][0]["guid"].as_str().unwrap().to_string();
    let one = format!("subscriptions/{guid}");

    let (status, got) = send(Method::GET, &one, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(got["feed_url"], "https://a.example/rss");

    let off = json!({ "is_subscribed": false });
    let (status, changed) = send(Method::PATCH, &one, Some(off)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(changed["is_subscribed"], false);
    let (status, _) = send(Method::PATCH, &one, Some(json!({}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Another user can't see it.
    let response = client
        .get(format!("{base}/v1/{one}"))
        .bearer_auth(&bob)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let (status, deleted) = send(Method::DELETE, &one, None).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let deletion = format!("deletions/{}", deleted["deletion_id"]);
    let (status, progress) = send(Method::GET, &deletion, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(progress["status"], "SUCCESS");
    let (status, gone) = send(Method::GET, &one, None).await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(gone["code"], 410);
    let (status, _) = send(Method::GET, "deletions/99", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // After replying, the feed is read and its own GUID adopted.
    let feed_url = format!("{internet}/feed.xml");
    let (_, added) = add(&carol, &[&feed_url]).await;
    let ours = added["success"][0]["guid"].as_str().unwrap().to_string();
    let started = Instant::now();
    loop {
        let (_, got) = send(Method::GET, &format!("subscriptions/{ours}"), None).await;
        if got["new_guid"] == FEED_GUID {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "{got}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // The web app, including a path that only the app itself knows about.
    let index = std::fs::read_to_string(format!("{WEB}/index.html")).expect("build web/ first");
    for path in ["/", "/some/page"] {
        let response = client.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.text().await.unwrap(), index);
    }
}
