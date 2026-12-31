//! Reading publisher feeds. Nothing here knows about Cloudflare,
//! so it can be tested with plain `cargo test`.

use feed_rs::parser::{self, ParseFeedError};
use serde::Serialize;

#[derive(Debug, PartialEq, Serialize)]
pub struct Episode {
    pub guid: String,
    pub title: String,
    /// `None` when the item has no audio or video attached.
    pub audio_url: Option<String>,
}

/// `&[u8]` borrows the downloaded bytes instead of copying them.
/// `Result` makes the caller deal with a bad feed.
pub fn parse_episodes(xml: &[u8]) -> Result<Vec<Episode>, ParseFeedError> {
    let feed = parser::parse(xml)?;

    let episodes = feed
        .entries
        .into_iter()
        .map(|entry| {
            let audio_url = entry
                .media
                .iter()
                .flat_map(|media| &media.content)
                .find_map(|content| content.url.as_ref().map(|url| url.to_string()));

            Episode {
                guid: entry.id,
                title: entry.title.map(|t| t.content).unwrap_or_default(),
                audio_url,
            }
        })
        .collect();

    Ok(episodes)
}
