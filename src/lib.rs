pub mod config;
mod plugins;
pub mod scrape;
pub mod summary;
#[cfg(target_arch = "wasm32")]
mod worker;
