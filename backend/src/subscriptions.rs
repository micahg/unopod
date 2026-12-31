//! The Open Podcast API subscription rules. No storage or HTTP in here.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

/// Limits so that one user's file stays small.
pub const MAX_PER_REQUEST: usize = 100;
pub const MAX_PER_USER: usize = 2000;
const MAX_URL_LENGTH: usize = 2048;

/// The namespace the Podcasting 2.0 `guid` tag uses to derive IDs from feed URLs.
const PODCAST_NAMESPACE: Uuid = Uuid::from_u128(0xead4c236_bf58_58c6_a2c6_a6b28d128cb6);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Subscription {
    pub feed_url: String,
    pub guid: Uuid,
    pub is_subscribed: bool,
    pub subscription_changed: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guid_changed: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_guid: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
pub struct AddRequest {
    pub subscriptions: Vec<NewSubscription>,
}

#[derive(Debug, Deserialize)]
pub struct NewSubscription {
    pub feed_url: String,
    pub guid: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct AddResponse {
    pub success: Vec<Subscription>,
    pub failure: Vec<Failure>,
}

#[derive(Debug, Serialize)]
pub struct Failure {
    pub feed_url: String,
    pub message: String,
}

/// `&mut` lends the list so this function may change it.
pub fn add(
    list: &mut Vec<Subscription>,
    wanted: &[NewSubscription],
    now: DateTime<Utc>,
) -> AddResponse {
    let mut response = AddResponse::default();

    for new in wanted {
        match add_one(list, new, now) {
            Ok(subscription) => response.success.push(subscription),
            Err(message) => response.failure.push(Failure {
                feed_url: new.feed_url.clone(),
                message: message.to_string(),
            }),
        }
    }

    response
}

fn add_one(
    list: &mut Vec<Subscription>,
    new: &NewSubscription,
    now: DateTime<Utc>,
) -> Result<Subscription, &'static str> {
    check_url(&new.feed_url)?;
    let guid = match &new.guid {
        Some(text) => Some(Uuid::parse_str(text).map_err(|_| "guid is not a UUID")?),
        None => None,
    };

    let existing = list
        .iter_mut()
        .find(|s| Some(s.guid) == guid || s.feed_url == new.feed_url);

    if let Some(found) = existing {
        found.is_subscribed = true;
        found.subscription_changed = now;
        found.deleted = None;
        return Ok(found.clone());
    }

    if list.len() >= MAX_PER_USER {
        return Err("subscription limit reached");
    }

    let subscription = Subscription {
        feed_url: new.feed_url.clone(),
        guid: guid.unwrap_or_else(|| guid_for(&new.feed_url)),
        is_subscribed: true,
        subscription_changed: now,
        guid_changed: None,
        new_guid: None,
        deleted: None,
    };
    list.push(subscription.clone());
    Ok(subscription)
}

fn check_url(text: &str) -> Result<(), &'static str> {
    if text.len() > MAX_URL_LENGTH {
        return Err("URL is too long");
    }
    let url = Url::parse(text).map_err(|_| "not a URL, or no protocol present")?;
    match url.scheme() {
        "http" | "https" if url.has_host() => Ok(()),
        _ => Err("only http and https feeds are supported"),
    }
}

/// The same feed URL always gives the same ID: the scheme and any
/// trailing slashes are dropped first, as Podcasting 2.0 does.
pub fn guid_for(feed_url: &str) -> Uuid {
    let name = feed_url
        .split_once("://")
        .map_or(feed_url, |(_, rest)| rest)
        .trim_end_matches('/');
    Uuid::new_v5(&PODCAST_NAMESPACE, name.as_bytes())
}

#[derive(Debug, Serialize)]
pub struct Page {
    /// How many match in total, across all pages.
    pub total: usize,
    pub page: usize,
    pub per_page: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    pub subscriptions: Vec<Subscription>,
}

/// Reads `since`, `page` and `per_page` from the request URL.
pub fn page(list: &[Subscription], url: &Url) -> Result<Page, &'static str> {
    let mut since = None;
    let mut page = 1_usize;
    let mut per_page = 50_usize;

    for (name, value) in url.query_pairs() {
        match name.as_ref() {
            "since" => {
                let time = DateTime::parse_from_rfc3339(&value)
                    .map_err(|_| "since must be an ISO 8601 date and time")?;
                since = Some(time.to_utc());
            }
            "page" => page = value.parse().map_err(|_| "page must be a number")?,
            "per_page" => per_page = value.parse().map_err(|_| "per_page must be a number")?,
            _ => {}
        }
    }
    let page = page.max(1);
    let per_page = per_page.clamp(1, 100);

    let matching: Vec<&Subscription> = list
        .iter()
        .filter(|s| match since {
            // A full listing leaves out deleted entries.
            None => s.deleted.is_none(),
            // A catch-up includes them, so the client learns of the deletion.
            Some(since) => [Some(s.subscription_changed), s.guid_changed, s.deleted]
                .into_iter()
                .flatten()
                .any(|changed| changed > since),
        })
        .collect();

    let total = matching.len();
    let start = (page - 1).saturating_mul(per_page);
    let link = |number: usize| {
        let mut link = url.clone();
        let mut query = link.query_pairs_mut();
        query.clear();
        if let Some(since) = since {
            query.append_pair("since", &since.to_rfc3339());
        }
        query.append_pair("page", &number.to_string());
        query.append_pair("per_page", &per_page.to_string());
        drop(query);
        link.to_string()
    };

    Ok(Page {
        total,
        page,
        per_page,
        next: (start.saturating_add(per_page) < total).then(|| link(page + 1)),
        previous: (page > 1).then(|| link(page - 1)),
        subscriptions: matching
            .into_iter()
            .skip(start)
            .take(per_page)
            .cloned()
            .collect(),
    })
}
