use unopod::feed::{parse_episodes, podcast_guid};

#[test]
fn reads_guid_title_and_audio() {
    let episodes = parse_episodes(include_bytes!("fixtures/sample.xml")).unwrap();

    assert_eq!(episodes.len(), 2);
    assert_eq!(episodes[0].guid, "ep-2");
    assert_eq!(episodes[0].title, "Second & newest");
    assert_eq!(
        episodes[0].audio_url.as_deref(),
        Some("https://example.com/2.mp3")
    );
    assert_eq!(episodes[1].audio_url, None);
}

#[test]
fn rejects_something_that_is_not_a_feed() {
    assert!(parse_episodes(b"<html><body>not found</body></html>").is_err());
}

#[test]
fn finds_the_channel_guid_only() {
    let guid = "917393e3-1b1e-5cef-ace4-edaa54e1f810";
    let found = |inside: String| {
        let feed = format!(
            r#"<rss xmlns:p="https://podcastindex.org/namespace/1.0"><channel>{inside}</channel></rss>"#
        );
        podcast_guid(feed.as_bytes()).map(|id| id.to_string())
    };

    assert_eq!(found(format!("<p:guid>{guid}</p:guid>")), Some(guid.into()));
    // Plain RSS `guid`, and anything inside an episode, don't count.
    assert_eq!(found(format!("<guid>{guid}</guid>")), None);
    assert_eq!(found(format!("<item><p:guid>{guid}</p:guid></item>")), None);
    assert_eq!(podcast_guid(b"not xml <"), None);
}
