use anyhow::{bail, Context, Result};
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const TIMEOUT_EXIT_CODE: i32 = 124;

pub(crate) struct Output {
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    pub(crate) exit_code: i32,
}

pub(crate) fn wait_with_timeout(
    child: std::process::Child,
    timeout: Duration,
    timeout_note: String,
) -> io::Result<Output> {
    let mut child = child;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait()? {
            Some(status) => {
                let code = status.code().unwrap_or(-1);
                let mut stdout = String::new();
                let mut stderr = String::new();
                if let Some(mut p) = child.stdout.take() {
                    let _ = p.read_to_string(&mut stdout);
                }
                if let Some(mut p) = child.stderr.take() {
                    let _ = p.read_to_string(&mut stderr);
                }
                return Ok(Output {
                    stdout,
                    stderr,
                    exit_code: code,
                });
            }
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(Output {
                    stdout: timeout_note,
                    stderr: String::new(),
                    exit_code: TIMEOUT_EXIT_CODE,
                });
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// Runs `sh -c <command>` in `cwd`, killing the child after `timeout_secs`.
/// Returns (combined output, exit code, wall-clock duration); exit code 124
/// means timed out. The duration is returned rather than re-measured by the
/// caller so the metric describes this process and not its parent's clock.
pub fn run_timed(
    command: &str,
    cwd: &Path,
    timeout_secs: u64,
) -> io::Result<(String, i32, Duration)> {
    let started = Instant::now();
    let child = Command::new("sh")
        .arg("-c")
        .arg(command)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let note = format!("\n[hirebridge] command timed out after {}s", timeout_secs);
    let out = wait_with_timeout(child, Duration::from_secs(timeout_secs), note)?;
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

/// Shallow-clones `url` into `dest`. Errors when git fails so callers can
/// record a failed verification instead of running against an empty dir.
pub fn clone_repo(url: &str, dest: &Path, timeout_secs: u64) -> Result<()> {
    let dest_str = dest
        .to_str()
        .context("clone destination is not valid UTF-8")?
        .to_string();
    let child = Command::new("git")
        .args(["clone", "--depth", "1", url, &dest_str])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to spawn git clone")?;
    let out = wait_with_timeout(
        child,
        Duration::from_secs(timeout_secs),
        format!("[hirebridge] git clone timed out after {}s", timeout_secs),
    )?;
    if out.exit_code != 0 {
        bail!("git clone failed for {}: {}", url, out.stderr.trim());
    }
    Ok(())
}

/// Paths git tracks in `repo`, relative to its root.
///
/// The tamper suite uses this to aim at files the repo actually has. Guessing
/// paths instead produced mutations that silently changed nothing and were then
/// reported as missed detections. Going through git rather than a directory
/// walk also skips build output and anything .gitignore excludes, which are not
/// part of what a candidate is claiming.
pub fn git_tracked_files(repo: &Path) -> Result<Vec<String>> {
    let (stdout, exit_code, _) = run_timed("git ls-files", repo, 30)?;
    if exit_code != 0 {
        bail!("git ls-files failed in {}", repo.display());
    }
    Ok(stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect())
}

/// Restores `repo` to HEAD state: discards modifications and removes untracked files.
pub fn git_restore(repo: &Path) -> Result<()> {
    for args in [vec!["checkout", "--", "."], vec!["clean", "-fdq"]] {
        let status = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("failed to spawn git restore")?;
        if !status.success() {
            bail!("git {:?} failed in {}", args, repo.display());
        }
    }
    Ok(())
}
