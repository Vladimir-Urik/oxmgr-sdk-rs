//! Print every lifecycle and stderr event, surviving daemon restarts.
//!
//! ```sh
//! cargo run --example watch_events
//! ```

#![allow(clippy::print_stdout)]

use futures_util::StreamExt;
use oxmgr_sdk::{BusEvent, Client, EventFilter, ReconnectPolicy};

#[tokio::main]
async fn main() {
    let client = Client::new();
    let filter = EventFilter::new().event("process:*").event("log:err");
    let mut events = Box::pin(client.subscribe(filter, ReconnectPolicy::default()));

    while let Some(event) = events.next().await {
        match event {
            Ok(BusEvent::ProcessCrashed { process, data, .. }) => {
                eprintln!("{} crashed with {:?}", process.name, data.exit_code);
                for line in data.stderr_tail {
                    eprintln!("  | {line}");
                }
            }
            Ok(event) => println!(
                "{:>20} {}",
                event.name(),
                event.process().map_or("-", |p| p.name.as_str())
            ),
            Err(err) => {
                eprintln!("giving up: {err}");
                break;
            }
        }
    }
}
