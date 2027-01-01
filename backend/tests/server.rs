use std::net::{IpAddr, Ipv4Addr};

use axum::{Router, response::Redirect, routing::get};
use unopod::{
    platform::MAX_FEED,
    server::{Feeds, is_public},
};

#[test]
fn refuses_private_addresses() {
    for address in [
        "127.0.0.1",
        "10.0.0.1",
        "172.16.0.1",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "0.0.0.0",
        "::1",
        "fd00::1",
        "fe80::1",
        "::ffff:127.0.0.1",
        "64:ff9b::7f00:1",
        "2002:7f00:1::",
    ] {
        assert!(!is_public(address.parse().unwrap()), "{address}");
    }
    for address in ["1.1.1.1", "93.184.216.34", "2606:4700:4700::1111"] {
        assert!(is_public(address.parse().unwrap()), "{address}");
    }
}

/// A small web server on one loopback address. Returns its base URL.
async fn serve(ip: &str, router: Router) -> String {
    let listener = tokio::net::TcpListener::bind((ip, 0)).await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await });
    url
}

fn feed() -> Router {
    Router::new().route("/", get(|| async { "feed" }))
}

#[tokio::test]
async fn refuses_a_private_address_or_name() {
    let url = serve("127.0.0.1", feed()).await;
    let named = url.replace("127.0.0.1", "localhost");
    let guarded = Feeds::new(is_public).unwrap();
    let open = Feeds::new(|_| true).unwrap();

    for url in [&url, &named] {
        // The server is there; only the guard stops the request.
        assert_eq!(open.fetch(url).await.unwrap().body, b"feed");
        assert!(guarded.fetch(url).await.is_err(), "{url}");
    }
}

#[tokio::test]
async fn refuses_a_redirect_to_a_private_address() {
    // Pretend 127.0.0.1 is public and 127.0.0.2 is not.
    fn only_one(ip: IpAddr) -> bool {
        ip == Ipv4Addr::new(127, 0, 0, 1)
    }
    let secret = serve("127.0.0.2", feed()).await;
    let target = secret.clone();
    let redirect = Router::new().route(
        "/",
        get(move || async move { Redirect::temporary(&target) }),
    );
    let url = serve("127.0.0.1", redirect).await;

    let open = Feeds::new(|_| true).unwrap();
    assert_eq!(open.fetch(&url).await.unwrap().body, b"feed");
    assert!(Feeds::new(only_one).unwrap().fetch(&url).await.is_err());
}

#[tokio::test]
async fn gives_up_on_an_oversized_feed() {
    let huge = Router::new().route("/", get(|| async { vec![b'x'; MAX_FEED + 1] }));
    let url = serve("127.0.0.1", huge).await;
    assert!(Feeds::new(|_| true).unwrap().fetch(&url).await.is_err());
}
