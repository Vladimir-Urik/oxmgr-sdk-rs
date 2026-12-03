//! End-to-end tests of the IPC client against a real oxmgr daemon.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::{Duration, Instant};

use common::{unique, TestDaemon};
use oxmgr_sdk::{
    Client, ErrorCode, HealthCheck, IpcKey, LogStream, ProcessStatus, RestartPolicy, RetryPolicy,
    StartOptions,
};

#[tokio::test]
async fn ping_and_empty_list() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    client.ping().await.unwrap();
    assert!(client.is_daemon_running().await);
    assert_eq!(client.list().await.unwrap().len(), 0);
}

#[tokio::test]
async fn full_lifecycle_start_status_stop_restart_reload_delete() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    let name = unique("life");

    let process = client
        .start(
            StartOptions::new("sh -c 'echo started; sleep 60'")
                .name(&name)
                .env("SDK_SECRET", "s3cr3t")
                .namespace("sdk")
                .restart_policy(RestartPolicy::Always)
                .max_restarts(7),
        )
        .await
        .unwrap();
    assert_eq!(process.name, name);
    assert_eq!(process.status, ProcessStatus::Running);
    assert!(process.pid.is_some());
    assert_eq!(process.namespace.as_deref(), Some("sdk"));
    assert_eq!(process.restart_policy, RestartPolicy::Always);
    assert_eq!(process.max_restarts, 7);
    assert!(process.env.is_empty(), "daemon must redact env");
    assert_eq!(process.command, "sh");

    let by_id = client.status(&process.id.to_string()).await.unwrap();
    assert_eq!(by_id.name, name);

    let list = client.list().await.unwrap();
    assert_eq!(list.len(), 1);

    let stopped = client.stop(&name).await.unwrap();
    assert!(
        stopped.message.starts_with("stopped"),
        "{}",
        stopped.message
    );
    assert_eq!(
        stopped.process.as_ref().unwrap().status,
        ProcessStatus::Stopped
    );
    assert_eq!(client.status(&name).await.unwrap().pid, None);

    let restarted = client.restart(&name).await.unwrap();
    let pid_after_restart = restarted.process.unwrap().pid.unwrap();

    let reloaded = client.reload(&name).await.unwrap();
    assert!(
        reloaded.message.starts_with("reloaded"),
        "{}",
        reloaded.message
    );
    let running = client
        .wait_for_status(&name, ProcessStatus::Running, Duration::from_secs(10))
        .await
        .unwrap();
    assert_ne!(
        running.pid,
        Some(pid_after_restart),
        "reload replaces the process"
    );

    let deleted = client.delete(&name).await.unwrap();
    assert!(deleted.message.starts_with("deleted"));
    assert!(client.find(&name).await.unwrap().is_none());
}

#[tokio::test]
async fn daemon_errors_have_stable_codes() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();

    for result in [
        client.status("nope").await.map(drop),
        client.stop("nope").await.map(drop),
        client.restart("nope").await.map(drop),
        client.delete("nope").await.map(drop),
        client.logs("nope").await.map(drop),
    ] {
        assert_eq!(result.unwrap_err().code(), ErrorCode::ProcessNotFound);
    }

    let name = unique("dup");
    client
        .start(StartOptions::new("sleep 30").name(&name))
        .await
        .unwrap();
    let err = client
        .start(StartOptions::new("sleep 30").name(&name))
        .await
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::DuplicateProcessName, "{err}");
    client.delete(&name).await.unwrap();
}

#[tokio::test]
async fn all_target_commands() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    for i in 0..3 {
        client
            .start(StartOptions::new("sleep 60").name(format!("all-{i}")))
            .await
            .unwrap();
    }
    let stopped = client.stop_all().await.unwrap();
    assert_eq!(stopped.len(), 3);
    assert!(stopped.iter().all(|p| p.status == ProcessStatus::Stopped));

    let restarted = client.restart_all().await.unwrap();
    assert_eq!(restarted.len(), 3);

    let deleted = client.delete_all().await.unwrap();
    assert_eq!(deleted.len(), 3);
    assert_eq!(client.list().await.unwrap().len(), 0);
}

#[tokio::test]
async fn logs_paths_and_tail() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    let name = unique("logs");
    client
        .start(
            StartOptions::new(
                "sh -c 'for i in 1 2 3 4 5; do echo out-$i; echo err-$i >&2; done; sleep 60'",
            )
            .name(&name)
            .log_date_format(None),
        )
        .await
        .unwrap();

    let paths = client.logs(&name).await.unwrap();
    assert!(paths.stdout.starts_with(daemon.home.path()));

    let deadline = Instant::now() + Duration::from_secs(10);
    let out = loop {
        let out = client.read_logs(&name, LogStream::Stdout, 3).await.unwrap();
        if out.last().map(String::as_str) == Some("out-5") || Instant::now() > deadline {
            break out;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(out, vec!["out-3", "out-4", "out-5"]);
    let err = client.read_logs(&name, LogStream::Stderr, 1).await.unwrap();
    assert_eq!(err, vec!["err-5"]);
    client.delete(&name).await.unwrap();
}

#[tokio::test]
async fn wait_ready_blocks_until_health_check_passes() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    let name = unique("ready");
    let marker = daemon.home.path().join("ready.flag");
    let started = Instant::now();
    let process = client
        .start(
            StartOptions::new(format!(
                "sh -c 'sleep 1; touch {}; sleep 60'",
                marker.display()
            ))
            .name(&name)
            .health_check(
                HealthCheck::new(format!("test -f {}", marker.display())).interval_secs(1),
            )
            .wait_ready(true)
            .ready_timeout_secs(15),
        )
        .await
        .unwrap();
    assert!(
        started.elapsed() >= Duration::from_millis(900),
        "start returned before ready"
    );
    assert_eq!(process.status, ProcessStatus::Running);
    client.delete(&name).await.unwrap();
}

#[tokio::test]
async fn scheduled_job_is_created_and_run_manually() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    let name = unique("job");
    let job = client
        .start(
            StartOptions::new("sh -c 'echo job-ran'")
                .name(&name)
                .schedule("0 0 1 1 *"),
        )
        .await
        .unwrap();
    assert!(job.is_job());
    assert_eq!(job.status, ProcessStatus::Scheduled);
    assert!(job.next_run_at.is_some());

    client.restart(&name).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let job = client.status(&name).await.unwrap();
        if !job.job_runs.is_empty() {
            assert!(job.job_runs[0].success);
            break;
        }
        assert!(Instant::now() < deadline, "job never ran");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    client.delete(&name).await.unwrap();
}

#[tokio::test]
async fn interoperates_with_the_cli() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();

    // SDK → CLI
    let sdk_name = unique("from-sdk");
    client
        .start(StartOptions::new("sleep 60").name(&sdk_name))
        .await
        .unwrap();
    let listing = daemon.cli(&["list"]).await;
    assert!(listing.contains(&sdk_name), "{listing}");

    // CLI → SDK
    let cli_name = unique("from-cli");
    daemon
        .cli(&["start", "sleep 60", "--name", &cli_name])
        .await;
    let process = client.status(&cli_name).await.unwrap();
    assert_eq!(process.status, ProcessStatus::Running);

    client.delete_all().await.unwrap();
}

#[tokio::test]
async fn many_concurrent_requests() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    let tasks: Vec<_> = (0..64)
        .map(|i| {
            let client = client.clone();
            tokio::spawn(async move {
                if i % 2 == 0 {
                    client.ping().await.map(drop)
                } else {
                    client.list().await.map(drop)
                }
            })
        })
        .collect();
    for task in tasks {
        task.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn wrong_key_is_rejected_and_daemon_survives() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let impostor = Client::builder()
        .endpoints(daemon.endpoints())
        .key(IpcKey::from_bytes([0x42; 32]))
        .build();
    let err = impostor.ping().await.unwrap_err();
    assert_eq!(err.code(), ErrorCode::AuthenticationFailed, "{err}");
    assert!(!err.is_retryable());
    daemon.client().ping().await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn insecure_key_file_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let copy = daemon.home.path().join("copy.key");
    std::fs::copy(daemon.home.path().join("daemon.key"), &copy).unwrap();
    std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o644)).unwrap();
    let client = Client::builder()
        .endpoints(daemon.endpoints())
        .key_file(&copy)
        .build();
    assert_eq!(
        client.ping().await.unwrap_err().code(),
        ErrorCode::KeyInsecure
    );

    std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o600)).unwrap();
    client.ping().await.unwrap();
}

#[tokio::test]
async fn daemon_down_reports_unavailable_after_retries() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = Client::builder()
        .endpoints(
            daemon
                .endpoints()
                .with_daemon_addr(format!("127.0.0.1:{}", common::free_port())),
        )
        .retry(RetryPolicy::new(
            2,
            Duration::from_millis(20),
            Duration::from_millis(40),
        ))
        .build();
    let err = client.list().await.unwrap_err();
    assert_eq!(err.code(), ErrorCode::DaemonUnavailable, "{err}");
    assert!(err.is_retryable());
}

#[tokio::test]
async fn retries_bridge_a_daemon_restart() {
    let Some(mut daemon) = TestDaemon::start().await else {
        return;
    };
    daemon.stop().await;
    let client = Client::builder()
        .endpoints(daemon.endpoints())
        .retry(RetryPolicy::new(
            40,
            Duration::from_millis(100),
            Duration::from_millis(250),
        ))
        .build();
    let pending = tokio::spawn(async move { client.list().await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    daemon.spawn().await;
    pending.await.unwrap().unwrap();
}

#[tokio::test]
async fn shutdown_stops_the_daemon() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    client.shutdown().await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let fast = Client::builder()
        .endpoints(daemon.endpoints())
        .retry(RetryPolicy::none())
        .build();
    while fast.is_daemon_running().await {
        assert!(Instant::now() < deadline, "daemon still running");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn invalid_options_never_reach_the_daemon() {
    let Some(daemon) = TestDaemon::start().await else {
        return;
    };
    let client = daemon.client();
    let err = client
        .start(StartOptions::new("sleep 1").name("bad name"))
        .await
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidArgument);
    assert_eq!(client.list().await.unwrap().len(), 0);
}
