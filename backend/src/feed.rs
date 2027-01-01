//! Reading publisher feeds. Nothing here knows about Cloudflare,
//! so it can be tested with plain `cargo test`.

use feed_rs::parser::{self, ParseFeedError};
use quick_xml::{NsReader, events::Event, name::ResolveResult};
use serde::Serialize;
use uuid::Uuid;

/// The Podcasting 2.0 namespace, and the older address some feeds still use.
const PODCAST_NAMESPACES: [&str; 2] = [
    "https://podcastindex.org/namespace/1.0",
    "https://github.com/Podcastindex-org/podcast-namespace/blob/main/docs/1.0.md",
];

/// The feed's own `podcast:guid`, if it has one. It belongs to the channel, so
/// reading stops at the first episode, which keeps this cheap for big feeds.
pub fn podcast_guid(xml: &[u8]) -> Option<Uuid> {
    let mut reader = NsReader::from_reader(xml);
    let mut buffer = Vec::new();
    loop {
        let (namespace, event) = reader.read_resolved_event_into(&mut buffer).ok()?;
        match event {
            Event::Start(element) => {
                let name = element.local_name();
                if name.as_ref() == "item" {
                    return None;
                }
                let ours = matches!(namespace, ResolveResult::Bound(ns)
                    if PODCAST_NAMESPACES.iter().any(|known| ns.as_ref() == *known));
                if ours && name.as_ref() == "guid" {
                    let mut inner = Vec::new();
                    return match reader.read_event_into(&mut inner).ok()? {
                        Event::Text(text) => Uuid::parse_str(text.trim()).ok(),
                        _ => None,
                    };
                }
            }
            Event::Eof => return None,
            _ => {}
        }
        buffer.clear();
    }
}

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
