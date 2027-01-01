//! The Open Podcast API subscription rules. No storage or HTTP in here.
//!
//! When a podcast's GUID changes, the old entry stays and points at the new one
//! through `new_guid`. The last entry in that chain holds the current state.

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
    /// New entries whose GUID we made up, so the feed should be checked.
    #[serde(skip)]
    pub lookups: Vec<Lookup>,
}

#[derive(Debug, Serialize)]
pub struct Failure {
    pub feed_url: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lookup {
    pub guid: Uuid,
    pub feed_url: String,
}

#[derive(Debug, Default, Deserialize)]
pub struct Change {
    pub new_feed_url: Option<String>,
    pub new_guid: Option<String>,
    pub is_subscribed: Option<bool>,
}

/// Only the fields that were updated are sent back.
#[derive(Debug, Default, Serialize)]
pub struct Changed {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_feed_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_subscribed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subscription_changed: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guid_changed: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_guid: Option<Uuid>,
}

#[derive(Debug, PartialEq)]
pub enum Refusal {
    NotFound,
    Gone,
    Invalid(&'static str),
}

/// Where an entry is in the list.
fn position(list: &[Subscription], guid: Uuid) -> Option<usize> {
    list.iter().position(|s| s.guid == guid)
}

/// The entry at `start` and everything it was renamed to, in order.
fn chain(list: &[Subscription], start: usize) -> Vec<usize> {
    let mut chain = vec![start];
    let mut at = start;
    while let Some(next) = list[at].new_guid.and_then(|guid| position(list, guid)) {
        // Never go round in circles, even if the stored file is wrong.
        if chain.contains(&next) {
            break;
        }
        chain.push(next);
        at = next;
    }
    chain
}

fn latest(list: &[Subscription], start: usize) -> usize {
    *chain(list, start).last().unwrap_or(&start)
}

/// What a client sees for the entry at `start`: its own GUID, the newest GUID,
/// and the current state.
fn view(list: &[Subscription], start: usize) -> Subscription {
    let chain = chain(list, start);
    let current = &list[latest(list, start)];
    Subscription {
        guid: list[start].guid,
        new_guid: (current.guid != list[start].guid).then_some(current.guid),
        guid_changed: chain.iter().filter_map(|&i| list[i].guid_changed).max(),
        ..current.clone()
    }
}

/// The current entry for `guid`, if it exists and is not deleted.
fn live(list: &[Subscription], guid: Uuid) -> Result<usize, Refusal> {
    let start = position(list, guid).ok_or(Refusal::NotFound)?;
    let current = latest(list, start);
    match list[current].deleted {
        Some(_) => Err(Refusal::Gone),
        None => Ok(current),
    }
}

pub fn get(list: &[Subscription], guid: Uuid) -> Result<Subscription, Refusal> {
    live(list, guid)?;
    position(list, guid)
        .map(|start| view(list, start))
        .ok_or(Refusal::NotFound)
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
            Ok((subscription, lookup)) => {
                response.success.push(subscription);
                response.lookups.extend(lookup);
            }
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
) -> Result<(Subscription, Option<Lookup>), &'static str> {
    check_url(&new.feed_url)?;
    let given = match &new.guid {
        Some(text) => Some(Uuid::parse_str(text).map_err(|_| "guid is not a UUID")?),
        None => None,
    };
    let guid = given.unwrap_or_else(|| guid_for(&new.feed_url));

    // Match the GUID first, then a current address, then a former one.
    let same_url = |s: &Subscription| s.feed_url == new.feed_url;
    let existing = position(list, guid)
        .or_else(|| {
            list.iter()
                .position(|s| s.new_guid.is_none() && same_url(s))
        })
        .or_else(|| list.iter().position(same_url));

    if let Some(found) = existing {
        let current = latest(list, found);
        let entry = &mut list[current];
        entry.is_subscribed = true;
        entry.subscription_changed = now;
        entry.deleted = None;
        let shown = if list[found].guid == guid {
            found
        } else {
            current
        };
        return Ok((view(list, shown), None));
    }

    if list.len() >= MAX_PER_USER {
        return Err("subscription limit reached");
    }

    let subscription = Subscription {
        feed_url: new.feed_url.clone(),
        guid,
        is_subscribed: true,
        subscription_changed: now,
        guid_changed: None,
        new_guid: None,
        deleted: None,
    };
    list.push(subscription.clone());
    let lookup = given.is_none().then(|| Lookup {
        guid,
        feed_url: new.feed_url.clone(),
    });
    Ok((subscription, lookup))
}

/// Gives the current entry at `from` a new GUID. Returns the entry that is
/// current afterwards.
fn rename(
    list: &mut Vec<Subscription>,
    from: usize,
    guid: Uuid,
    now: DateTime<Utc>,
) -> Result<usize, Refusal> {
    if list[from].guid == guid {
        return Ok(from);
    }
    let state = list[from].clone();
    let to = match position(list, guid) {
        Some(found) => {
            // Renaming back to an earlier GUID: cut the chain there, or it
            // would become a loop.
            if chain(list, found).contains(&from) {
                list[found].new_guid = None;
            }
            latest(list, found)
        }
        None => {
            if list.len() >= MAX_PER_USER {
                return Err(Refusal::Invalid("subscription limit reached"));
            }
            list.push(Subscription {
                guid,
                new_guid: None,
                guid_changed: None,
                ..state.clone()
            });
            list.len() - 1
        }
    };

    let target = &mut list[to];
    target.feed_url = state.feed_url;
    target.is_subscribed = state.is_subscribed;
    target.subscription_changed = state.subscription_changed;
    target.deleted = None;

    list[from].new_guid = Some(guid);
    list[from].guid_changed = Some(now);
    Ok(to)
}

pub fn change(
    list: &mut Vec<Subscription>,
    guid: Uuid,
    change: &Change,
    now: DateTime<Utc>,
) -> Result<Changed, Refusal> {
    // Check everything before altering anything.
    if change.new_feed_url.is_none() && change.new_guid.is_none() && change.is_subscribed.is_none()
    {
        return Err(Refusal::Invalid("nothing to change"));
    }
    if let Some(url) = &change.new_feed_url {
        check_url(url).map_err(Refusal::Invalid)?;
    }
    let new_guid = match &change.new_guid {
        Some(text) => {
            Some(Uuid::parse_str(text).map_err(|_| Refusal::Invalid("new_guid is not a UUID"))?)
        }
        None => None,
    };

    let mut current = live(list, guid)?;
    let mut changed = Changed::default();

    if let Some(new_guid) = new_guid {
        current = rename(list, current, new_guid, now)?;
        changed.new_guid = Some(new_guid);
        changed.guid_changed = Some(now);
    }
    let entry = &mut list[current];
    if let Some(url) = &change.new_feed_url {
        entry.feed_url = url.clone();
        entry.subscription_changed = now;
        changed.new_feed_url = Some(url.clone());
        changed.subscription_changed = Some(now);
    }
    if let Some(is_subscribed) = change.is_subscribed {
        entry.is_subscribed = is_subscribed;
        entry.subscription_changed = now;
        changed.is_subscribed = Some(is_subscribed);
        changed.subscription_changed = Some(now);
    }
    Ok(changed)
}

/// The entry stays, marked, so that other devices learn of the deletion.
pub fn delete(list: &mut [Subscription], guid: Uuid, now: DateTime<Utc>) -> Result<(), Refusal> {
    let current = live(list, guid)?;
    list[current].is_subscribed = false;
    list[current].deleted = Some(now);
    Ok(())
}

/// The feed itself names a GUID. Adopt it, unless the entry has since been
/// renamed or deleted.
pub fn adopt_feed_guid(
    list: &mut Vec<Subscription>,
    lookup: &Lookup,
    feed_guid: Uuid,
    now: DateTime<Utc>,
) {
    if let Ok(current) = live(list, lookup.guid)
        && list[current].guid == lookup.guid
    {
        // Failing only means the list is full; keeping the old GUID is fine.
        let _ = rename(list, current, feed_guid, now);
    }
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

    // One row for each podcast, starting from its oldest GUID.
    let mut matching: Vec<Subscription> = Vec::new();
    for root in 0..list.len() {
        if list.iter().any(|s| s.new_guid == Some(list[root].guid)) {
            continue;
        }
        let row = match since {
            // A full listing leaves out deleted entries.
            None => Some(view(list, root)).filter(|s| s.deleted.is_none()),
            // A catch-up includes them, so the client learns of the deletion.
            // It starts from the GUID the client would have had at `since`.
            Some(since) => {
                let known = chain(list, root)
                    .into_iter()
                    .find(|&i| list[i].guid_changed.is_none_or(|at| at > since))
                    .unwrap_or_else(|| latest(list, root));
                Some(view(list, known)).filter(|s| {
                    [Some(s.subscription_changed), s.guid_changed, s.deleted]
                        .into_iter()
                        .flatten()
                        .any(|changed| changed > since)
                })
            }
        };
        if let Some(row) = row
            && !matching.iter().any(|s| s.guid == row.guid)
        {
            matching.push(row);
        }
    }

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
        subscriptions: matching.into_iter().skip(start).take(per_page).collect(),
    })
}
