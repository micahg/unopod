use chrono::{DateTime, Utc};
use unopod::subscriptions::{NewSubscription, Subscription, add, guid_for, page};
use url::Url;

fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

fn feed(url: &str) -> NewSubscription {
    NewSubscription {
        feed_url: url.into(),
        guid: None,
    }
}

fn listing(list: &[Subscription], query: &str) -> unopod::subscriptions::Page {
    let url = Url::parse(&format!("https://x.example/v1/subscriptions{query}")).unwrap();
    page(list, &url).unwrap()
}

#[test]
fn adds_once_and_reports_bad_urls() {
    let mut list = Vec::new();
    let wanted = [
        feed("https://a.example/rss"),
        feed("a.example/rss"),
        feed("file:///etc/passwd"),
        feed("https://a.example/rss"),
    ];
    let result = add(&mut list, &wanted, at("2026-01-01T00:00:00Z"));

    assert_eq!(list.len(), 1);
    assert_eq!(result.success.len(), 2);
    assert_eq!(result.failure.len(), 2);
}

#[test]
fn guid_ignores_scheme_and_trailing_slash() {
    // The example from the Podcasting 2.0 `guid` documentation.
    assert_eq!(
        guid_for("https://mp3s.nashownotes.com/pc20rss.xml").to_string(),
        "917393e3-1b1e-5cef-ace4-edaa54e1f810"
    );
    assert_eq!(
        guid_for("http://a.example/rss/"),
        guid_for("https://a.example/rss")
    );
}

#[test]
fn adding_again_brings_back_a_deleted_subscription() {
    let mut list = Vec::new();
    let wanted = [feed("https://a.example/rss")];
    add(&mut list, &wanted, at("2026-01-01T00:00:00Z"));
    list[0].deleted = Some(at("2026-02-01T00:00:00Z"));
    list[0].is_subscribed = false;

    assert_eq!(listing(&list, "").total, 0);
    assert_eq!(listing(&list, "?since=2026-01-15T00:00:00Z").total, 1);

    add(&mut list, &wanted, at("2026-03-01T00:00:00Z"));
    assert!(list[0].is_subscribed);
    assert_eq!(list[0].deleted, None);
}

#[test]
fn filters_by_since_and_pages() {
    let mut list = Vec::new();
    for n in 1..=3 {
        let url = format!("https://a.example/{n}");
        add(
            &mut list,
            &[feed(&url)],
            at(&format!("2026-0{n}-01T00:00:00Z")),
        );
    }

    assert_eq!(listing(&list, "?since=2026-01-01T00:00:00Z").total, 2);

    let second = listing(&list, "?page=2&per_page=1");
    assert_eq!(second.total, 3);
    assert_eq!(second.subscriptions[0].feed_url, "https://a.example/2");
    assert!(second.next.unwrap().ends_with("page=3&per_page=1"));
    assert!(second.previous.unwrap().ends_with("page=1&per_page=1"));
}
