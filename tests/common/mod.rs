//! Test harness: runs a real, isolated `oxmgr` daemon per test.
//!
//! The binary is taken from `OXMGR_BIN`, then `../oxmgr/target/{release,debug}/oxmgr`,
//! then `PATH`. When none exists the E2E tests are skipped, unless
//! `OXMGR_E2E_REQUIRED=1` (set in CI), in which case they fail.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, unreachable_pub)]

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use oxmgr_sdk::{Client, Endpoints, RetryPolicy};
use tokio::process::{Child, Command};

pub fn oxmgr_bin() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("OXMGR_BIN") {
        return Some(PathBuf::from(path));
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    for profile in ["release", "debug"] {
        let candidate = manifest.join("../oxmgr/target").join(profile).join("oxmgr");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join("oxmgr"))
            .find(|candidate| candidate.is_file())
    })
}

/// Returns the binary, or `None` (and prints why) when the test should be skipped.
pub fn require_oxmgr() -> Option<PathBuf> {
    match oxmgr_bin() {
        Some(bin) => Some(bin),
        None if std::env::var("OXMGR_E2E_REQUIRED").as_deref() == Ok("1") => {
            panic!("OXMGR_E2E_REQUIRED=1 but no oxmgr binary was found (set OXMGR_BIN)")
        }
        None => {
            eprintln!("skipping E2E test: no oxmgr binary (set OXMGR_BIN)");
            None
        }
    }
}

pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Options for a test daemon.
#[derive(Default, Clone)]
pub struct DaemonOptions {
    pub dashboard_auth: Option<(String, String)>,
}

pub struct TestDaemon {
    pub bin: PathBuf,
    pub home: tempfile::TempDir,
    pub daemon_addr: String,
    pub api_addr: String,
    pub options: DaemonOptions,
    child: Option<Child>,
}

impl TestDaemon {
    pub async fn start() -> Option<Self> {
        Self::start_with(DaemonOptions::default()).await
    }

    pub async fn start_with(options: DaemonOptions) -> Option<Self> {
        let bin = require_oxmgr()?;
        // Keep the path short: Unix socket paths are limited to ~104 bytes.
        let home = tempfile::Builder::new()
            .prefix("oxsdk-")
            .tempdir_in(short_tmp())
            .unwrap();
        let mut daemon = Self {
            bin,
            home,
            daemon_addr: format!("127.0.0.1:{}", free_port()),
            api_addr: format!("127.0.0.1:{}", free_port()),
            options,
            child: None,
        };
        daemon.spawn().await;
        Some(daemon)
    }

    pub fn endpoints(&self) -> Endpoints {
        Endpoints::for_home(self.home.path())
            .with_daemon_addr(&self.daemon_addr)
            .with_api_addr(&self.api_addr)
    }

    pub fn client(&self) -> Client {
        Client::builder()
            .endpoints(self.endpoints())
            .retry(RetryPolicy::new(
                3,
                Duration::from_millis(50),
                Duration::from_millis(300),
            ))
            .build()
    }

    pub fn api_url(&self) -> String {
        format!("http://{}", self.api_addr)
    }

    pub fn command(&self) -> Command {
        let mut command = Command::new(&self.bin);
        command
            .env("OXMGR_HOME", self.home.path())
            .env("OXMGR_DAEMON_ADDR", &self.daemon_addr)
            .env("OXMGR_API_ADDR", &self.api_addr)
            .env("OXMGR_DASHBOARD", "1")
            .env_remove("OXMGR_DASHBOARD_USER")
            .env_remove("OXMGR_DASHBOARD_PASS");
        if let Some((user, pass)) = &self.options.dashboard_auth {
            command
                .env("OXMGR_DASHBOARD_USER", user)
                .env("OXMGR_DASHBOARD_PASS", pass);
        }
        command
    }

    /// Runs the `oxmgr` CLI against this daemon and returns stdout.
    pub async fn cli(&self, args: &[&str]) -> String {
        let output = self.command().args(args).output().await.unwrap();
        assert!(
            output.status.success(),
            "oxmgr {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    pub async fn spawn(&mut self) {
        let log = std::fs::File::create(self.home.path().join("daemon-test.log")).unwrap();
        let child = self
            .command()
            .args(["daemon", "run"])
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        self.child = Some(child);
        let client = self.client();
        let socket = self.home.path().join("events.sock");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if client.ping().await.is_ok() && socket.exists() {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "daemon did not start; log:\n{}",
                self.log()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Stops the daemon process and waits for it to exit.
    pub async fn stop(&mut self) {
        let _ = self.client().shutdown().await;
        if let Some(mut child) = self.child.take() {
            if tokio::time::timeout(Duration::from_secs(10), child.wait())
                .await
                .is_err()
            {
                let _ = child.kill().await;
            }
        }
    }

    pub async fn restart(&mut self) {
        self.stop().await;
        self.spawn().await;
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.home.path().join("daemon-test.log")).unwrap_or_default()
    }
}

impl Drop for TestDaemon {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.start_kill();
        }
    }
}

fn short_tmp() -> PathBuf {
    let tmp = std::env::temp_dir();
    if tmp.as_os_str().len() < 60 {
        tmp
    } else {
        PathBuf::from("/tmp")
    }
}

/// A unique process name per test.
pub fn unique(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    format!(
        "{prefix}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// Gives the daemon time to accept a just-opened event connection.
pub async fn settle() {
    tokio::time::sleep(Duration::from_millis(150)).await;
}
