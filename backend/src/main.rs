//! The stand-alone server. The Cloudflare build uses only the library.

#[cfg(not(target_arch = "wasm32"))]
#[tokio::main]
async fn main() {
    if let Err(error) = unopod::server::run().await {
        eprintln!("{}", error.0);
        std::process::exit(1);
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}
