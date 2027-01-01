//! What the app needs from whatever it runs on. `cloudflare.rs` and `server/`
//! each provide these; nothing else knows which one is in use.
//!
//! A `trait` is Rust's interface. `impl Future + Send` is an `async fn` that
//! also promises it can move between threads, which a multi-threaded server needs.

use std::{future::Future, time::Duration};

/// Feeds larger than this are not read.
pub const MAX_FEED: usize = 10 * 1024 * 1024;

/// A failure that isn't the caller's fault. It becomes a 500.
#[derive(Debug)]
pub struct Error(pub String);

pub type Result<T> = std::result::Result<T, Error>;

pub struct StoredFile {
    pub body: Vec<u8>,
    /// The file's version, needed to replace it safely.
    pub etag: String,
}

pub struct Fetched {
    pub status: u16,
    pub body: Vec<u8>,
}

/// `Sync` means several requests may use one platform at the same time.
pub trait Platform: Sync {
    /// `None` when there is no such file.
    fn get(&self, key: &str) -> impl Future<Output = Result<Option<StoredFile>>> + Send;

    /// Writes only if the file is still at version `etag`, or, when `etag` is
    /// `None`, only if it does not exist yet. `false` means someone else got
    /// there first.
    fn put_if(
        &self,
        key: &str,
        body: Vec<u8>,
        etag: Option<&str>,
    ) -> impl Future<Output = Result<bool>> + Send;

    /// For addresses we chose ourselves.
    fn fetch(&self, url: &str) -> impl Future<Output = Result<Fetched>> + Send;

    /// For addresses a user typed. It must not reach private networks, and it
    /// gives up on a body over `MAX_FEED` bytes.
    fn fetch_feed(&self, url: &str) -> impl Future<Output = Result<Fetched>> + Send;

    fn now_ms(&self) -> u64;

    fn sleep(&self, time: Duration) -> impl Future<Output = ()> + Send;
}
