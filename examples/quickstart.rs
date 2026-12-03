//! Start a process, watch it come online, read its logs and clean up.
//!
//! ```sh
//! cargo run --example quickstart
//! ```

#![allow(clippy::print_stdout)]

use std::time::Duration;

use oxmgr_sdk::{BusEvent, Client, EventFilter, LogStream, StartOptions};

#[tokio::main]
async fn main() -> oxmgr_sdk::Result<()> {
    let client = Client::new();
    client.ping().await?;

    // Subscribe first, so the `online` event cannot be missed.
    let online = client.wait_for(
        EventFilter::new()
            .event("process:online")
            .process("sdk-demo"),
        Duration::from_secs(10),
        |_| true,
    );
    let started =
        client.start(StartOptions::new("sh -c 'echo hello from oxmgr; sleep 60'").name("sdk-demo"));
    let (event, process) = tokio::try_join!(online, started)?;
    if let BusEvent::ProcessOnline { process: info, .. } = &event {
        println!("{} is online with pid {:?}", info.name, info.pid);
    }
    println!("status: {}", process.status);

    tokio::time::sleep(Duration::from_millis(300)).await;
    for line in client.read_logs("sdk-demo", LogStream::Stdout, 10).await? {
        println!("log: {line}");
    }

    client.delete("sdk-demo").await?;
    Ok(())
}
