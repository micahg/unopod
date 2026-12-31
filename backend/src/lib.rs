pub mod app;
pub mod auth;
pub mod feed;
pub mod keys;
pub mod platform;
mod store;
pub mod subscriptions;

// `cfg` compiles a module only for the matching target. WebAssembly is the
// Cloudflare build; anything else is the stand-alone server.
#[cfg(target_arch = "wasm32")]
mod cloudflare;
#[cfg(not(target_arch = "wasm32"))]
pub mod server;
