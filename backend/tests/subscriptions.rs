use chrono::{DateTime, Utc};
use unopod::subscriptions::{
    Change, NewSubscription, Refusal, Subscription, add, adopt_feed_guid, change, delete, get,
    guid_for, page,
};
use url::Url;
use uuid::Uuid;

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

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

/// One subscription with GUID `id(1)`.
fn one() -> Vec<Subscription> {
    let mut list = Vec::new();
    let wanted = NewSubscription {
        feed_url: "https://a.example/rss".into(),
        guid: Some(id(1).to_string()),
    };
    add(&mut list, &[wanted], at("2026-01-01T00:00:00Z"));
    list
}

fn new_guid(n: u128) -> Change {
    Change {
        new_guid: Some(id(n).to_string()),
        ..Change::default()
    }
}

#[test]
fn follows_a_chain_of_guid_changes() {
    let mut list = one();
    change(&mut list, id(1), &new_guid(2), at("2026-02-01T00:00:00Z")).unwrap();
    // Changing through the oldest GUID applies to the newest entry.
    change(&mut list, id(1), &new_guid(3), at("2026-03-01T00:00:00Z")).unwrap();

    for asked in [1, 2] {
        let seen = get(&list, id(asked)).unwrap();
        assert_eq!((seen.guid, seen.new_guid), (id(asked), Some(id(3))));
    }
    assert_eq!(get(&list, id(3)).unwrap().new_guid, None);

    // A full listing starts from the first GUID; a catch-up from the one the
    // client would already have.
    let all = listing(&list, "");
    assert_eq!(all.total, 1);
    assert_eq!(all.subscriptions[0].guid, id(1));
    let since = listing(&list, "?since=2026-02-15T00:00:00Z");
    assert_eq!(since.total, 1);
    assert_eq!(since.subscriptions[0].guid, id(2));
    assert_eq!(since.subscriptions[0].new_guid, Some(id(3)));
    assert_eq!(listing(&list, "?since=2026-04-01T00:00:00Z").total, 0);
}

#[test]
fn renaming_back_does_not_loop() {
    let mut list = one();
    change(&mut list, id(1), &new_guid(2), at("2026-02-01T00:00:00Z")).unwrap();
    change(&mut list, id(2), &new_guid(1), at("2026-03-01T00:00:00Z")).unwrap();

    assert_eq!(get(&list, id(1)).unwrap().new_guid, None);
    assert_eq!(get(&list, id(2)).unwrap().new_guid, Some(id(1)));
    assert_eq!(listing(&list, "").total, 1);
}

#[test]
fn changes_only_what_was_asked() {
    let mut list = one();
    let off = Change {
        is_subscribed: Some(false),
        ..Change::default()
    };
    let changed = change(&mut list, id(1), &off, at("2026-02-01T00:00:00Z")).unwrap();
    assert_eq!(changed.is_subscribed, Some(false));
    assert_eq!(changed.new_guid, None);
    assert!(!get(&list, id(1)).unwrap().is_subscribed);

    let nothing = change(
        &mut list,
        id(1),
        &Change::default(),
        at("2026-03-01T00:00:00Z"),
    );
    assert!(matches!(nothing, Err(Refusal::Invalid(_))));
    let unknown = change(&mut list, id(9), &off, at("2026-03-01T00:00:00Z"));
    assert!(matches!(unknown, Err(Refusal::NotFound)));
}

#[test]
fn deleting_applies_to_every_guid() {
    let mut list = one();
    change(&mut list, id(1), &new_guid(2), at("2026-02-01T00:00:00Z")).unwrap();
    delete(&mut list, id(1), at("2026-03-01T00:00:00Z")).unwrap();

    assert_eq!(get(&list, id(1)), Err(Refusal::Gone));
    assert_eq!(get(&list, id(2)), Err(Refusal::Gone));
    assert_eq!(
        delete(&mut list, id(2), at("2026-03-02T00:00:00Z")),
        Err(Refusal::Gone)
    );
    assert_eq!(listing(&list, "").total, 0);
    assert_eq!(listing(&list, "?since=2026-02-15T00:00:00Z").total, 1);
}

#[test]
fn a_new_address_does_not_duplicate_the_subscription() {
    let mut list = Vec::new();
    let old = [feed("https://a.example/rss")];
    add(&mut list, &old, at("2026-01-01T00:00:00Z"));
    let moved = Change {
        new_feed_url: Some("https://b.example/rss".into()),
        ..Change::default()
    };
    let guid = list[0].guid;
    change(&mut list, guid, &moved, at("2026-02-01T00:00:00Z")).unwrap();

    add(&mut list, &old, at("2026-03-01T00:00:00Z"));
    assert_eq!(list.len(), 1);
}

#[test]
fn only_guids_we_made_up_are_looked_up() {
    let mut list = Vec::new();
    let given = NewSubscription {
        feed_url: "https://b.example/rss".into(),
        guid: Some(id(5).to_string()),
    };
    let wanted = [feed("https://a.example/rss"), given];
    let result = add(&mut list, &wanted, at("2026-01-01T00:00:00Z"));
    assert_eq!(result.lookups.len(), 1);

    adopt_feed_guid(
        &mut list,
        &result.lookups[0],
        id(7),
        at("2026-01-02T00:00:00Z"),
    );
    let seen = get(&list, result.lookups[0].guid).unwrap();
    assert_eq!(seen.new_guid, Some(id(7)));
}
