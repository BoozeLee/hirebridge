//! Container isolation for artifacts under test.
//!
//! HireBridge executes verification commands through `sh -c`, which is
//! unconstrained by design: a verification command is meant to be able to run
//! `cargo test` or `npm ci`. That is fine while the command comes from the
//! operator. It stops being fine the moment the text being executed was written
//! by a model, because "the operator asked for this" is no longer a statement
//! about the text being run.
//!
//! This module runs such a command inside a container instead, so a bad artifact
//! can only damage the scratch directory it was given.
//!
//! What the boundary is, precisely: a containerised **filesystem and network**.
//! It is not a safe shell. Nothing here stops a script from doing anything it
//! likes inside the workdir; the point is that the workdir is a disposable
//! TempDir, the root filesystem is read-only, there is no network, and the
//! process holds no capabilities. For the threat that actually exists here —
//! a local model emitting `rm -rf`, a wrong path, or a `curl | sh` — that is
//! the right boundary. Constraining what a shell can *do* needs a seccomp
//! profile and is a different, larger piece of work.
//!
//! Scope: this isolates the artifact under test. It does not and must not
//! sandbox the agent or any other process on the host.

use crate::exec;
use anyhow::{Context, Result};
use std::io;
use std::path::Path;
use std::time::Duration;

/// Where the workdir is mounted inside the container.
const WORKDIR: &str = "/work";

/// How the artifact is run once the container is up.
const SHELL: &str = "sh";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsolationConfig {
    pub runtime: String,
    pub image: String,
    pub uid: u32,
    pub gid: u32,
    pub allow_network: bool,
    pub read_only_rootfs: bool,
}

impl Default for IsolationConfig {
    /// Reads `HIREBRIDGE_ISOLATION_RUNTIME`, `HIREBRIDGE_ISOLATION_IMAGE` and
    /// `HIREBRIDGE_ISOLATION_NETWORK`, defaulting to the locked-down shape:
    /// podman, a local image, no network. Anything looser has to be asked for.
    fn default() -> Self {
        let uid = current_uid();
        Self {
            runtime: std::env::var("HIREBRIDGE_ISOLATION_RUNTIME")
                .unwrap_or_else(|_| "podman".to_string()),
            image: std::env::var("HIREBRIDGE_ISOLATION_IMAGE")
                .unwrap_or_else(|_| "localhost/hirebridge:test".to_string()),
            uid,
            gid: current_gid(),
            allow_network: matches!(
                std::env::var("HIREBRIDGE_ISOLATION_NETWORK").as_deref(),
                Ok("host") | Ok("bridge")
            ),
            read_only_rootfs: true,
        }
    }
}

fn current_uid() -> u32 {
    std::process::Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(1000)
}

fn current_gid() -> u32 {
    std::process::Command::new("id")
        .arg("-g")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(1000)
}

/// The exact argument vector handed to the container runtime.
///
/// Split out from the spawn so the security-relevant part can be asserted
/// without a container runtime present. Every flag here is load-bearing and has
/// a test naming what it stops; adding a flag means adding that test.
pub fn isolation_argv(cfg: &IsolationConfig, command: &str, work_dir: &Path) -> Vec<String> {
    let mut argv = vec![
        cfg.runtime.clone(),
        "run".to_string(),
        "--rm".to_string(),
        // Without this, `sh` is SIGKILLed but the container's init is not, so a
        // timeout could leave the container running with no way to reach it.
        "--name".to_string(),
        format!("hirebridge-iso-{}", std::process::id()),
    ];

    if cfg.read_only_rootfs {
        argv.push("--read-only".to_string());
    }
    argv.push("--cap-drop=ALL".to_string());
    argv.push("--security-opt=no-new-privileges".to_string());
    // Rootless podman maps container uid 0 onto the host user, so `--user 1000`
    // on its own resolves to an unmapped subuid that cannot write the workdir.
    // keep-id is what makes the in-container uid the owner of the bind mount.
    argv.push("--userns=keep-id".to_string());
    argv.push(format!("--user={}:{}", cfg.uid, cfg.gid));

    if !cfg.allow_network {
        argv.push("--network=none".to_string());
    }

    argv.push("-w".to_string());
    argv.push(WORKDIR.to_string());
    argv.push("-v".to_string());
    // `-v` is resolved on the host, so this must be the host path. It is used
    // verbatim rather than canonicalised so a test can assert the exact string,
    // and the caller is required to pass a disposable directory.
    argv.push(format!("{}:{}:rw", work_dir.display(), WORKDIR));

    argv.push(cfg.image.clone());
    argv.push(SHELL.to_string());
    argv.push("-c".to_string());
    argv.push(command.to_string());
    argv
}

/// Runs `command` in a container, with `work_dir` as its only writable path.
///
/// The duration is measured here, for the same reason `exec::run_timed` measures
/// its own: the metric should describe the work, not the parent's clock.
pub fn run_isolated_timed(
    command: &str,
    work_dir: &Path,
    timeout_secs: u64,
    cfg: &IsolationConfig,
) -> io::Result<(String, i32, Duration)> {
    let started = std::time::Instant::now();
    let argv = isolation_argv(cfg, command, work_dir);
    let (program, args) = argv.split_first().expect("argv always has a program");
    let child = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    let note = format!(
        "\n[hirebridge] isolated command timed out after {}s; the container was \
         signalled but may still be running as hirebridge-iso-{}",
        timeout_secs,
        std::process::id()
    );
    let out = exec::wait_with_timeout(child, Duration::from_secs(timeout_secs), note)?;
    let combined = if out.stderr.is_empty() {
        out.stdout
    } else {
        format!("{}\n{}", out.stdout, out.stderr)
    };
    Ok((
        combined.trim_end().to_string(),
        out.exit_code,
        started.elapsed(),
    ))
}

/// Whether artifact isolation is switched on.
///
/// Off by default and deliberately opt-in: turning it on requires a container
/// runtime and a local image, and a verification that silently changed how it
/// executes would change what its Pass means. Set `HIREBRIDGE_ISOLATION=required`
/// to refuse to verify at all when isolation cannot be honoured, rather than
/// quietly running the artifact unisolated.
pub fn mode() -> Mode {
    Mode::from_value(std::env::var("HIREBRIDGE_ISOLATION").ok().as_deref())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Run the command directly on the host.
    Off,
    /// Isolate it, but proceed if the runtime is unavailable.
    BestEffort,
    /// Refuse to run rather than execute an artifact unisolated.
    Required,
}

impl Mode {
    /// Parsed rather than matched inline so the default is testable without
    /// mutating the process environment, which is shared by parallel tests.
    pub fn from_value(value: Option<&str>) -> Self {
        match value {
            Some("required") => Self::Required,
            Some("on") | Some("1") | Some("true") => Self::BestEffort,
            _ => Self::Off,
        }
    }
}

/// Runs a verification command, in a container when isolation is on.
///
/// Every verification path goes through here rather than calling
/// `exec::run_timed` directly, so switching isolation on cannot leave one
/// caller behind — the failure mode that made the read-time-only index budget
/// and the write-path budget behave differently.
pub fn run(command: &str, work_dir: &Path, timeout_secs: u64) -> Result<(String, i32, Duration)> {
    let mode = mode();
    if mode == Mode::Off {
        let (out, code, elapsed) = exec::run_timed(command, work_dir, timeout_secs)?;
        return Ok((out, code, elapsed));
    }

    let cfg = IsolationConfig::default();
    if let Err(err) = require_available(&cfg) {
        if mode == Mode::Required {
            return Err(err);
        }
        tracing::warn!(
            error = %err,
            "isolation is on but unavailable; running the command UNISOLATED on the \
             host. Set HIREBRIDGE_ISOLATION=required to refuse instead."
        );
        let (out, code, elapsed) = exec::run_timed(command, work_dir, timeout_secs)?;
        return Ok((out, code, elapsed));
    }

    tracing::info!(image = %cfg.image, runtime = %cfg.runtime, "running artifact isolated");
    let (out, code, elapsed) = run_isolated_timed(command, work_dir, timeout_secs, &cfg)?;
    Ok((out, code, elapsed))
}

/// Fails loudly when isolation was required but cannot be honoured.
///
/// A verification that silently fell back to running an unisolated artifact
/// would report the same Pass as an isolated one, which is the failure this
/// whole phase exists to remove.
pub fn require_available(cfg: &IsolationConfig) -> Result<()> {
    let out = std::process::Command::new(&cfg.runtime)
        .arg("--version")
        .output()
        .with_context(|| {
            format!(
                "isolation is required but the runtime {:?} is not runnable",
                cfg.runtime
            )
        })?;
    if !out.status.success() {
        anyhow::bail!("isolation runtime {:?} --version failed", cfg.runtime);
    }
    let inspect = std::process::Command::new(&cfg.runtime)
        .args(["image", "inspect", &cfg.image])
        .output()
        .with_context(|| format!("isolation image {:?} is not present locally", cfg.image))?;
    if !inspect.status.success() {
        anyhow::bail!(
            "isolation image {:?} is not present locally; pull it or set \
             HIREBRIDGE_ISOLATION_IMAGE",
            cfg.image
        );
    }
    Ok(())
}
