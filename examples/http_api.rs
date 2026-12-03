//! Scrape metrics and list processes through the HTTP API.
//!
//! The daemon must run with `OXMGR_DASHBOARD=1` for the `/api/*` routes.
//!
//! ```sh
//! cargo run --example http_api --features http
//! ```

#![allow(clippy::print_stdout)]

use oxmgr_sdk::http::HttpClient;

#[tokio::main]
async fn main() -> oxmgr_sdk::Result<()> {
    let api = HttpClient::builder().build()?;
    let metrics = api.metrics().await?;
    println!("{} metric lines", metrics.lines().count());
    for process in api.list_processes().await? {
        println!("{:<20} {}", process.name, process.status);
    }
    Ok(())
}
