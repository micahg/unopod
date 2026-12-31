use unopod::feed::parse_episodes;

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
