//! End-to-end tests of the HTTP API client against a real oxmgr daemon.
#![cfg(feature = "http")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::{Duration, Instant};

use common::{unique, DaemonOptions, TestDaemon};
use oxmgr_sdk::http::{HttpAction, HttpClient};
use oxmgr_sdk::{ErrorCode, LogStream, ProcessStatus, StartOptions};

fn api(daemon: &TestDaemon) -> HttpClient {
    HttpClient::builder()
        .base_url(daemon.api_url())
        .build()
        .unwrap()
}

#[tokio::test]
async fn read_endpoints() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let name = unique("http");
    daemon
        .client()
        .start(
            StartOptions::new("sh -c 'echo hello-http; sleep 60'")
                .name(&name)
                .log_date_format(None),
        )
        .await
        .unwrap();
    let api = api(&daemon);

    let list = api.list_processes().await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, name);

    let process = api.get_process(&name).await.unwrap();
    assert_eq!(process.status, ProcessStatus::Running);

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let tail = api.tail_logs(&name, LogStream::Stdout, 10).await.unwrap();
        if tail.lines.iter().any(|l| l == "hello-http") {
            assert_eq!(tail.stream, "stdout");
            break;
        }
        assert!(Instant::now() < deadline, "log line never appeared");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let history = api.history(Some(&name), 50).await.unwrap();
    assert!(
        history.iter().any(|e| e.name() == "process:online"),
        "{history:?}"
    );

    let metrics = api.metrics().await.unwrap();
    assert!(metrics.contains("oxmgr_managed_processes 1"), "{metrics}");
    assert!(metrics.contains(&format!("name=\"{name}\"")));
}

#[tokio::test]
async fn actions_and_errors() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let name = unique("act");
    let client = daemon.client();
    client
        .start(StartOptions::new("sleep 60").name(&name))
        .await
        .unwrap();
    let api = api(&daemon);

    assert_eq!(api.stop(&name).await.unwrap(), "stop 1 process(es)");
    assert_eq!(
        client.status(&name).await.unwrap().status,
        ProcessStatus::Stopped
    );
    api.restart(&name).await.unwrap();
    api.reload(&name).await.unwrap();
    api.action("all", HttpAction::Restart).await.unwrap();

    let missing = api.stop("nope").await.unwrap_err();
    assert_eq!(missing.code(), ErrorCode::ProcessNotFound, "{missing}");
    let missing = api.get_process("nope").await.unwrap_err();
    assert!(
        matches!(missing, oxmgr_sdk::Error::Http { status: 404, .. }),
        "{missing}"
    );
    assert_eq!(
        api.action("all", HttpAction::Reload)
            .await
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
}

#[tokio::test]
async fn basic_auth_is_enforced() {
    let Some(daemon) = TestDaemon::start_with(DaemonOptions {
        dashboard_auth: Some(("admin".into(), "correct horse battery staple".into())),
    })
    .await
    else {
        return;
    };

    let anonymous = api(&daemon);
    let err = anonymous.list_processes().await.unwrap_err();
    assert!(
        matches!(err, oxmgr_sdk::Error::Http { status: 401, .. }),
        "{err}"
    );

    let authed = HttpClient::builder()
        .base_url(daemon.api_url())
        .basic_auth("admin", "correct horse battery staple")
        .build()
        .unwrap();
    assert_eq!(authed.list_processes().await.unwrap().len(), 0);
}

#[tokio::test]
async fn unreachable_api_is_daemon_unavailable() {
    let api = HttpClient::builder()
        .base_url(format!("http://127.0.0.1:{}", common::free_port()))
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    assert_eq!(
        api.metrics().await.unwrap_err().code(),
        ErrorCode::DaemonUnavailable
    );
}
