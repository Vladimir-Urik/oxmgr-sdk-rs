//! Data types returned by the daemon.
//!
//! All types tolerate fields added by newer daemons (unknown fields are
//! ignored, missing optional fields take their defaults) and enums carry an
//! `Unknown` variant for values this SDK version does not know yet.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Automatic restart behaviour after a process exits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RestartPolicy {
    /// Restart after every exit, including clean exits.
    Always,
    /// Restart only when the process exits unsuccessfully (the CLI default).
    #[default]
    OnFailure,
    /// Never restart automatically.
    Never,
    /// A value introduced by a newer daemon.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// Runtime status of a managed process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ProcessStatus {
    /// Running.
    Running,
    /// Not running and not scheduled to restart.
    #[default]
    Stopped,
    /// Exited unexpectedly and not recovered yet.
    Crashed,
    /// Being restarted by the daemon.
    Restarting,
    /// The daemon gave up (crash loop or start failure).
    Errored,
    /// A scheduled job waiting for its next run.
    Scheduled,
    /// A value introduced by a newer daemon.
    #[serde(other)]
    Unknown,
}

impl ProcessStatus {
    /// Lower-case name as used by the daemon (`"running"`, ...).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Stopped => "stopped",
            Self::Crashed => "crashed",
            Self::Restarting => "restarting",
            Self::Errored => "errored",
            Self::Scheduled => "scheduled",
            Self::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for ProcessStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Steady state requested by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DesiredState {
    /// Should be running.
    Running,
    /// Should stay stopped.
    #[default]
    Stopped,
    /// A value introduced by a newer daemon.
    #[serde(other)]
    Unknown,
}

/// Result of the latest health check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum HealthStatus {
    /// No verdict yet (or no health check configured).
    #[default]
    Unknown,
    /// Last check passed.
    Healthy,
    /// Last check failed or timed out.
    Unhealthy,
}

/// External command the daemon runs to decide whether a process is healthy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct HealthCheck {
    /// Command line; exit code 0 means healthy.
    pub command: String,
    /// Seconds between checks.
    pub interval_secs: u64,
    /// Seconds before a check counts as failed.
    pub timeout_secs: u64,
    /// Consecutive failures before the process is restarted.
    pub max_failures: u32,
}

impl HealthCheck {
    /// A health check with the CLI defaults: every 30 s, 5 s timeout, 3 failures.
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            interval_secs: 30,
            timeout_secs: 5,
            max_failures: 3,
        }
    }

    /// Sets the interval between checks.
    #[must_use]
    pub fn interval_secs(mut self, secs: u64) -> Self {
        self.interval_secs = secs;
        self
    }

    /// Sets the per-check timeout.
    #[must_use]
    pub fn timeout_secs(mut self, secs: u64) -> Self {
        self.timeout_secs = secs;
        self
    }

    /// Sets how many consecutive failures trigger a restart.
    #[must_use]
    pub fn max_failures(mut self, failures: u32) -> Self {
        self.max_failures = failures;
        self
    }
}

/// Runtime limits and isolation flags.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ResourceLimits {
    /// Memory limit in MiB.
    #[serde(default)]
    pub max_memory_mb: Option<u64>,
    /// CPU limit in percent of one core.
    #[serde(default)]
    pub max_cpu_percent: Option<f32>,
    /// Enforce the limits with cgroups (Linux).
    #[serde(default)]
    pub cgroup_enforce: bool,
    /// Hide GPUs from the process.
    #[serde(default)]
    pub deny_gpu: bool,
}

impl ResourceLimits {
    /// Empty limits.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the memory limit.
    #[must_use]
    pub fn max_memory_mb(mut self, mb: u64) -> Self {
        self.max_memory_mb = Some(mb);
        self
    }

    /// Sets the CPU limit.
    #[must_use]
    pub fn max_cpu_percent(mut self, percent: f32) -> Self {
        self.max_cpu_percent = Some(percent);
        self
    }

    /// Enforces the limits with cgroups.
    #[must_use]
    pub fn cgroup_enforce(mut self, enforce: bool) -> Self {
        self.cgroup_enforce = enforce;
        self
    }

    /// Hides GPUs from the process.
    #[must_use]
    pub fn deny_gpu(mut self, deny: bool) -> Self {
        self.deny_gpu = deny;
        self
    }
}

/// What started a run of a scheduled job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum JobTrigger {
    /// The cron schedule came due.
    Schedule,
    /// Started manually (`restart`).
    Manual,
    /// A value introduced by a newer daemon.
    #[serde(other)]
    Unknown,
}

/// One finished run of a scheduled job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct JobRun {
    /// Start time (Unix seconds).
    pub started_at: u64,
    /// End time (Unix seconds).
    pub finished_at: u64,
    /// Run time in seconds.
    pub duration_secs: u64,
    /// Exit code, `None` when killed by a signal.
    pub exit_code: Option<i32>,
    /// Signal name such as `SIGKILL`.
    #[serde(default)]
    pub signal: Option<String>,
    /// Whether the run succeeded.
    pub success: bool,
    /// What started the run.
    pub trigger: JobTrigger,
}

/// A process managed by the daemon, as reported by `list` and `status`.
///
/// The daemon removes `env` and redacts `pull_secret_hash` before sending
/// this record, so it never carries secrets.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
#[allow(clippy::struct_excessive_bools)]
pub struct ManagedProcess {
    /// Numeric identifier.
    pub id: u64,
    /// Unique name.
    pub name: String,
    /// Executable.
    pub command: String,
    /// Arguments.
    pub args: Vec<String>,
    /// Command run before a reload.
    pub pre_reload_cmd: Option<String>,
    /// Working directory.
    pub cwd: Option<PathBuf>,
    /// Environment (always empty over the wire: the daemon redacts it).
    pub env: HashMap<String, String>,
    /// Restart policy.
    pub restart_policy: RestartPolicy,
    /// Restart budget.
    pub max_restarts: u32,
    /// Restarts so far.
    pub restart_count: u32,
    /// Crash-loop threshold.
    pub crash_restart_limit: u32,
    /// Timestamps of recent automatic restarts.
    pub auto_restart_history: Vec<u64>,
    /// Namespace.
    pub namespace: Option<String>,
    /// Git repository used by `pull`.
    pub git_repo: Option<String>,
    /// Git ref used by `pull`.
    pub git_ref: Option<String>,
    /// `"<redacted>"` when a pull webhook secret is configured.
    pub pull_secret_hash: Option<String>,
    /// `SO_REUSEPORT` zero-downtime reloads.
    pub reuse_port: bool,
    /// Signal sent on stop.
    pub stop_signal: Option<String>,
    /// Grace period before `SIGKILL`.
    pub stop_timeout_secs: u64,
    /// Delay before an automatic restart.
    pub restart_delay_secs: u64,
    /// Upper bound of the exponential restart backoff.
    pub restart_backoff_cap_secs: u64,
    /// Uptime after which the backoff resets.
    pub restart_backoff_reset_secs: u64,
    /// Current backoff attempt.
    pub restart_backoff_attempt: u32,
    /// Delay before the first start.
    pub start_delay_secs: u64,
    /// Restart on file changes.
    pub watch: bool,
    /// Watched paths.
    pub watch_paths: Vec<PathBuf>,
    /// Ignored path patterns.
    pub ignore_watch: Vec<String>,
    /// Debounce of the watcher.
    pub watch_delay_secs: u64,
    /// Cluster mode (Node.js).
    pub cluster_mode: bool,
    /// Cluster instances.
    pub cluster_instances: Option<u32>,
    /// Resource limits.
    pub resource_limits: Option<ResourceLimits>,
    /// cgroup path (Linux).
    pub cgroup_path: Option<String>,
    /// Operating-system PID while running.
    pub pid: Option<u32>,
    /// Runtime status.
    pub status: ProcessStatus,
    /// Desired state.
    pub desired_state: DesiredState,
    /// Exit code of the last exit.
    pub last_exit_code: Option<i32>,
    /// Path of the stdout log.
    pub stdout_log: PathBuf,
    /// Path of the stderr log.
    pub stderr_log: PathBuf,
    /// Health check.
    pub health_check: Option<HealthCheck>,
    /// Health verdict.
    pub health_status: HealthStatus,
    /// Consecutive health failures.
    pub health_failures: u32,
    /// Last health check (Unix seconds).
    pub last_health_check: Option<u64>,
    /// Next health check (Unix seconds).
    pub next_health_check: Option<u64>,
    /// Last health check error.
    pub last_health_error: Option<String>,
    /// Last crash or start error (stderr tail).
    pub last_error: Option<String>,
    /// Wait for the health check before reporting online.
    pub wait_ready: bool,
    /// Readiness deadline.
    pub ready_timeout_secs: u64,
    /// CPU usage in percent.
    pub cpu_percent: f32,
    /// Resident memory in bytes.
    pub memory_bytes: u64,
    /// Time of the last metrics sample (Unix seconds).
    pub last_metrics_at: Option<u64>,
    /// Last start (Unix seconds).
    pub last_started_at: Option<u64>,
    /// Last stop (Unix seconds).
    pub last_stopped_at: Option<u64>,
    /// Stable hash of the configuration.
    pub config_fingerprint: String,
    /// Timestamp format of log lines.
    pub log_date_format: Option<String>,
    /// Write stdout and stderr to one file.
    pub unified_logs: bool,
    /// Cron expression for periodic restarts.
    pub cron_restart: Option<String>,
    /// Cron expression of a scheduled job.
    pub schedule: Option<String>,
    /// Next run of a scheduled job (Unix seconds).
    pub next_run_at: Option<u64>,
    /// Recent runs of a scheduled job, newest last.
    pub job_runs: Vec<JobRun>,
}

impl ManagedProcess {
    /// Whether the process is a scheduled job rather than a service.
    pub fn is_job(&self) -> bool {
        self.schedule.is_some()
    }

    /// Whether the process is running with a PID.
    pub fn is_running(&self) -> bool {
        self.status == ProcessStatus::Running && self.pid.is_some()
    }

    /// Full command line (`command` followed by `args`).
    pub fn command_line(&self) -> String {
        std::iter::once(self.command.as_str())
            .chain(self.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Log file locations of a process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ProcessLogs {
    /// stdout log file.
    pub stdout: PathBuf,
    /// stderr log file.
    pub stderr: PathBuf,
}

/// Which log stream to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum LogStream {
    /// Standard output.
    #[default]
    Stdout,
    /// Standard error.
    Stderr,
}

impl LogStream {
    /// Name used by the HTTP API.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
        }
    }
}

/// Outcome of a mutating command (`start`, `stop`, `restart`, `reload`, `delete`, `pull`).
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub struct CommandOutcome {
    /// Human-readable message from the daemon, e.g. `"stopped api (3)"`.
    pub message: String,
    /// The affected process, for single-target commands.
    pub process: Option<ManagedProcess>,
    /// The affected processes, for `all` commands.
    pub processes: Vec<ManagedProcess>,
}

/// Raw response envelope of the IPC protocol.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct IpcResponse {
    pub(crate) ok: bool,
    #[serde(default)]
    pub(crate) message: String,
    #[serde(default)]
    pub(crate) process: Option<ManagedProcess>,
    #[serde(default)]
    pub(crate) processes: Vec<ManagedProcess>,
    #[serde(default)]
    pub(crate) logs: Option<ProcessLogs>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_enum_values_do_not_break_decoding() {
        let process: ManagedProcess = serde_json::from_str(
            r#"{"id":1,"name":"a","status":"hibernating","desired_state":"paused",
                "restart_policy":"sometimes","brand_new_field":true}"#,
        )
        .expect("decodes");
        assert_eq!(process.status, ProcessStatus::Unknown);
        assert_eq!(process.desired_state, DesiredState::Unknown);
        assert_eq!(process.restart_policy, RestartPolicy::Unknown);
    }

    #[test]
    fn decodes_real_daemon_record() {
        let json = include_str!("../tests/fixtures/process.json");
        let process: ManagedProcess = serde_json::from_str(json).expect("decodes");
        assert_eq!(process.name, "t1");
        assert_eq!(process.status, ProcessStatus::Running);
        assert_eq!(process.restart_policy, RestartPolicy::OnFailure);
        assert_eq!(process.command_line(), "sh -c echo hi; sleep 30");
        assert!(process.is_running());
        assert!(!process.is_job());
    }

    #[test]
    fn health_check_builder_uses_cli_defaults() {
        let check = HealthCheck::new("true").interval_secs(2);
        assert_eq!(check.interval_secs, 2);
        assert_eq!(check.timeout_secs, 5);
        assert_eq!(check.max_failures, 3);
    }
}
