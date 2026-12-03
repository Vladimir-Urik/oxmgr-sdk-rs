//! End-to-end tests of the event bus against a real oxmgr daemon.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use common::{settle, unique, TestDaemon};
use futures_util::StreamExt;
use oxmgr_sdk::{BusEvent, ErrorCode, EventFilter, ReconnectPolicy, RestartPolicy, StartOptions};

const WAIT: Duration = Duration::from_secs(15);

async fn next_matching(
    stream: &mut oxmgr_sdk::EventStream,
    mut predicate: impl FnMut(&BusEvent) -> bool,
) -> BusEvent {
    tokio::time::timeout(WAIT, async {
        loop {
            let event = stream.next().await.expect("stream ended").expect("event");
            if predicate(&event) {
                return event;
            }
        }
    })
    .await
    .expect("timed out waiting for event")
}

#[tokio::test]
async fn lifecycle_events_in_order() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    let name = unique("ev");
    let mut events = client
        .events(EventFilter::new().event("process:*").process(&name))
        .await
        .unwrap();
    settle().await;

    client
        .start(
            StartOptions::new("sleep 60")
                .name(&name)
                .cwd(daemon.home.path()),
        )
        .await
        .unwrap();
    let started = next_matching(&mut events, |_| true).await;
    assert_eq!(started.name(), "process:started");
    let online = next_matching(&mut events, |_| true).await;
    let BusEvent::ProcessOnline { process, at, .. } = &online else {
        panic!("expected online, got {online:?}")
    };
    assert_eq!(process.name, name);
    assert!(process.pid.is_some());
    assert_eq!(process.command, "sleep 60");
    assert!(
        *at > 1_700_000_000 && *at < 10_000_000_000,
        "`at` is in seconds"
    );

    client.stop(&name).await.unwrap();
    let stopped = next_matching(&mut events, |e| e.name() == "process:stopped").await;
    assert_eq!(stopped.process().unwrap().name, name);
}

#[tokio::test]
async fn crash_carries_exit_code_and_stderr_tail() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    let name = unique("crash");
    let mut events = client
        .events(EventFilter::new().event("process:crashed").process(&name))
        .await
        .unwrap();
    settle().await;
    client
        .start(
            StartOptions::new("sh -c 'echo first >&2; echo boom-trace >&2; sleep 0.3; exit 3'")
                .name(&name)
                .restart_policy(RestartPolicy::Never),
        )
        .await
        .unwrap();
    let event = next_matching(&mut events, |_| true).await;
    let BusEvent::ProcessCrashed { data, .. } = event else {
        panic!("expected crash")
    };
    assert_eq!(data.exit_code, Some(3));
    assert!(
        data.stderr_tail
            .iter()
            .any(|line| line.contains("boom-trace")),
        "{:?}",
        data.stderr_tail
    );
}

#[tokio::test]
async fn restart_policy_emits_restarting() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    let name = unique("flap");
    let mut events = client
        .events(
            EventFilter::new()
                .event("process:restarting")
                .process(&name),
        )
        .await
        .unwrap();
    settle().await;
    client
        .start(
            StartOptions::new("sh -c 'sleep 0.2; exit 1'")
                .name(&name)
                .restart_policy(RestartPolicy::OnFailure),
        )
        .await
        .unwrap();
    let event = next_matching(&mut events, |_| true).await;
    let BusEvent::ProcessRestarting { data, .. } = event else {
        panic!("expected restarting")
    };
    assert_eq!(data.exit_code, Some(1));
    client.delete(&name).await.unwrap();
}

#[tokio::test]
async fn log_events_and_glob_filter() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    let name = unique("log");
    let mut errors_only = client
        .events(EventFilter::new().event("log:err").process(&name))
        .await
        .unwrap();
    let mut all_logs = client
        .events(EventFilter::new().event("log:*").process(&name))
        .await
        .unwrap();
    settle().await;
    client
        .start(StartOptions::new("sh -c 'echo to-out; echo to-err >&2; sleep 60'").name(&name))
        .await
        .unwrap();

    let err = next_matching(&mut errors_only, |_| true).await;
    assert_eq!(err.name(), "log:err");
    assert!(err.log_line().unwrap().contains("to-err"));

    let mut seen = Vec::new();
    while seen.len() < 2 {
        seen.push(
            next_matching(&mut all_logs, |_| true)
                .await
                .name()
                .to_string(),
        );
    }
    seen.sort();
    assert_eq!(seen, vec!["log:err", "log:out"]);
    client.delete(&name).await.unwrap();
}

#[tokio::test]
async fn process_filter_excludes_other_processes() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    let wanted = unique("wanted");
    let other = unique("other");
    let mut events = client
        .events(EventFilter::new().event("process:online").process(&wanted))
        .await
        .unwrap();
    settle().await;
    client
        .start(StartOptions::new("sleep 60").name(&other))
        .await
        .unwrap();
    client
        .start(StartOptions::new("sleep 60").name(&wanted))
        .await
        .unwrap();
    let event = next_matching(&mut events, |_| true).await;
    assert_eq!(event.process().unwrap().name, wanted);
    client.delete_all().await.unwrap();
}

#[tokio::test]
async fn health_events() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    let name = unique("health");
    let mut events = client
        .events(EventFilter::new().event("health:*").process(&name))
        .await
        .unwrap();
    settle().await;
    client
        .start(
            StartOptions::new("sleep 60")
                .name(&name)
                .health_check(oxmgr_sdk::HealthCheck::new("false").interval_secs(1)),
        )
        .await
        .unwrap();
    let event = next_matching(&mut events, |_| true).await;
    let BusEvent::HealthUnhealthy { data, .. } = event else {
        panic!("expected unhealthy, got {event:?}")
    };
    assert!(data.failures >= 1);
    client.delete(&name).await.unwrap();
}

#[tokio::test]
async fn wait_for_resolves_on_matching_event() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    let name = unique("wait");
    let waiter = {
        let client = client.clone();
        let name = name.clone();
        tokio::spawn(async move {
            client
                .wait_for(EventFilter::new().event("process:online"), WAIT, move |e| {
                    e.process().is_some_and(|p| p.name == name)
                })
                .await
        })
    };
    settle().await;
    client
        .start(StartOptions::new("sleep 60").name(&name))
        .await
        .unwrap();
    let event = waiter.await.unwrap().unwrap();
    assert_eq!(event.name(), "process:online");

    let err = client
        .wait_for(
            EventFilter::new().event("job:finished"),
            Duration::from_millis(300),
            |_| true,
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::Timeout);
    client.delete(&name).await.unwrap();
}

#[tokio::test]
async fn shutdown_event_ends_the_stream() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    let mut events = client.events(EventFilter::new()).await.unwrap();
    settle().await;
    client.shutdown().await.unwrap();
    let last = next_matching(&mut events, |e| e.name() == "daemon:shutdown").await;
    assert!(matches!(last, BusEvent::DaemonShutdown { .. }));
    assert!(
        events.next().await.is_none(),
        "stream must end after shutdown"
    );
}

#[tokio::test]
async fn subscribe_survives_a_daemon_restart() {
    let Some(mut daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    let mut stream = Box::pin(
        client.subscribe(
            EventFilter::new()
                .event("process:online")
                .event("daemon:shutdown"),
            ReconnectPolicy::new(None, Duration::from_millis(50), Duration::from_millis(200)),
        ),
    );
    // Prime the subscription so it is connected before the restart.
    let first = unique("before");
    let primer = tokio::spawn({
        let client = client.clone();
        let first = first.clone();
        async move {
            settle().await;
            client
                .start(StartOptions::new("sleep 60").name(&first))
                .await
                .unwrap();
        }
    });
    let event = tokio::time::timeout(WAIT, stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(event.process().unwrap().name, first);
    primer.await.unwrap();

    daemon.restart().await;

    let second = unique("after");
    let starter = tokio::spawn({
        let client = daemon.client();
        let second = second.clone();
        async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            client
                .start(StartOptions::new("sleep 60").name(&second))
                .await
                .unwrap();
        }
    });
    let after = tokio::time::timeout(WAIT, async {
        loop {
            let event = stream.next().await.unwrap().unwrap();
            if event.process().is_some_and(|p| p.name == second) {
                return event;
            }
        }
    })
    .await
    .expect("no event after reconnect");
    assert_eq!(after.name(), "process:online");
    starter.await.unwrap();
}

#[tokio::test]
async fn subscribe_gives_up_after_max_attempts() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = oxmgr_sdk::Client::builder()
        .endpoints(
            daemon
                .endpoints()
                .with_event_socket_path(daemon.home.path().join("missing.sock")),
        )
        .build();
    let mut stream = Box::pin(client.subscribe(
        EventFilter::new(),
        ReconnectPolicy::new(
            Some(3),
            Duration::from_millis(10),
            Duration::from_millis(20),
        ),
    ));
    let err = stream.next().await.unwrap().unwrap_err();
    assert_eq!(err.code(), ErrorCode::DaemonUnavailable);
    assert!(stream.next().await.is_none());
}
