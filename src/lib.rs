pub mod config;
mod plugins;
pub mod scrape;
mod spa;
pub mod summary;
#[cfg(target_arch = "wasm32")]
mod worker;
