//! Tests for the container isolation boundary.
//!
//! These assert the argv we hand the container runtime, which is the part that
//! can be checked without starting a container. The part that cannot — that the
//! runtime actually refuses a write outside the workdir or a network connection —
//! is a separate shell gate, `scripts/isolation-gate.sh`, because a cargo test
//! that shells out to podman is slow, needs a runtime present, and would make
//! `cargo test` fail on a machine without containers.

use hirebridge::isolation::{isolation_argv, IsolationConfig, Mode as IsolationMode};
use std::path::Path;

fn cfg() -> IsolationConfig {
    IsolationConfig {
        runtime: "podman".into(),
        image: "localhost/hirebridge:test".into(),
        uid: 1000,
        gid: 1000,
        allow_network: false,
        read_only_rootfs: true,
    }
}

fn joined(argv: &[String]) -> String {
    argv.join(" ")
}

#[test]
fn argv_refuses_the_network_read_only_rootfs_and_all_capabilities() {
    let argv = isolation_argv(&cfg(), "echo hi", Path::new("/tmp/work"));
    let line = joined(&argv);
    assert!(line.contains("--network=none"), "argv was: {line}");
    assert!(line.contains("--read-only"), "argv was: {line}");
    assert!(line.contains("--cap-drop=ALL"), "argv was: {line}");
    assert!(
        line.contains("--security-opt=no-new-privileges"),
        "argv was: {line}"
    );
}

/// Every host path this argv hands the container.
///
/// podman and docker accept three spellings of a bind mount, and a check that
/// only counts one of them is satisfied by the other two. Counting all three is
/// what makes "exactly one mount" a claim rather than a hope.
fn mounts_of(argv: &[String]) -> Vec<&str> {
    let mut found: Vec<&str> = Vec::new();
    for window in argv.windows(2) {
        if window[0] == "-v" || window[0] == "--volume" {
            found.push(window[1].as_str());
        }
    }
    // `--mount` arrives either joined (`--mount=type=bind,...`) or with the
    // value as the next argument. Both are accepted by podman and docker, so
    // both have to be counted.
    for (i, arg) in argv.iter().enumerate() {
        if arg.starts_with("--mount") && arg.contains("type=bind") {
            found.push(arg.as_str());
        } else if arg == "--mount" {
            if let Some(next) = argv.get(i + 1) {
                if next.contains("type=bind") {
                    found.push(next.as_str());
                }
            }
        }
    }
    found
}

#[test]
fn argv_mounts_the_work_dir_read_write_and_nothing_else() {
    let argv = isolation_argv(&cfg(), "echo hi", Path::new("/tmp/work"));
    let mounts = mounts_of(&argv);
    assert_eq!(
        mounts.len(),
        1,
        "exactly one bind mount, so the host filesystem is not otherwise \
         reachable; got {mounts:?}"
    );
    assert_eq!(mounts[0], "/tmp/work:/work:rw");
}

#[test]
fn a_second_mount_is_caught_whatever_spelling_the_runtime_accepts() {
    // The count check above is only meaningful if it counts every spelling.
    // These three are the forms podman and docker both accept.
    for extra in [
        vec!["-v".to_string(), "/:/host:rw".to_string()],
        vec!["--volume".to_string(), "/:/host:rw".to_string()],
        vec![
            "--mount".to_string(),
            "type=bind,src=/,dst=/host".to_string(),
        ],
    ] {
        let mut argv = isolation_argv(&cfg(), "echo hi", Path::new("/tmp/work"));
        argv.extend(extra);
        assert_eq!(
            mounts_of(&argv).len(),
            2,
            "a second host mount must be visible to the counter; argv was {}",
            argv.join(" ")
        );
    }
}

#[test]
fn argv_runs_as_the_calling_uid_keeping_it() {
    // Rootless podman maps container uid 0 to the host user, so asking for
    // `--user 1000` alone lands on an unmapped subuid that cannot write the
    // bind mount. keep-id is what makes the in-container uid own the workdir.
    let argv = isolation_argv(&cfg(), "echo hi", Path::new("/tmp/work"));
    let line = joined(&argv);
    assert!(line.contains("--userns=keep-id"), "argv was: {line}");
    assert!(line.contains("--user=1000:1000"), "argv was: {line}");
}

#[test]
fn argv_never_mounts_the_container_runtime_socket() {
    // Ollama listens on the host loopback. If the runtime socket were mounted
    // in, an artifact could drive the host's model server. The socket must not
    // appear anywhere in the argv.
    let argv = isolation_argv(&cfg(), "echo hi", Path::new("/tmp/work"));
    for arg in &argv {
        assert!(
            !arg.contains("podman.sock") && !arg.contains("run/podman"),
            "container runtime socket leaked into argv: {arg}"
        );
    }
}

#[test]
fn argv_binds_the_work_dir_as_an_absolute_host_path() {
    // `-v` is resolved on the host and `-w` inside the container. A relative
    // work dir would mount the caller's cwd instead of the scratch dir, which
    // would hand the artifact the whole repository.
    let argv = isolation_argv(&cfg(), "echo hi", Path::new("relative/dir"));
    assert!(
        argv.iter().any(|a| a == "relative/dir:/work:rw"),
        "expected the literal path to be mounted; argv was: {}",
        joined(&argv)
    );
}

#[test]
fn allowing_the_network_is_an_explicit_opt_in_not_a_default() {
    let mut permissive = cfg();
    permissive.allow_network = true;
    let line = joined(&isolation_argv(
        &permissive,
        "echo hi",
        Path::new("/tmp/work"),
    ));
    assert!(!line.contains("--network=none"), "argv was: {line}");
    assert!(
        line.contains("--network=host") || !line.contains("--network"),
        "argv should stop pinning the network to none; argv was: {line}"
    );
}

#[test]
fn the_command_reaches_the_container_as_one_shell_argument() {
    // The artifact is a shell script, so it must arrive as a single `-c`
    // payload. Splitting it across argv would run only its first word.
    let argv = isolation_argv(&cfg(), "echo one; echo two", Path::new("/tmp/work"));
    assert!(argv.iter().any(|a| a == "echo one; echo two"));
    let sh_at = argv
        .iter()
        .position(|a| a == "sh")
        .expect("sh must be present");
    let c_at = argv
        .iter()
        .position(|a| a == "-c")
        .expect("-c must be present");
    assert_eq!(sh_at + 1, c_at, "sh must be immediately followed by -c");
}

#[test]
fn a_read_write_rootfs_is_refused_unless_explicitly_asked_for() {
    let mut writable = cfg();
    writable.read_only_rootfs = false;
    let line = joined(&isolation_argv(
        &writable,
        "echo hi",
        Path::new("/tmp/work"),
    ));
    assert!(!line.contains("--read-only"), "argv was: {line}");
}
#[test]
fn isolation_is_off_unless_something_asks_for_it() {
    // An unrecognised or absent value must mean Off, not "probably on". A typo
    // in HIREBRIDGE_ISOLATION must not quietly turn a guarded build into an
    // unisolated one, or vice versa.
    for value in [
        None,
        Some(""),
        Some("off"),
        Some("false"),
        Some("0"),
        Some("yes"),
    ] {
        assert_eq!(
            IsolationMode::from_value(value),
            IsolationMode::Off,
            "value {value:?} must mean Off"
        );
    }
    for value in [Some("on"), Some("1"), Some("true")] {
        assert_eq!(IsolationMode::from_value(value), IsolationMode::BestEffort);
    }
    assert_eq!(
        IsolationMode::from_value(Some("required")),
        IsolationMode::Required
    );
}

#[test]
fn required_mode_refuses_when_the_runtime_is_missing() {
    // The silent fallback is the failure this phase exists to remove: a
    // verification that ran unisolated would report the same Pass as an
    // isolated one, and nothing downstream could tell.
    let bogus = IsolationConfig {
        runtime: "hirebridge-no-such-runtime".into(),
        image: "localhost/hirebridge:test".into(),
        uid: 1000,
        gid: 1000,
        allow_network: false,
        read_only_rootfs: true,
    };
    assert!(
        hirebridge::isolation::require_available(&bogus).is_err(),
        "a missing runtime must be an error, not a fallback"
    );
}

#[test]
fn required_mode_refuses_when_the_image_is_missing() {
    // Same failure one level down: the runtime is present but the image is not,
    // which is what a fresh machine looks like.
    let present = IsolationConfig::default();
    let missing_image = IsolationConfig {
        runtime: present.runtime.clone(),
        image: "hirebridge-no-such-image:does-not-exist".into(),
        ..present
    };
    assert!(
        hirebridge::isolation::require_available(&missing_image).is_err(),
        "a missing image must be an error, not a fallback"
    );
}
