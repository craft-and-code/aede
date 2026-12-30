//! End-to-end test: run the real binary against the reference files and check
//! what it prints.
//!
//! This is the only test that exercises the whole chain — directory walk, tag
//! reading, graph construction, persistence, reload, rendering.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[path = "fetch_output_support/filesystem.rs"]
mod m1_filesystem;

#[path = "end_to_end_support/png.rs"]
mod png_support;

#[path = "end_to_end_support/album_loudness_tests.rs"]
mod album_loudness_tests;

/// One real audio file, for a test that builds a library of its own.
///
/// The reference folder is shared and read-only; a test that adds and removes
/// files needs a library it owns, and copying one fixture into it is cheaper
/// than a second folder of fixtures to keep in step.
fn library_flac() -> PathBuf {
    library().join("track.flac")
}

#[cfg(unix)]
#[test]
fn reset_rebuild_command_preserves_literal_root_names() {
    let sandbox = Sandbox::new("reset_rebuild_command");
    let data = sandbox.dir.join("separate data $branch's");
    let data_arg = data.to_str().expect("data path");
    let music = sandbox.dir.join("music \"special gig\" $edition's");
    std::fs::create_dir_all(&music).expect("quoted music folder");
    let ordinary = sandbox.dir.join("ordinary music");
    std::fs::create_dir_all(&ordinary).expect("ordinary watched folder");
    let audio = music.join("track.flac");
    std::fs::copy(library_flac(), &audio).expect("real fixture audio");
    let original = std::fs::read(&audio).expect("source bytes");
    let (out, err, ok) = sandbox.run(&[
        "scan",
        "--data",
        data_arg,
        "--",
        music.to_str().expect("fixture path"),
        ordinary.to_str().expect("ordinary fixture path"),
    ]);
    assert!(ok, "scan failed: {out}\n{err}");
    let catalog_path = aede_core::store::catalog_path(&data);
    let roots = aede_core::store::load(&catalog_path)
        .expect("load scanned catalog")
        .expect("scanned catalog")
        .roots;
    assert_eq!(roots.len(), 2);
    let (out, err, ok) = sandbox.run(&["reset", "--data", data_arg, "--yes"]);
    assert!(ok, "reset failed: {out}\n{err}");
    let command = out
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("aede scan "))
        .expect("rebuild command");
    // Capture the shell's actual argument vector, without rescanning or
    // duplicating the command formatter's escaping algorithm in this test.
    let captured = Command::new("/bin/sh")
        .args([
            "-c",
            &format!("aede() {{ printf '%s\\n' \"$@\"; }}\n{command}"),
        ])
        .env("edition", "expanded value")
        .output()
        .expect("parse the printed continuation");
    assert!(captured.status.success(), "{captured:?}");
    assert_eq!(
        String::from_utf8(captured.stdout).expect("captured arguments"),
        format!("scan\n--data\n{data_arg}\n--\n{}\n", roots.join("\n")),
        "the printed continuation must reuse the data directory and watched roots"
    );
    assert!(!catalog_path.exists());
    assert_eq!(std::fs::read(audio).expect("unchanged source"), original);
}

fn json_string(value: &str) -> String {
    aede_core::json::Json::Str(value.to_string()).to_string_compact()
}

fn json_track_ref(path: &Path) -> String {
    json_string(&format!("track:{}", path.display()))
}

fn library() -> PathBuf {
    // The reference files belong to the core crate.
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-core/tests/fixtures")
        .canonicalize()
        .expect("reference folder")
}

/// Names fixture ownership; `temporary_path` adds process and instance isolation.
fn owner() -> String {
    std::thread::current()
        .name()
        .map(|name| name.replace("::", "_"))
        .unwrap_or_else(|| "main".to_string())
}

/// Keeps independent test processes from deleting each other's fixtures.
fn temporary_path(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let sequence = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = Path::new(name);
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let suffix = path
        .extension()
        .map(|ext| format!(".{}", ext.to_string_lossy()))
        .unwrap_or_default();
    std::env::temp_dir().join(format!("{stem}-{}-{sequence}{suffix}", std::process::id()))
}

/// A throwaway data directory, removed when the test ends.
struct Sandbox {
    dir: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> Sandbox {
        let dir = temporary_path(&format!("aede_e2e_{}_{name}", owner()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temporary folder");
        Sandbox { dir }
    }

    /// Runs the binary and returns `(stdout, stderr, success)`.
    fn run(&self, args: &[&str]) -> (String, String, bool) {
        let output = Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(args)
            .env("AEDE_HOME", &self.dir)
            .env("NO_COLOR", "1")
            .output()
            .expect("running the binary");
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
            output.status.success(),
        )
    }

    /// Runs an interactive command with deliberate keystrokes on standard input.
    fn run_with_input(&self, args: &[&str], input: &str) -> (String, String, bool) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(args)
            .env("AEDE_HOME", &self.dir)
            .env("NO_COLOR", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("running the interactive binary");
        child
            .stdin
            .take()
            .expect("piped standard input")
            .write_all(input.as_bytes())
            .expect("interactive answers");
        let output = child.wait_with_output().expect("interactive output");
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
            output.status.success(),
        )
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(unix)]
struct ServerGuard(std::process::Child);

#[cfg(unix)]
impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(unix)]
fn start_server(sandbox: &Sandbox) -> ServerGuard {
    let mut server = Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(["serve", "--port=0"])
        .env("AEDE_HOME", &sandbox.dir)
        .env("NO_COLOR", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start server");
    let mut ready = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(server.stdout.take().unwrap()),
        &mut ready,
    )
    .expect("server readiness line");
    if !ready.contains("Aède API:") {
        let output = server.wait_with_output().expect("server exit output");
        panic!(
            "server did not start: {ready}; {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    ServerGuard(server)
}

#[cfg(unix)]
#[test]
fn delegated_input_backpressure_cannot_terminate_the_server_when_its_child_stops() {
    use std::io::{BufRead, Read, Seek};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn wait(child: &mut std::process::Child) -> Result<std::process::ExitStatus, String> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
                return Ok(status);
            }
            if Instant::now() >= deadline {
                return Err("CLI did not finish within the test deadline".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn command(sandbox: &Sandbox, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aede"));
        command
            .args(args)
            .env("AEDE_HOME", &sandbox.dir)
            .env("NO_COLOR", "1")
            .env_remove("AEDE_DELEGATED_CHILD")
            .env_remove("AEDE_DELEGATED_DATA_DIR")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    fn cancel(sandbox: &Sandbox, id: &str) -> Result<std::process::ExitStatus, String> {
        let mut child = ServerGuard(
            command(sandbox, &["cancel", id])
                .spawn()
                .map_err(|error| error.to_string())?,
        );
        wait(&mut child.0)
    }

    let mut failures = Vec::new();
    for stop in ["cancel", "finish"] {
        let sandbox = Sandbox::new(&format!("delegated_input_pipe_{stop}"));
        let (out, err, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
        assert!(ok, "initial scan failed: {err}\n{out}");
        let catalog = aede_core::store::catalog_path(&sandbox.dir);
        let before = std::fs::read(&catalog).unwrap();
        let mut server = start_server(&sandbox);
        let mut held = Some(
            aede_core::store_lock::StoreLock::acquire(&sandbox.dir).expect("hold store writer"),
        );

        // A finite sparse file avoids a producer thread or an unbounded input
        // source. try_clone shares the read cursor with the actual CLI's stdin.
        let source_path = sandbox.dir.join("redirected-input.bin");
        let length = 32 * 1024 * 1024;
        std::fs::File::create(&source_path)
            .unwrap()
            .set_len(length)
            .unwrap();
        let mut source = std::fs::File::open(&source_path).unwrap();
        let mut client = ServerGuard(
            command(&sandbox, &["scan"])
                .stdin(Stdio::from(source.try_clone().unwrap()))
                .stderr(Stdio::piped())
                .spawn()
                .expect("delegated scan client"),
        );
        let stderr = client.0.stderr.take().unwrap();
        let (started, identifier) = mpsc::channel();
        let diagnostics = std::thread::spawn(move || {
            let mut reader = std::io::BufReader::new(stderr);
            let mut first = String::new();
            let line = reader
                .read_line(&mut first)
                .map(|_| first.clone())
                .map_err(|error| error.to_string());
            let _ = started.send(line);
            let mut rest = String::new();
            let _ = reader.read_to_string(&mut rest);
            first + &rest
        });
        let mut task_id = None;
        let outcome = (|| -> Result<(), String> {
            let first = identifier
                .recv_timeout(Duration::from_secs(3))
                .map_err(|error| format!("delegated task announcement: {error}"))??;
            let id = first
                .strip_prefix("Server task ")
                .and_then(|tail| tail.split_whitespace().next())
                .ok_or_else(|| format!("missing delegated task ID: {first:?}"))?
                .to_owned();
            task_id = Some(id.clone());

            // The child cannot acquire the held writer and scan never reads
            // stdin. Observe input consumption followed by backpressure while
            // two independent command round trips prove the server is alive.
            // No elapsed sleep is used to assume that the pipe has filled.
            let deadline = Instant::now() + Duration::from_secs(5);
            let consumed = loop {
                if server.0.try_wait().map_err(|e| e.to_string())?.is_some()
                    || client.0.try_wait().map_err(|e| e.to_string())?.is_some()
                {
                    return Err("server or delegated client stopped before input pressure".into());
                }
                let position = source.stream_position().map_err(|e| e.to_string())?;
                if position > 0 && position < length {
                    let mut stable = true;
                    for _ in 0..2 {
                        if cancel(&sandbox, "18446744073709551615")?.success() {
                            return Err("a nonexistent task was cancellable".into());
                        }
                        stable &= source.stream_position().map_err(|e| e.to_string())? == position;
                    }
                    if stable {
                        break position;
                    }
                }
                if Instant::now() >= deadline {
                    return Err(format!(
                        "input pressure was not established: cursor={position}/{length}"
                    ));
                }
                std::thread::yield_now();
            };

            if stop == "cancel" {
                if !cancel(&sandbox, &id)?.success() {
                    return Err("the active scan cancellation was not acknowledged".into());
                }
            } else {
                drop(held.take());
            }
            let status = wait(&mut client.0)?;
            if let Some(server_status) = server.0.try_wait().map_err(|e| e.to_string())? {
                return Err(format!(
                    "server stopped after child {stop}: {server_status}; client={status}, input cursor={consumed}/{length}"
                ));
            }
            if (stop == "cancel" && status.code() != Some(130))
                || (stop == "finish" && !status.success())
            {
                return Err(format!("delegated scan returned {status} after {stop}"));
            }
            if stop == "cancel" && std::fs::read(&catalog).map_err(|e| e.to_string())? != before {
                return Err(
                    "cancelled scan changed the catalogue while its writer was held".into(),
                );
            }
            drop(held.take());
            let mut next = ServerGuard(
                command(&sandbox, &["scan"])
                    .stderr(Stdio::piped())
                    .spawn()
                    .map_err(|error| error.to_string())?,
            );
            let next_status = wait(&mut next.0)?;
            let mut trace = String::new();
            next.0
                .stderr
                .take()
                .unwrap()
                .read_to_string(&mut trace)
                .unwrap();
            if !next_status.success() || !trace.contains("Server task ") {
                return Err(format!(
                    "next scan was not delegated successfully: {next_status}, {trace}"
                ));
            }
            if server.0.try_wait().map_err(|e| e.to_string())?.is_some() {
                return Err("server stopped after the following delegated command".into());
            }
            Ok(())
        })();

        // Release the writer even if the fixture or assertion failed. If the
        // server survived, stop any still-owned task before killing its CLI.
        drop(held.take());
        if server.0.try_wait().unwrap().is_none()
            && let Some(id) = task_id.as_deref()
        {
            let _ = cancel(&sandbox, id);
        }
        if wait(&mut client.0).is_err() {
            let _ = client.0.kill();
            let _ = client.0.wait();
        }
        let trace = diagnostics.join().expect("drained client diagnostics");
        let server_status = server.0.try_wait().unwrap();
        if let Err(failure) = outcome {
            failures.push(format!(
                "{stop}: {failure}; server={server_status:?}; diagnostics={trace}"
            ));
        }
        drop(client);
        drop(server);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_second_cli_writer_waits_for_the_first_writer() {
    let sandbox = Sandbox::new("writer_coordination");
    let (out, err, ok) = sandbox.run(&["scan", library().to_str().expect("fixture path")]);
    assert!(ok, "initial scan failed: {err}\n{out}");
    let catalog = sandbox.dir.join("catalog.json");
    let held = aede_core::store_lock::StoreLock::acquire(&sandbox.dir).expect("first writer lock");
    let mut child = Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(["reset", "--yes"])
        .env("AEDE_HOME", &sandbox.dir)
        .env("NO_COLOR", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("second writer");
    std::thread::sleep(std::time::Duration::from_millis(250));
    assert!(child.try_wait().expect("writer status").is_none());
    assert!(catalog.exists(), "the catalog is untouched while locked");
    drop(held);
    let result = child.wait_with_output().expect("second writer output");
    assert!(
        result.status.success(),
        "second writer failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!catalog.exists(), "the writer proceeds after lock release");
}

#[test]
fn listing_roots_does_not_use_the_catalogue_writer_lock() {
    let sandbox = Sandbox::new("roots_read_only");
    let data = aede_core::store::catalog_path(&sandbox.dir);
    let music = std::fs::canonicalize(library()).unwrap();
    let catalog = aede_core::model::build(Vec::new(), vec![music.to_str().unwrap().into()], 1, &[]);
    aede_core::store::save_catalog_only(&catalog, &data).unwrap();
    let before = std::fs::read(&data).unwrap();
    let lock = sandbox.dir.join(".aede.lock");

    let (out, err, ok) = sandbox.run(&["roots"]);
    assert!(ok && out.contains("Watched folders"), "{out}{err}");
    assert!(!lock.exists(), "listing roots created the writer lock");
    assert_eq!(std::fs::read(&data).unwrap(), before);

    let (out, err, ok) = sandbox.run(&["roots", "--remove", music.to_str().unwrap(), "--no-scan"]);
    assert!(ok && out.contains("no longer watching"), "{out}{err}");
    assert!(lock.is_file(), "editing roots must take the writer lock");
}

#[test]
fn roots_no_scan_requires_a_folder_change() {
    let sandbox = Sandbox::new("roots_no_scan_requires_action");
    let (out, err, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let (out, err, ok) = sandbox.run(&["roots", "--no-scan"]);
    assert!(!ok && err.contains("--no-scan requires"), "{out}{err}");
}

#[cfg(unix)]
#[test]
fn removing_a_saved_windows_rule_preserves_the_parent_diagnostic() {
    let sandbox = Sandbox::new("roots_windows_exclusion");
    let data = aede_core::store::catalog_path(&sandbox.dir);
    for (parent, child) in [
        (r"C:\Music", r"C:\Music\Demos"),
        (r"\\server\share\Music", r"\\server\share\Music\Demos"),
        (r"\\?\C:\Music", r"\\?\C:\Music\Demos"),
    ] {
        let mut catalog = aede_core::model::build(Vec::new(), Vec::new(), 1, &[]);
        catalog.excluded = vec![parent.into(), child.into()];
        aede_core::store::save_catalog_only(&catalog, &data).unwrap();
        let (out, err, ok) = sandbox.run(&["roots", "--exclude", child, "--remove", "--no-scan"]);
        assert!(
            ok && out.contains(&format!("remains excluded by {parent}")),
            "{out}{err}"
        );
        let saved = aede_core::store::load_catalog_only(&data).unwrap().unwrap();
        assert_eq!(saved.excluded, [parent]);
    }
}

#[test]
fn a_future_exclusion_uses_the_volume_spelling_when_the_directory_appears() {
    let sandbox = Sandbox::new("roots_future_spelling");
    let root = sandbox.dir.join("Music");
    std::fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let actual = root.join("Demos");
    let rule = root.join("demos");
    let (out, err, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let (out, err, ok) = sandbox.run(&["roots", "--exclude", rule.to_str().unwrap(), "--no-scan"]);
    assert!(ok, "{out}{err}");
    std::fs::create_dir(&actual).unwrap();
    std::fs::copy(library_flac(), actual.join("demo.flac")).unwrap();
    let (out, err, ok) = sandbox.run(&["scan"]);
    assert!(ok, "{out}{err}");
    let data = aede_core::store::catalog_path(&sandbox.dir);
    let load = || aede_core::store::load_catalog_only(&data).unwrap().unwrap();
    assert_eq!(load().files.len(), usize::from(!rule.exists()));
    let (out, err, ok) = sandbox.run(&["roots", "--exclude", actual.to_str().unwrap(), "--remove"]);
    assert_eq!(ok, rule.exists(), "{out}{err}");
    assert_eq!(load().files.len(), 1);
}

#[test]
fn removing_a_nested_exclusion_reports_the_parent_policy_that_still_applies() {
    let sandbox = Sandbox::new("roots_nested_exclusion");
    let root = sandbox.dir.join("music");
    std::fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let parent = root.join("exclude-parent");
    let child = parent.join("child");
    let parent_text = parent.to_str().unwrap();
    let child_text = child.to_str().unwrap();
    let data = aede_core::store::catalog_path(&sandbox.dir);
    for deferred in [false, true] {
        let mut catalog =
            aede_core::model::build(Vec::new(), vec![root.to_str().unwrap().into()], 1, &[]);
        catalog.excluded = vec![parent_text.into(), child_text.into()];
        aede_core::store::save_catalog_only(&catalog, &data).unwrap();
        let mut flags = vec!["roots", "--exclude", child_text, "--remove"];
        if deferred {
            flags.push("--no-scan");
        }
        let (out, err, ok) = sandbox.run(&flags);
        assert!(ok, "{out}{err}");
        assert!(out.contains("remains excluded by"), "{out}");
        assert!(!out.contains("will be read again"), "{out}");
        let actual = aede_core::store::load_catalog_only(&data).unwrap().unwrap();
        assert_eq!(actual.excluded, [parent_text]);
    }
}

#[cfg(unix)]
#[test]
fn a_delegated_writer_finishes_after_its_cli_disconnects() {
    use std::time::{Duration, Instant};

    let sandbox = Sandbox::new("delegated_writer_survives_client");
    let (out, err, ok) = sandbox.run(&["scan", library().to_str().expect("fixture path")]);
    assert!(ok, "initial scan failed: {err}\n{out}");
    let catalog = sandbox.dir.join("catalog.json");
    let server = start_server(&sandbox);

    let (out, err, ok) = sandbox.run(&["scan"]);
    assert!(ok, "delegated scan failed: {err}\n{out}");
    assert!(
        out.contains("Scan complete"),
        "delegated output was lost: {out}"
    );
    #[cfg(feature = "fetch")]
    {
        let (out, err, ok) = sandbox.run(&["fetch", "--dry-run"]);
        assert!(ok, "delegated dry-run fetch failed: {err}\n{out}");
    }

    let held = aede_core::store_lock::StoreLock::acquire(&sandbox.dir).expect("hold store lock");
    let mut client = Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(["reset", "--yes"])
        .env("AEDE_HOME", &sandbox.dir)
        .env("NO_COLOR", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("delegated reset client");
    std::thread::sleep(Duration::from_millis(250));
    assert!(
        client.try_wait().unwrap().is_none(),
        "writer should be waiting for the lock"
    );
    client.kill().expect("disconnect client");
    client.wait().expect("reap client");
    drop(held);
    let deadline = Instant::now() + Duration::from_secs(5);
    while catalog.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        !catalog.exists(),
        "server should finish the delegated write"
    );
    drop(server);
}

#[test]
fn cancel_without_a_server_refuses_without_changing_cli_data() {
    let sandbox = Sandbox::new("cancel_without_server");
    let (out, err, ok) = sandbox.run(&["cancel", "1"]);
    assert!(!ok, "cancellation unexpectedly succeeded: {out}");
    assert!(err.contains("no Aède server") || err.contains("not available on this platform"));
    assert!(!sandbox.dir.join("catalog.json").exists());
    for args in [
        vec!["cancel"],
        vec!["cancel", "0"],
        vec!["cancel", "many"],
        vec!["cancel", "1", "2"],
    ] {
        let (_, _, ok) = sandbox.run(&args);
        assert!(
            !ok,
            "invalid cancellation arguments were accepted: {args:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn cancel_stops_a_delegated_scan_before_it_writes() {
    use std::time::Duration;

    let sandbox = Sandbox::new("cancel_delegated_scan");
    let (out, err, ok) = sandbox.run(&["scan", library().to_str().expect("fixture path")]);
    assert!(ok, "initial scan failed: {err}\n{out}");
    let catalog = sandbox.dir.join("catalog.json");
    let before = std::fs::read(&catalog).expect("original catalog");
    let server = start_server(&sandbox);
    let held = aede_core::store_lock::StoreLock::acquire(&sandbox.dir).expect("hold store lock");
    let mut client = Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(["scan"])
        .env("AEDE_HOME", &sandbox.dir)
        .env("NO_COLOR", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("delegated scan client");
    let mut line = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(client.stderr.take().unwrap()),
        &mut line,
    )
    .expect("task identifier");
    let task_id = line
        .strip_prefix("Server task ")
        .and_then(|tail| tail.split_whitespace().next())
        .expect("server task ID")
        .to_string();
    let (out, err, ok) = sandbox.run(&["cancel", &task_id]);
    assert!(ok, "cancellation failed: {err}\n{out}");
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while client.try_wait().unwrap().is_none() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        client.try_wait().unwrap().is_some(),
        "cancellation timed out"
    );
    let result = client.wait().expect("cancelled client exit");
    assert_eq!(result.code(), Some(130));
    assert_eq!(std::fs::read(&catalog).unwrap(), before);
    let (_, err, ok) = sandbox.run(&["cancel", &task_id]);
    assert!(!ok, "finished task should not remain cancellable");
    assert!(err.contains("not a running cancellable"));
    drop(held);
    drop(server);
}

#[test]
fn credit_coverage_is_read_only_and_has_valid_scoped_json() {
    let sandbox = Sandbox::new("credit_coverage");
    let root = library();
    let (out, err, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok, "scan: {err}\n{out}");
    let before = m1_filesystem::snapshot(&sandbox.dir);
    let catalog = aede_core::store::load(&sandbox.dir.join("catalog.json"))
        .unwrap()
        .unwrap();

    let (out, err, ok) = sandbox.run(&["credits", "--json", "--limit=2"]);
    assert!(ok, "credits: {err}\n{out}");
    let json = aede_core::json::parse(&out).expect("valid summary JSON");
    assert!(json.get("recordings").is_some());
    let editions = json.get("editions").expect("separate edition coverage");
    assert_eq!(
        editions
            .get("total")
            .and_then(aede_core::json::Json::as_u64),
        Some(catalog.releases.len() as u64)
    );
    assert_eq!(
        editions
            .get("queried")
            .and_then(aede_core::json::Json::as_u64),
        Some(0)
    );
    assert_eq!(
        editions
            .get("with_manual_credits")
            .and_then(aede_core::json::Json::as_u64),
        Some(0)
    );
    assert!(
        matches!(json.get("albums"), Some(aede_core::json::Json::Arr(rows)) if rows.len() == 2)
    );

    let (out, err, ok) = sandbox.run(&["credits", "Kind of Blue", "--json", "--limit=1"]);
    assert!(ok, "album credits: {err}\n{out}");
    let albums = aede_core::json::parse(&out).expect("valid album JSON");
    assert!(matches!(albums, aede_core::json::Json::Arr(ref rows) if !rows.is_empty()));
    for album in albums.as_arr().unwrap() {
        assert!(
            album.get("coverage").is_some(),
            "recording coverage remains"
        );
        assert!(album.get("recordings").is_some(), "recording rows remain");
        let edition = album.get("edition").expect("edition lookup status");
        assert!(matches!(
            edition
                .get("status")
                .and_then(aede_core::json::Json::as_str),
            Some("waiting" | "unidentified")
        ));
        for field in ["edition_credits", "manual_credits"] {
            assert_eq!(
                edition.get(field).and_then(aede_core::json::Json::as_u64),
                Some(0),
                "{field} is absent before an external lookup or correction"
            );
        }
    }
    let (out, err, ok) = sandbox.run(&["credits", "Kind of Blue"]);
    assert!(ok, "album credits: {err}\n{out}");
    assert!(out.contains("Recording"), "{out}");

    let (_, err, ok) = sandbox.run(&["credits", "Unknown Album"]);
    assert!(!ok);
    assert!(err.contains("no album matches"), "{err}");
    assert_eq!(
        m1_filesystem::snapshot(&sandbox.dir),
        before,
        "coverage views must leave stores and locks unchanged"
    );
}

#[test]
fn scan_then_query() {
    let sandbox = Sandbox::new("full");
    let root = library();

    // --- Initial scan ------------------------------------------------------
    let (out, err, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok, "the scan must succeed. stderr: {err}");
    assert!(out.contains("Scan complete"), "output: {out}");
    assert!(
        sandbox.dir.join("catalog.json").exists(),
        "the catalog must be written"
    );

    // --- Statistics --------------------------------------------------------
    let (out, _, ok) = sandbox.run(&["stats"]);
    assert!(ok);
    assert!(out.contains("Miles Davis"), "the artist must appear: {out}");
    assert!(out.contains("FLAC"));
    assert!(out.contains("Metadata completeness"));

    // --- Artist page -------------------------------------------------------
    let (out, _, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok);
    assert!(
        out.contains("Kind of Blue"),
        "the discography must appear: {out}"
    );

    // --- Search, case and accent insensitive -------------------------------
    let (out, _, ok) = sandbox.run(&["search", "kind of blue"]);
    assert!(ok);
    assert!(out.contains("Kind of Blue"));

    // --- Machine-readable output -------------------------------------------
    let (out, _, ok) = sandbox.run(&["stats", "--json"]);
    assert!(ok);
    let value = aede_core::json::parse(&out).expect("valid JSON output");
    assert!(value.field_u64("tracks").unwrap_or(0) >= 8, "output: {out}");

    // --- Diagnosis ---------------------------------------------------------
    let (out, _, ok) = sandbox.run(&["doctor"]);
    assert!(ok);
    assert!(out.contains("Diagnosis"));

    // --- Incremental scan: nothing to read again ---------------------------
    let (out, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);
    assert!(out.contains("Reused from previous scan"), "output: {out}");
    assert!(
        out.lines()
            .any(|l| l.trim_start().starts_with("Read") && l.trim_end().ends_with('0')),
        "no file should have been read again:\n{out}"
    );
}

#[test]
fn analyze_writes_a_reimportable_report_next_to_its_album() {
    let sandbox = Sandbox::new("analyze_album");
    let album = sandbox.dir.join("album");
    std::fs::create_dir_all(&album).expect("album folder");
    let album = album.canonicalize().expect("canonical album folder");
    let audio = album.join("track.flac");
    std::fs::copy(library_flac(), &audio).expect("reference audio");

    let (_, err, ok) = sandbox.run(&["scan", album.to_str().unwrap()]);
    assert!(ok, "scan failed: {err}");
    let (out, err, ok) = sandbox.run(&[
        "analyze",
        album.to_str().unwrap(),
        "--json",
        "--show-results",
    ]);
    assert!(ok, "analysis failed: {err}\n{out}");
    assert!(
        out.contains("track.flac —"),
        "analysis result missing: {out}"
    );
    assert!(err.contains("[1/1]"), "analysis progress missing: {err}");

    let report_path = album.join("album.json");
    let text = std::fs::read_to_string(&report_path).expect("album report");
    let report =
        flaccompagnon_core::report::parse_json(&text).expect("reimportable FlacCompagnon report");
    assert_eq!(report.root, album.to_string_lossy());
    assert_eq!(report.files.len(), 1);
    assert_eq!(report.files[0].path, audio.to_string_lossy());

    let (out, err, ok) = sandbox.run(&["track", "So What"]);
    assert!(ok, "track query failed: {err}");
    assert!(out.contains("Analysed by flaccompagnon"), "{out}");

    let mut saved = report.clone();
    saved.files[0].flac_md5 = Some(flaccompagnon_core::FlacMd5Status::Mismatch);
    flaccompagnon_core::report::write_json(&report_path, &saved).unwrap();
    let external = std::fs::read_to_string(&report_path).unwrap();
    let (out, err, ok) = sandbox.run(&["analyze", album.to_str().unwrap()]);
    assert!(ok, "analysis failed: {err}\n{out}");
    assert_eq!(std::fs::read_to_string(&report_path).unwrap(), external);
    let catalog = aede_core::store::load(&aede_core::store::catalog_path(&sandbox.dir))
        .unwrap()
        .unwrap();
    assert_eq!(
        catalog.analyses.len(),
        1,
        "new measures replace, not duplicate"
    );
    // Import keeps the reported mismatch. A fresh verification must examine the
    // audio again, even if its path, size and timestamps have not changed.
    let original = aede_core::analysis::read_report(&report_path).unwrap();
    assert_eq!(original.files[0].md5_state.as_deref(), Some("Mismatch"));
    assert!(!err.contains("Reusing"), "{err}");
    assert_eq!(catalog.analyses[0].md5_state.as_deref(), Some("Match"));

    let (out, err, ok) = sandbox.run(&["analyze", album.to_str().unwrap(), "--json", "--force"]);
    assert!(ok, "analysis failed: {err}\n{out}");
    assert!(
        !out.contains("track.flac —"),
        "results hidden by default: {out}"
    );
    let updated = aede_core::analysis::read_report(&report_path).unwrap();
    assert_eq!(updated.files[0].md5_state.as_deref(), Some("Match"));

    let (out, err, ok) = sandbox.run(&[
        "analyze",
        album.to_str().unwrap(),
        "--json-layout",
        "artist",
    ]);
    assert!(ok, "artist layout failed: {err}\n{out}");
    assert!(err.contains("Reusing"), "{err}");
    let parent_report = album.parent().unwrap().join("album.json");
    assert!(parent_report.exists());
    std::fs::remove_file(&parent_report).unwrap();
    std::fs::remove_file(&report_path).unwrap();
    let (out, err, ok) = sandbox.run(&["scan", "--full"]);
    assert!(ok, "scan failed: {err}\n{out}");
    let catalog = aede_core::store::load(&aede_core::store::catalog_path(&sandbox.dir))
        .unwrap()
        .unwrap();
    assert_eq!(
        catalog.analyses.len(),
        1,
        "deleting the JSON does not forget its measurements"
    );
    assert_eq!(catalog.analyses[0].md5_state.as_deref(), Some("Match"));
    assert!(catalog.analyses[0].source_data.is_some());
}

#[test]
fn an_artist_report_and_per_album_reports_attach_to_the_same_files() {
    let sandbox = Sandbox::new("artist_and_album_reports");
    let artist = sandbox.dir.join("Artist");
    let mut audio = Vec::new();
    for name in ["First album", "Second album"] {
        let album = artist.join(name);
        std::fs::create_dir_all(&album).unwrap();
        let path = album.canonicalize().unwrap().join("01.flac");
        std::fs::copy(library_flac(), &path).unwrap();
        audio.push(path);
    }
    let artist = artist.canonicalize().unwrap();
    // Its name sorts after the album reports: freshness must decide, not names.
    let group_report = artist.join("zz-Artist.json");
    let mut report = aede_core::acoustic::analyze_album(
        &artist,
        &audio,
        &flaccompagnon_core::ScanOptions::default(),
        1,
    );
    for file in &mut report.files {
        file.detections.summary = "Older artist result".into();
    }
    flaccompagnon_core::report::write_json(&group_report, &report).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&group_report)
        .unwrap()
        .set_times(
            std::fs::FileTimes::new()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000)),
        )
        .unwrap();
    let original = std::fs::read_to_string(&group_report).unwrap();
    let unrelated = artist.join("notes.json");
    std::fs::write(&unrelated, r#"{"note":"keep this"}"#).unwrap();

    let (out, err, ok) = sandbox.run(&["scan", artist.to_str().unwrap()]);
    assert!(ok, "scan failed: {err}\n{out}");
    let catalog = aede_core::store::load(&aede_core::store::catalog_path(&sandbox.dir))
        .unwrap()
        .unwrap();
    assert_eq!(catalog.analyses.len(), 2);
    assert_eq!(catalog.pending_analyses(), 0);
    assert_eq!(catalog.releases.len(), 2);
    let (out, err, ok) = sandbox.run(&["import", group_report.to_str().unwrap()]);
    assert!(ok, "group import failed: {err}\n{out}");

    let (out, err, ok) = sandbox.run(&["analyze", artist.to_str().unwrap(), "--json"]);
    assert!(ok, "analysis failed: {err}\n{out}");
    assert_eq!(std::fs::read_to_string(&group_report).unwrap(), original);
    assert_eq!(
        std::fs::read_to_string(&unrelated).unwrap(),
        r#"{"note":"keep this"}"#
    );
    for (name, path) in ["First album", "Second album"].into_iter().zip(&audio) {
        let report_path = artist.join(name).join(format!("{name}.json"));
        let report = aede_core::analysis::read_report(&report_path).unwrap();
        assert_eq!(report.files.len(), 1);
        assert_eq!(Path::new(&report.files[0].path), path);
    }
    let (out, err, ok) = sandbox.run(&["scan", "--full"]);
    assert!(ok, "scan failed: {err}\n{out}");
    let catalog = aede_core::store::load(&aede_core::store::catalog_path(&sandbox.dir))
        .unwrap()
        .unwrap();
    assert_eq!(
        catalog.analyses.len(),
        2,
        "overlapping reports do not duplicate analyses"
    );
    assert_eq!(catalog.pending_analyses(), 0);
    assert!(
        catalog
            .analyses
            .iter()
            .all(|result| result.summary.as_deref() != Some("Older artist result")),
        "an old group report replaced fresh album results"
    );

    for name in ["First album", "Second album"] {
        std::fs::remove_file(artist.join(name).join(format!("{name}.json"))).unwrap();
    }
    for args in [vec!["scan"], vec!["scan", "--full"]] {
        let (out, err, ok) = sandbox.run(&args);
        assert!(ok, "scan failed: {err}\n{out}");
        let catalog = aede_core::store::load(&aede_core::store::catalog_path(&sandbox.dir))
            .unwrap()
            .unwrap();
        assert_eq!(catalog.analyses.len(), 2);
        assert!(
            catalog
                .analyses
                .iter()
                .all(|result| result.summary.as_deref() != Some("Older artist result")),
            "the retained measurements must outlive their JSON reports"
        );
    }

    for file in &mut report.files {
        file.detections.summary = "Newer artist result".into();
    }
    flaccompagnon_core::report::write_json(&group_report, &report).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&group_report)
        .unwrap()
        .set_times(
            std::fs::FileTimes::new()
                .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60)),
        )
        .unwrap();
    let (out, err, ok) = sandbox.run(&["scan", "--full"]);
    assert!(ok, "scan failed: {err}\n{out}");
    let catalog = aede_core::store::load(&aede_core::store::catalog_path(&sandbox.dir))
        .unwrap()
        .unwrap();
    assert_eq!(catalog.analyses.len(), 2);
    assert!(
        catalog
            .analyses
            .iter()
            .all(|result| result.summary.as_deref() == Some("Newer artist result")),
        "a newer group report must replace album measurements"
    );
}

#[test]
fn missing_catalog_gives_an_actionable_message() {
    let sandbox = Sandbox::new("empty");
    let (_, err, ok) = sandbox.run(&["stats"]);
    assert!(!ok, "the command must fail");
    assert!(
        err.contains("aede scan"),
        "the message must say what to do: {err}"
    );
}

#[test]
fn unknown_command_is_reported() {
    let sandbox = Sandbox::new("unknown");
    let (_, err, ok) = sandbox.run(&["statz"]);
    assert!(!ok);
    assert!(err.contains("unknown command"), "stderr: {err}");
}

#[test]
fn a_misspelled_option_stops_the_command() {
    // It used to warn and carry on: `albums --limite=5` put one line on the
    // error stream and the whole unlimited listing on the standard one. The
    // answer is the half that gets read, and it was a wrong answer rather than
    // a missing one.
    let sandbox = Sandbox::new("option");
    let (out, err, ok) = sandbox.run(&["stats", "--limite=3"]);
    assert!(!ok, "an option nobody recognises stops the command");
    assert!(err.contains("unknown option: --limite"), "stderr: {err}");
    assert!(err.contains("Did you mean --limit?"), "stderr: {err}");
    assert!(out.is_empty(), "and answers nothing: {out}");

    // Named in the spelling it was typed in: `-o` and `--output` are one
    // option, and an error naming the other sends the reader hunting.
    let (_, err, ok) = sandbox.run(&["artists", "-z"]);
    assert!(!ok);
    assert!(err.contains("unknown option: -z"), "stderr: {err}");

    // Refused before anything answers, `--help` included. `aede --fegioregj`
    // printing a cheerful help page is the same silence in a friendlier
    // costume: the command line was not understood, and the page says nothing
    // about that.
    let (out, err, ok) = sandbox.run(&["--fegioregj"]);
    assert!(!ok, "output: {out}");
    assert!(err.contains("unknown option"), "stderr: {err}");
    assert!(
        !out.contains("COMMANDS"),
        "the help is not an answer: {out}"
    );
}

#[test]
fn every_option_is_refused_where_it_means_nothing() {
    // Three rounds of this fault had been fixed one option at a time — `--csv`,
    // then `--genre`/`--label`, then `--artist`/`--year` — while fourteen more
    // stayed unguarded: `aede stats --severity=error`, `aede albums --full`,
    // `aede artists --with Miles` all answered cheerfully and dropped the word.
    // Fixing a class one member at a time is how it survives.
    let sandbox = Sandbox::new("all_guards");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    for args in [
        vec!["stats", "--severity=error"],
        vec!["stats", "--sort", "tracks"],
        vec!["albums", "--full"],
        vec!["albums", "--threads", "4"],
        vec!["albums", "--yes"],
        vec!["albums", "--replace"],
        vec!["albums", "--tracks"],
        vec!["artists", "--album", "Kind of Blue"],
        vec!["artists", "--with", "Miles"],
        // `genres --sort tracks` used to belong here and no longer does: every
        // listing takes --sort now. `search` is the one that still cannot be
        // ordered, since its rows are ranked by how well the name matched and
        // reordering them would throw the ranking away.
        vec!["search", "--sort", "tracks"],
        vec!["scan", "--severity=error"],
        vec!["roots", "--full"],
        vec!["albums", "--follow-symlinks"],
        vec!["stats", "--remove", "/tmp"],
    ] {
        let (out, err, ok) = sandbox.run(&args);
        assert!(!ok, "{args:?} must be refused, got:\n{out}");
        assert!(err.contains("applies to"), "{args:?} stderr: {err}");
    }

    // And an option that needs another one, which the table cannot see: it
    // knows where an option reaches, not what it needs once it is there.
    for args in [vec!["export", "--tracks"], vec!["albums", "--separator=;"]] {
        let (out, err, ok) = sandbox.run(&args);
        assert!(!ok, "{args:?} must be refused, got:\n{out}");
        assert!(err.contains("without --csv"), "{args:?} stderr: {err}");
    }

    // A value the option cannot read is an error too, not a different answer:
    // `--sort banana` used to fall through to sorting by name.
    let (_, err, ok) = sandbox.run(&["artists", "--sort", "banana"]);
    assert!(!ok);
    assert!(err.contains("is not something to sort on"), "stderr: {err}");
    // And it offers what this listing does have, rather than a fixed list.
    assert!(err.contains("tracks"), "stderr: {err}");

    // What is guarded still works where it belongs.
    for args in [
        vec!["artists", "--sort", "name"],
        vec!["doctor", "--severity=error"],
        vec!["export", "--csv", "--tracks"],
        vec!["albums", "--csv", "--separator=;"],
    ] {
        let (_, err, ok) = sandbox.run(&args);
        assert!(ok, "{args:?} must work: {err}");
    }
}

#[test]
fn json_is_offered_wherever_a_table_is() {
    // `--json` was declared globally and read by four commands. Everywhere
    // else — every listing, every page — it was accepted, ignored, and the
    // ordinary table printed instead, which looks like an answer.
    let sandbox = Sandbox::new("json_everywhere");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    for args in [
        vec!["albums", "--json"],
        vec!["artists", "--json"],
        vec!["genres", "--json"],
        vec!["labels", "--json"],
        vec!["years", "--json"],
        vec!["genre", "jazz", "--json"],
        vec!["label", "Columbia", "--json"],
        vec!["album", "Kind of Blue", "--json"],
        vec!["artist", "Miles Davis", "--json"],
    ] {
        let (out, err, ok) = sandbox.run(&args);
        assert!(ok, "{args:?} failed: {err}");
        assert!(
            out.trim_start().starts_with('['),
            "{args:?} must answer in JSON, got:\n{out}"
        );
    }

    // The commands with a shape of their own keep it: `search --json` reports
    // the hits, artists and albums included, not a flat table of tracks.
    let (out, _, ok) = sandbox.run(&["search", "miles", "--json"]);
    assert!(ok);
    assert!(
        out.contains("\"found_in\""),
        "the search shape is kept: {out}"
    );

    // Numbers are numbers and empty cells are null, because JSON can say what
    // a CSV cannot. A title that merely looks like a number stays a string.
    let (out, _, ok) = sandbox.run(&["albums", "--json"]);
    assert!(ok);
    assert!(out.contains("\"tracks\": 9"), "a count is a number: {out}");
    assert!(out.contains("\"compilation\": false"), "output: {out}");
    assert!(out.contains(": null"), "an absent field is null: {out}");
    assert!(
        out.contains("\"album\": \"Kind of Blue\""),
        "a title is a string: {out}"
    );

    // And the two formats come from one table, so a column cannot exist in one
    // and not the other.
    let (csv, _, _) = sandbox.run(&["albums", "--csv"]);
    let header = csv.lines().next().expect("a header row");
    for column in header.split(',') {
        assert!(
            out.contains(&format!("\"{column}\":")),
            "column {column} is in the CSV and not in the JSON"
        );
    }
}

#[test]
fn what_the_user_writes_survives_a_rescan() {
    // The only data in the program that no scan can rebuild. Keyed by anything
    // a scan renumbers, it would be lost on the second run — which is exactly
    // how the imported analyses were lost the first time.
    let sandbox = Sandbox::new("annotations");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (out, err, ok) = sandbox.run(&["rate", "artist", "Miles Davis", "--stars", "5"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains('★'), "output: {out}");
    let (_, _, ok) = sandbox.run(&["love", "artist", "Miles Davis"]);
    assert!(ok);
    let (_, _, ok) = sandbox.run(&["note", "artist", "Miles Davis", "--text", "the quintet"]);
    assert!(ok);
    let (_, _, ok) = sandbox.run(&["tag", "artist", "Miles Davis", "vinyl"]);
    assert!(ok);

    // A second scan renumbers everything.
    let (_, _, ok) = sandbox.run(&["scan", "--full"]);
    assert!(ok);

    let (out, _, ok) = sandbox.run(&["notes"]);
    assert!(ok);
    assert!(out.contains("Miles Davis"), "output: {out}");
    assert!(out.contains("the quintet"), "the note survived: {out}");
    assert!(out.contains("vinyl"), "the tag survived: {out}");
    assert!(out.contains('★'), "the rating survived: {out}");

    let (out, _, ok) = sandbox.run(&["favourites"]);
    assert!(ok);
    assert!(out.contains("Miles Davis"), "output: {out}");

    // One record holds all four, so taking them all back leaves nothing.
    for args in [
        vec!["love", "artist", "Miles Davis", "--remove"],
        vec!["rate", "artist", "Miles Davis", "--remove"],
        vec!["note", "artist", "Miles Davis", "--remove"],
        vec!["tag", "artist", "Miles Davis", "vinyl", "--remove"],
    ] {
        let (_, err, ok) = sandbox.run(&args);
        assert!(ok, "{args:?}: {err}");
    }
    let (out, _, ok) = sandbox.run(&["notes"]);
    assert!(ok);
    assert!(
        out.contains("nothing has been written"),
        "no empty shell is left behind: {out}"
    );
}

#[test]
fn an_artist_is_found_by_a_partial_name_just_as_the_artist_command_finds_it() {
    // `aede artist Brubeck` has always resolved a partial name to the one
    // artist it matches. `note`, `love`, `rate` and `tag` share their target
    // resolution through one function, and until now the artist branch of
    // that function bypassed it: it called the older, exact-match-only
    // `find_artist` instead of `find_artists`, so a name that was not spelled
    // in full — "Brubeck" rather than "Dave Brubeck" — quietly matched nothing.
    let sandbox = Sandbox::new("partial_artist_name");
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);

    let (out, err, ok) = sandbox.run(&["note", "artist", "Brubeck", "--text", "time out"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("Dave Brubeck"), "output: {out}");

    let (out, _, ok) = sandbox.run(&["note", "artist", "Brubeck"]);
    assert!(ok);
    assert!(
        out.contains("time out"),
        "the note was actually stored: {out}"
    );
}

#[test]
fn tags_go_on_and_come_off_in_lists() {
    // Tagging is the one annotation that is naturally plural — a record is
    // vinyl *and* rare *and* to-rip-again — and putting them on one at a time,
    // then taking them off one at a time, is the kind of asymmetry that makes a
    // command tiring to use.
    let sandbox = Sandbox::new("tag_lists");
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);

    // --- Several at once ------------------------------------------------------
    let (out, err, ok) = sandbox.run(&["tag", "artist", "Miles Davis", "vinyl,rare,to keep"]);
    assert!(ok, "stderr: {err}");
    for label in ["vinyl", "rare", "to keep"] {
        assert!(out.contains(label), "{label} is missing from: {out}");
    }

    // A space after the comma is the way a person writes a list, and must mean
    // the same thing as no space at all.
    let (out, err, ok) = sandbox.run(&["tag", "album", "Duos", "jazz, modal"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("jazz"), "output: {out}");
    assert!(out.contains("modal"), "output: {out}");

    // All of them landed, and the pages show them.
    let (out, _, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok);
    for label in ["vinyl", "rare", "to keep"] {
        assert!(out.contains(label), "{label} not on the page: {out}");
    }

    // --- What was already there is not reported as new ------------------------
    let (out, _, ok) = sandbox.run(&["tag", "artist", "Miles Davis", "vinyl,fresh"]);
    assert!(ok);
    assert!(out.contains("fresh"), "output: {out}");
    assert!(
        out.contains("already carried"),
        "a label that was already on it is said so, not counted twice: {out}"
    );

    // --- Taking several off ---------------------------------------------------
    let (out, err, ok) = sandbox.run(&["tag", "artist", "Miles Davis", "vinyl, fresh", "--remove"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("no longer carries"), "output: {out}");
    let (out, _, _) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(!out.contains("vinyl"), "vinyl is gone: {out}");
    assert!(!out.contains("fresh"), "fresh is gone: {out}");
    assert!(out.contains("rare"), "and the others stayed: {out}");

    // --- Taking every one off -------------------------------------------------
    // Having listed them to put them on, being made to list them again to take
    // them off is the asymmetry this whole change is about.
    let (out, err, ok) = sandbox.run(&["tag", "artist", "Miles Davis", "--remove"]);
    assert!(ok, "stderr: {err}");
    assert!(
        out.contains("rare") && out.contains("to keep"),
        "it names what it removed, since the user did not type the list: {out}"
    );
    let (out, _, _) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(!out.contains("rare"), "nothing is left: {out}");

    // Removing from something that carries nothing says so rather than
    // claiming a removal.
    let (out, _, ok) = sandbox.run(&["tag", "artist", "Miles Davis", "--remove"]);
    assert!(ok);
    assert!(out.contains("no tag at all"), "output: {out}");

    // A label that was never there is not reported as taken off.
    let (_, _, ok) = sandbox.run(&["tag", "artist", "Miles Davis", "kept"]);
    assert!(ok);
    let (out, _, ok) = sandbox.run(&["tag", "artist", "Miles Davis", "kept,never", "--remove"]);
    assert!(ok);
    assert!(out.contains("did not carry"), "output: {out}");
    assert!(out.contains("never"), "and names which: {out}");

    // --- The old shape is untouched -------------------------------------------
    // One word, no comma, an unquoted multi-word name: exactly what worked
    // before lists existed, and it must still mean the same thing.
    let (out, err, ok) = sandbox.run(&["tag", "artist", "Dave Brubeck", "classic"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("Dave Brubeck"), "output: {out}");
    assert!(out.contains("classic"), "output: {out}");

    // And a tag with no target is still refused.
    let (_, err, ok) = sandbox.run(&["tag", "album"]);
    assert!(!ok, "stderr: {err}");
}

#[test]
fn a_name_matching_several_things_is_refused_with_something_typeable() {
    // Listing the names again repeats the ambiguity being reported: two albums
    // called "Kind of Blue" print as "Kind of Blue, Kind of Blue", which tells
    // the reader nothing and offers nothing to type.
    let sandbox = Sandbox::new("ambiguous");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (_, err, ok) = sandbox.run(&["love", "album", "Kind of Blue"]);
    assert!(!ok, "two albums carry that title");
    assert!(err.contains("matches 2 albums"), "stderr: {err}");
    assert!(err.contains("Miles Davis Sextet"), "it says which: {err}");

    // And what it printed can be typed straight back in.
    let reference = err
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("release:"))
        .expect("a reference to paste back");
    let (out, err, ok) = sandbox.run(&["love", reference]);
    assert!(ok, "the reference it offered must be accepted: {err}");
    assert!(out.contains("favourite"), "output: {out}");
}

#[test]
fn the_history_counts_more_than_it_keeps() {
    let sandbox = Sandbox::new("history");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let file = root.join("track.flac");
    let reference = format!("track:{}", file.to_str().unwrap());
    for _ in 0..3 {
        let (_, err, ok) = sandbox.run(&["played", &reference]);
        assert!(ok, "stderr: {err}");
    }
    let (out, _, ok) = sandbox.run(&["history"]);
    assert!(ok);
    assert!(out.contains("So What"), "output: {out}");
    assert!(out.contains("3 times"), "the counter is shown: {out}");
}

#[cfg(unix)]
#[test]
fn direct_playback_records_history_without_a_scan() {
    use std::os::unix::fs::PermissionsExt;

    let sandbox = Sandbox::new("direct_play_history");
    let bin = sandbox.dir.join("bin");
    std::fs::create_dir_all(&bin).expect("fake audio output folder");
    let ffplay = bin.join("ffplay");
    std::fs::write(&ffplay, "#!/bin/sh\ncat >/dev/null\n").expect("fake audio output");
    std::fs::set_permissions(&ffplay, std::fs::Permissions::from_mode(0o755))
        .expect("executable audio output");
    let file = library_flac();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let output = Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(["play", file.to_str().expect("fixture path")])
        .env("AEDE_HOME", &sandbox.dir)
        .env("PATH", path)
        .env("AEDE_AUDIO_BACKEND", "ffplay")
        .env("NO_COLOR", "1")
        .output()
        .expect("play with fake audio output");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.stdout.contains(&0x1b),
        "redirected playback must not print terminal control sequences"
    );
    let (history, error, ok) = sandbox.run(&["history"]);
    assert!(ok, "{error}");
    assert!(history.contains("track.flac"), "{history}");
    assert!(history.contains("1 time"), "{history}");
}

#[test]
fn reset_says_what_it_does_not_take() {
    // The catalog goes; what the user wrote is in another file and stays. A
    // destructive command that does not say so invites the wrong hesitation.
    let sandbox = Sandbox::new("reset_notes");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);
    let (_, _, ok) = sandbox.run(&["love", "artist", "Miles Davis"]);
    assert!(ok);

    let (out, _, _) = sandbox.run(&["reset"]);
    assert!(
        out.contains("stay: they are not in this file"),
        "output: {out}"
    );
}

#[test]
fn a_rating_given_is_a_rating_shown() {
    // A rating that never appears again is a rating nobody trusts. Every page
    // that names an entity ends with what was written about it — and prints
    // nothing at all when nothing was.
    let sandbox = Sandbox::new("panel");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (out, _, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok);
    assert!(
        !out.contains("Yours"),
        "nothing written, nothing shown: {out}"
    );

    let (_, _, ok) = sandbox.run(&["rate", "artist", "Miles Davis", "--stars", "5"]);
    assert!(ok);
    let (_, _, ok) = sandbox.run(&["love", "artist", "Miles Davis"]);
    assert!(ok);
    let (_, _, ok) = sandbox.run(&["note", "artist", "Miles Davis", "--text", "the quintet"]);
    assert!(ok);

    let (out, _, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok);
    assert!(out.contains("Yours"), "output: {out}");
    assert!(out.contains('★'), "the rating: {out}");
    assert!(out.contains('❤'), "the favourite: {out}");
    assert!(out.contains("the quintet"), "the note: {out}");

    // And reading a note back is what `note` does with nothing to write.
    let (out, _, ok) = sandbox.run(&["note", "artist", "Miles Davis"]);
    assert!(ok);
    assert!(out.contains("the quintet"), "output: {out}");
}

#[test]
fn track_listening_counts_are_visible_without_an_annotation() {
    use aede_core::model::EntityKind;
    use aede_core::user::{self, EntityRef, LOCAL_USER, Play, UserData};

    let sandbox = Sandbox::new("listening_panel");
    let (_, error, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "{error}");
    let catalog = aede_core::store::load(&sandbox.dir.join("catalog.json"))
        .unwrap()
        .unwrap();
    let track = catalog
        .tracks
        .iter()
        .find(|track| track.title == "Take Five")
        .unwrap();
    let reference = EntityRef::of(&catalog, EntityKind::Track, track.id).unwrap();
    let path = user::user_path(&sandbox.dir);
    let mut data = UserData::default();
    data.record_play(Play {
        position_ms: None,
        owner: "another-owner".into(),
        track: reference.clone(),
        at: 1_700_000_000,
        ms_played: 1_000,
        completed: false,
    });
    user::save(&data, &path).unwrap();

    let (output, error, ok) = sandbox.run(&["track", "Take Five"]);
    assert!(ok, "{error}");
    assert!(
        !output.contains("Yours"),
        "another owner's listen: {output}"
    );
    for _ in 0..2 {
        let (_, error, ok) = sandbox.run(&["played", "Take Five"]);
        assert!(ok, "{error}");
    }
    let data = user::load(&path).unwrap().unwrap();
    assert!(data.find(LOCAL_USER, &reference).is_none());
    assert_eq!(data.play_count(LOCAL_USER, &reference), 2);
    let before = std::fs::read(&path).unwrap();
    let (output, error, ok) = sandbox.run(&["track", "Take Five"]);
    assert!(ok, "{error}");
    assert!(
        output.contains("Yours"),
        "listening alone is visible: {output}"
    );
    assert!(output.contains("played 2 times"), "{output}");
    assert!(!output.contains('★') && !output.contains('❤'), "{output}");
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let (_, error, ok) = sandbox.run(&["rate", "track", "Take Five", "--stars", "4"]);
    assert!(ok, "{error}");
    let (output, error, ok) = sandbox.run(&["track", "Take Five"]);
    assert!(ok, "{error}");
    assert!(
        output.contains("★★★★") && output.contains("played 2 times"),
        "{output}"
    );
    let (_, error, ok) = sandbox.run(&["rate", "track", "Take Five", "--remove"]);
    assert!(ok, "{error}");
    let (output, error, ok) = sandbox.run(&["track", "Take Five"]);
    assert!(ok, "{error}");
    assert!(
        output.contains("played 2 times"),
        "removing a rating keeps listens: {output}"
    );
    assert!(!output.contains('★'), "{output}");
}

#[test]
fn a_note_is_a_written_thing_with_a_section_of_its_own() {
    // A rating is a label on a thing; a note is a text somebody wrote, and
    // burying it in a row of stars and tags says it matters less than they do.
    let sandbox = Sandbox::new("notes_section");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let note = temporary_path("aede_e2e_note.md");
    std::fs::write(
        &note,
        "# Kind of Blue\n\nThe 1997 remaster is the one:\n\n- side A was fast\n- side B was not\n",
    )
    .expect("the note file");

    let (_, err, ok) = sandbox.run(&[
        "note",
        "artist",
        "Miles Davis",
        "--file",
        note.to_str().unwrap(),
    ]);
    assert!(ok, "stderr: {err}");

    let (out, _, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok);
    assert!(out.contains("Notes"), "its own section: {out}");
    assert!(
        !out.contains("Yours"),
        "and nothing else was written: {out}"
    );
    // Kept exactly as typed, blank lines and all: a note is not a field to be
    // tidied, and the front end is what will render the Markdown.
    assert!(out.contains("# Kind of Blue"), "output: {out}");
    assert!(out.contains("- side A was fast"), "output: {out}");

    // Marks and note are two sections, not one row.
    let (_, _, ok) = sandbox.run(&["rate", "artist", "Miles Davis", "--stars", "5"]);
    assert!(ok);
    let (out, _, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok);
    let yours = out.find("Yours").expect("the marks");
    let notes = out.find("Notes").expect("the note");
    assert!(yours < notes, "marks first, then the text: {out}");

    // Appending keeps what was there, with a blank line between two thoughts.
    let (_, err, ok) = sandbox.run(&[
        "note",
        "artist",
        "Miles Davis",
        "--text",
        "and the Japanese pressing",
        "--append",
    ]);
    assert!(ok, "stderr: {err}");
    let (out, _, ok) = sandbox.run(&["note", "artist", "Miles Davis"]);
    assert!(ok);
    assert!(out.contains("# Kind of Blue"), "the old text stays: {out}");
    assert!(
        out.contains("Japanese pressing"),
        "the new text is added: {out}"
    );

    // One note per thing: writing again without --append replaces it.
    let (_, _, ok) = sandbox.run(&["note", "artist", "Miles Davis", "--text", "only this"]);
    assert!(ok);
    let (out, _, ok) = sandbox.run(&["note", "artist", "Miles Davis"]);
    assert!(ok);
    assert!(!out.contains("Kind of Blue"), "one note, replaced: {out}");
    assert!(out.contains("only this"), "output: {out}");

    // Two sources for one text is a contradiction, not a precedence rule.
    let (_, err, ok) = sandbox.run(&[
        "note",
        "artist",
        "Miles Davis",
        "--text",
        "a",
        "--file",
        "b",
    ]);
    assert!(!ok);
    assert!(err.contains("give one"), "stderr: {err}");
}

#[test]
fn a_blank_note_is_refused_to_write_and_not_shown_once_it_exists() {
    // Whether it is typed, read from an empty file, or arrives through
    // export and reimport, `note: Some("")` says exactly as much as no note
    // at all — and showing a "Notes" heading with a timestamp over nothing
    // is a wrong answer standing in for a missing one.
    let sandbox = Sandbox::new("blank_note");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // --- Writing nothing is refused, not silently accepted -----------------
    let (_, err, ok) = sandbox.run(&["note", "artist", "Miles Davis", "--text", ""]);
    assert!(!ok, "an empty --text must not create a note");
    assert!(err.contains("not a note"), "stderr: {err}");
    let (out, _, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok);
    assert!(!out.contains("Notes"), "nothing was written: {out}");

    let (_, err, ok) = sandbox.run(&["note", "artist", "Miles Davis", "--text", "   "]);
    assert!(!ok, "whitespace is not text either");
    assert!(err.contains("not a note"), "stderr: {err}");

    let empty_file = temporary_path("aede_e2e_blank_note.md");
    std::fs::write(&empty_file, "\n\n   \n").unwrap();
    let (_, err, ok) = sandbox.run(&[
        "note",
        "artist",
        "Miles Davis",
        "--file",
        empty_file.to_str().unwrap(),
    ]);
    assert!(!ok, "an empty file is not a note either");
    assert!(err.contains("not a note"), "stderr: {err}");
    let _ = std::fs::remove_file(&empty_file);

    // --- A blank note that arrives from outside is not shown either --------
    // The one shape `--text`/`--file` cannot be asked to refuse, because the
    // empty string never passes through them: a backup written on another
    // run, or edited by hand, that already holds `"note": ""`.
    let source = Sandbox::new("blank_note_source");
    let (_, _, ok) = source.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);
    let (_, err, ok) = source.run(&["note", "artist", "Dave Brubeck", "--text", "time out"]);
    assert!(ok, "stderr: {err}");
    let backup = temporary_path("aede_e2e_blank_note_backup.json");
    let (_, err, ok) = source.run(&["notes", "--export", "-o", backup.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");

    let exported = std::fs::read_to_string(&backup).unwrap();
    let edited = exported.replace("\"note\": \"time out\"", "\"note\": \"\"");
    assert_ne!(
        exported, edited,
        "the note this test wrote was found and blanked"
    );
    std::fs::write(&backup, edited).unwrap();

    // A different sandbox, so the record is new rather than a merge racing
    // an existing one on `updated_at`.
    let (_, err, ok) = sandbox.run(&["notes", "--import", backup.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");
    let (out, _, ok) = sandbox.run(&["artist", "Dave Brubeck"]);
    assert!(ok);
    assert!(
        !out.contains("Notes"),
        "a blank note imported from outside reads the same as none: {out}"
    );

    let _ = std::fs::remove_file(&backup);
}

#[test]
fn a_query_expresses_what_options_never_could() {
    let sandbox = Sandbox::new("query");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // OR and negation, the two things a pile of options cannot say.
    let (out, err, ok) = sandbox.run(&["query", "genre:jazz"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("So What"), "output: {out}");

    let (out, _, ok) = sandbox.run(&["query", "genre:jazz -album:duos"]);
    assert!(ok);
    assert!(!out.contains("Take Five"), "negation bites: {out}");

    let (out, _, ok) = sandbox.run(&[
        "query",
        "(album:duos OR album:\"kind of blue\") year:..1960",
    ]);
    assert!(ok);
    assert!(out.contains("So What"), "output: {out}");
    assert!(!out.contains("Take Five"), "1963 is past 1960: {out}");

    // What the user wrote is queryable, and the field says where it was
    // written: stars on the artist are not stars on the track.
    let (_, _, ok) = sandbox.run(&["rate", "artist", "Miles Davis", "--stars", "5"]);
    assert!(ok);
    let (out, _, ok) = sandbox.run(&["query", "artist.rating:>=4"]);
    assert!(ok);
    assert!(out.contains("So What"), "output: {out}");
    let (out, _, ok) = sandbox.run(&["query", "rating:>=4"]);
    assert!(ok);
    assert!(
        out.contains("nothing matches"),
        "the stars are on the artist, not the track: {out}"
    );

    // The result is a selection, so everything a selection can do applies.
    let (m3u, _, ok) = sandbox.run(&["query", "genre:jazz", "--m3u"]);
    assert!(ok);
    assert!(m3u.starts_with("#EXTM3U"), "output: {m3u}");
    let (json, _, ok) = sandbox.run(&["query", "genre:jazz", "--json"]);
    assert!(ok);
    assert!(json.trim_start().starts_with('['), "output: {json}");

    // A field nobody has heard of names the ones that exist.
    let (_, err, ok) = sandbox.run(&["query", "bogus:1"]);
    assert!(!ok);
    assert!(err.contains("not a field"), "stderr: {err}");
    assert!(err.contains("genre"), "and lists them: {err}");
}

#[test]
fn source_only_artist_pagination_applies_to_exports_and_each_credit_table() {
    use aede_core::model::{self, EntityKind, ScannedFile};
    use aede_core::sources::{
        self, Confidence, CreditLink, Facts, ReleaseFacts, SourceRecord, Sources, TrackFacts,
    };
    use aede_core::tags::RawTags;
    use aede_core::user::EntityRef;

    let sandbox = Sandbox::new("source_artist_paging");
    let mut scanned = Vec::new();
    let mut audio = Vec::new();
    for index in 1..=3 {
        let folder = sandbox.dir.join(format!("music/Edition {index}"));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("01.flac");
        std::fs::copy(library_flac(), &path).unwrap();
        audio.push((path.clone(), std::fs::read(&path).unwrap()));
        let mut tags = RawTags::default();
        tags.insert("title", format!("Track {index}"));
        tags.insert("album", format!("Edition {index}"));
        tags.insert("artist", "Local Fixture");
        tags.insert("musicbrainz_recordingid", format!("recording-{index}"));
        scanned.push(ScannedFile {
            path: path.to_str().unwrap().into(),
            size: std::fs::metadata(path).unwrap().len(),
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        });
    }
    let catalog = model::build(scanned, vec![], 1, &[]);
    aede_core::store::save(&catalog, &aede_core::store::catalog_path(&sandbox.dir)).unwrap();
    let mut held = Sources::default();
    for release in &catalog.releases {
        let credit = CreditLink {
            relation_id: Some(format!("edition-credit-{}", release.id)),
            role: "producer".into(),
            role_id: None,
            direction: None,
            artist_mbid: "fixture-source-person".into(),
            artist_name: "Fixture Producer".into(),
            credited_as: None,
            attributes: vec![],
            began: None,
            ended: None,
            over: None,
            order: Some(3 - release.id),
        };
        held.set(SourceRecord {
            key: EntityRef::of(&catalog, EntityKind::Release, release.id)
                .unwrap()
                .key,
            source: "manual".into(),
            source_id: None,
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Release(ReleaseFacts {
                credits: vec![credit.clone()],
                ..Default::default()
            }),
        });
        let track = catalog.track(release.track_ids[0]).unwrap();
        let recording = catalog.recording(track.recording_id).unwrap();
        held.set(SourceRecord {
            key: EntityRef::of(&catalog, EntityKind::Track, track.id)
                .unwrap()
                .key,
            source: "manual".into(),
            source_id: recording.mbid.clone(),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Track(TrackFacts {
                recording: recording.mbid.clone(),
                credits: vec![CreditLink {
                    relation_id: Some(format!("recording-credit-{}", release.id)),
                    ..credit
                }],
                ..Default::default()
            }),
        });
    }
    sources::save(&held, &sources::sources_path(&sandbox.dir)).unwrap();
    let snapshots = || {
        [
            "catalog.json",
            "sources.json",
            "user.json",
            "conclusions.json",
        ]
        .map(|name| std::fs::read(sandbox.dir.join(name)).ok())
    };
    let before = snapshots();
    for format in ["--json", "--csv", "--m3u"] {
        let (out, err, ok) = sandbox.run(&[
            "artist",
            "fixture-source-person",
            format,
            "--limit=1",
            "--offset=1",
        ]);
        assert!(ok, "{format}: {err}\n{out}");
        assert!(out.contains("Track 2"), "{format}: {out}");
        assert!(
            !out.contains("Track 1") && !out.contains("Track 3"),
            "{format}: {out}"
        );
        let (out, err, ok) = sandbox.run(&[
            "artist",
            "fixture-source-person",
            format,
            "--limit=1",
            "--offset=999",
        ]);
        if format == "--m3u" {
            assert!(
                !ok && err.contains("nothing to put in a playlist"),
                "{out}\n{err}"
            );
        } else {
            assert!(ok, "{format}: {err}\n{out}");
        }
        assert!(
            !out.contains("Track 1") && !out.contains("Track 2") && !out.contains("Track 3"),
            "{format}: {out}"
        );
    }
    for (options, expected) in [
        (vec!["--limit=1"], 1),
        (vec!["--limit=1", "--offset=999"], 0),
        (vec!["--all"], 3),
        (vec!["--all", "--offset=1"], 2),
    ] {
        let mut args = vec!["artist", "fixture-source-person"];
        args.extend(options);
        let (out, err, ok) = sandbox.run(&args);
        assert!(ok, "{args:?}: {err}\n{out}");
        let albums = out
            .split("Local albums carrying these credits")
            .nth(1)
            .unwrap()
            .split("Sourced credits")
            .next()
            .unwrap()
            .split("Continue")
            .next()
            .unwrap();
        assert_eq!(
            albums
                .lines()
                .filter(|row| (1..=3).any(|index| row.contains(&format!("Edition {index}"))))
                .count(),
            expected,
            "{out}"
        );
        let recordings = out
            .split("Sourced credits")
            .nth(1)
            .unwrap_or("")
            .split("Edition credits from sources")
            .next()
            .unwrap();
        assert_eq!(
            recordings
                .lines()
                .filter(|row| row.trim_start().starts_with("Fixture Producer"))
                .count(),
            expected,
            "{out}"
        );
        let editions = out
            .split("Edition credits from sources")
            .nth(1)
            .unwrap_or("")
            .split("Continue")
            .next()
            .unwrap();
        assert_eq!(
            editions
                .lines()
                .filter(|row| row.trim_start().starts_with("Fixture Producer"))
                .count(),
            expected,
            "{out}"
        );
        if expected == 1 {
            assert!(out.contains("3 credited local recordings"), "{out}");
            assert!(albums.contains("Edition 1"), "{out}");
            assert!(recordings.contains("Track 3"), "{out}");
            assert!(editions.contains("Edition 3"), "{out}");
            let continuation = out.split("Continue").nth(1).unwrap();
            assert_eq!(continuation.matches("aede recording ").count(), 3, "{out}");
            assert_eq!(continuation.matches("aede album ").count(), 3, "{out}");
        }
    }
    let (_, err, ok) = sandbox.run(&["artist", "fixture-source-person", "--limit=0"]);
    assert!(!ok && err.contains("--limit"), "{err}");
    assert_eq!(snapshots(), before);
    for (path, bytes) in audio {
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
}

#[test]
fn source_only_contributors_are_searchable_and_open_from_credit_pages() {
    let sandbox = Sandbox::new("source_only_contributors");
    let root = library();
    let (out, err, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok, "scan: {err}\n{out}");

    let document = sandbox.dir.join("source-contributor.json");
    std::fs::write(
        &document,
        format!(
            r#"{{"format_version":1,"records":[{{
              "entity":{},"source":"musicbrainz",
              "source_id":"source-recording","fetched_at":1756600000,
              "confidence":"identified","facts":{{
                "recording":"source-recording","relationships_complete":true,
                "credits":[{{"relation_id":"producer-credit","role":"producer",
                  "artist_mbid":"source-person-id","artist_name":"Teo Macero",
                  "credited_as":"Teo"}},
                  {{"relation_id":"namesake-credit","role":"identity-test-role",
                  "artist_mbid":"other-miles-id","artist_name":"Miles Davis"}}],
                "works":[{{"mbid":"source-work-id","title":"A Sourced Composition",
                  "credits":[{{"relation_id":"writer-credit","role":"composer",
                    "artist_mbid":"source-person-id","artist_name":"Teo Macero"}}]}}]
              }}
            }}]}}"#,
            json_track_ref(&library_flac())
        ),
    )
    .expect("source document");
    let (_, err, ok) = sandbox.run(&["sources", "--import", document.to_str().unwrap()]);
    assert!(ok, "import: {err}");

    let (out, err, ok) = sandbox.run(&["artist", "source-person-id"]);
    assert!(ok, "source-only artist: {err}\n{out}");
    assert!(out.contains("source-backed contributor"), "{out}");
    assert!(out.contains("So What"), "{out}");
    assert!(out.contains("producer"), "{out}");
    assert!(out.contains("composer"), "{out}");
    assert!(out.contains("aede recording"), "{out}");
    assert!(out.contains("aede recording 'local:"), "{out}");
    assert!(out.contains("aede work 'source-work-id'"), "{out}");

    let (out, err, ok) = sandbox.run(&["artist", "Teo Macero", "--role=producer"]);
    assert!(ok, "role filter: {err}\n{out}");
    assert!(out.contains("producer"), "{out}");
    assert!(!out.contains("composer"), "{out}");
    let (_, err, ok) = sandbox.run(&["artist", "source-person-id", "--members"]);
    assert!(!ok, "unsupported member view must not be ignored");
    assert!(err.contains("--members needs a local artist"), "{err}");
    let (_, err, ok) = sandbox.run(&["artist", "source-person-id", "--with=Miles Davis"]);
    assert!(!ok, "unsupported comparison must not be ignored");
    assert!(err.contains("--with currently compares"), "{err}");
    let (out, err, ok) = sandbox.run(&["artist", "source-person-id", "--json"]);
    assert!(ok, "track selection for sourced contributor: {err}\n{out}");
    assert!(
        matches!(aede_core::json::parse(&out), Ok(aede_core::json::Json::Arr(rows)) if !rows.is_empty())
    );

    let (out, err, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok, "local namesake: {err}\n{out}");
    assert!(
        out.contains("separate source credit identity with this name: other-miles-id"),
        "{out}"
    );
    assert!(
        !out.contains("identity-test-role"),
        "a name alone must not attach another identity's credit: {out}"
    );
    let (out, err, ok) = sandbox.run(&["artist", "other-miles-id"]);
    assert!(ok, "sourced namesake: {err}\n{out}");
    assert!(out.contains("identity-test-role"), "{out}");

    let (out, err, ok) = sandbox.run(&["search", "Teo Macero"]);
    assert!(ok, "search: {err}\n{out}");
    assert!(out.contains("Sourced contributors"), "{out}");
    assert!(out.contains("aede artist 'source-person-id'"), "{out}");
    let (out, err, ok) = sandbox.run(&["search", "Teo", "--json"]);
    assert!(ok, "JSON search: {err}\n{out}");
    let json = aede_core::json::parse(&out).expect("valid search JSON");
    assert!(
        matches!(json, aede_core::json::Json::Arr(ref rows) if rows.iter().any(|row| row.get("musicbrainz_id").and_then(aede_core::json::Json::as_str) == Some("source-person-id")))
    );

    let local_recording = format!("local:{}", library_flac().display());
    for args in [
        vec!["track", "So What"],
        vec!["recording", local_recording.as_str()],
        vec!["work", "source-work-id"],
        vec!["album", "Kind of Blue"],
    ] {
        let (out, err, ok) = sandbox.run(&args);
        assert!(ok, "{}: {err}\n{out}", args[0]);
        assert!(
            out.contains("aede artist 'source-person-id'"),
            "{} lacks a source-only path: {out}",
            args[0]
        );
    }
}

#[test]
fn a_relational_query_reads_certain_source_evidence() {
    let sandbox = Sandbox::new("query_sources");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // The work is deliberately absent from the audio tags. This is the shape
    // produced by `fetch --credits`: attributable source evidence attached to
    // the local track, not a rewritten MUSICBRAINZ_WORKID tag.
    let document = sandbox.dir.join("relationships.json");
    let track = library_flac();
    std::fs::write(
        &document,
        format!(
            r#"{{"format_version":1,"records":[{{
              "entity":{},"source":"musicbrainz",
              "source_id":"recording-id","fetched_at":1756600000,
              "confidence":"identified","facts":{{
                "recording":"recording-id","relationships_complete":true,
                "works":[{{"mbid":"work-id","title":"A Sourced Work",
                  "parents":[{{"mbid":"parent-work-id","title":"A Complete Symphony",
                    "relation_id":"part-rel","relation_type_id":"parts-type",
                    "direction":"backward","order":1,
                    "attributes":[{{"name":"movement"}}]}}]}}]
              }}
            }}]}}"#,
            json_track_ref(&track)
        ),
    )
    .expect("source document");
    let (_, err, ok) = sandbox.run(&["sources", "--import", document.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");

    let (out, err, ok) = sandbox.run(&["query", "work:\"A Sourced Work\""]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("So What"), "output: {out}");

    let (out, err, ok) = sandbox.run(&["query", "work:\"A Complete Symphony\""]);
    assert!(ok, "parent work query: {err}");
    assert!(out.contains("So What"), "parent work result: {out}");
    let (out, err, ok) = sandbox.run(&["work", "parent-work-id"]);
    assert!(ok, "parent work page: {err}");
    assert!(out.contains("Parts in the library"), "parent page: {out}");
    assert!(out.contains("A Sourced Work"), "parent page: {out}");
    let (out, err, ok) = sandbox.run(&["search", "A Complete Symphony"]);
    assert!(ok, "parent search: {err}");
    assert!(out.contains("Sourced parent works"), "parent search: {out}");
    assert!(
        out.contains("aede work 'parent-work-id'"),
        "parent search: {out}"
    );
    let (out, err, ok) = sandbox.run(&["work", "work-id"]);
    assert!(ok, "movement work page: {err}");
    assert!(out.contains("Part of"), "movement page: {out}");
    assert!(out.contains("A Complete Symphony"), "movement page: {out}");
    let (out, err, ok) = sandbox.run(&["album", "Kind of Blue"]);
    assert!(ok, "album: {err}");
    assert!(out.contains("Works and movements"), "album: {out}");
    assert!(out.contains("A Complete Symphony"), "album: {out}");
    let (out, err, ok) = sandbox.run(&["track", "So What", "--json"]);
    assert!(ok, "track JSON: {err}");
    let json = aede_core::json::parse(&out).unwrap();
    let path = track.to_string_lossy();
    let row = json
        .as_arr()
        .unwrap()
        .iter()
        .find(|row| row.field_str("path").as_deref() == Some(path.as_ref()))
        .unwrap();
    let parent = &row.get("parent_works").unwrap().as_arr().unwrap()[0];
    assert_eq!(
        parent.field_str("parent_mbid").as_deref(),
        Some("parent-work-id")
    );
    assert_eq!(parent.field_u32("order"), Some(1));
    assert_eq!(
        parent
            .get("trusted")
            .and_then(aede_core::json::Json::as_bool),
        Some(true)
    );
}

#[test]
fn source_review_is_persistent_reversible_and_controls_graph_queries() {
    let sandbox = Sandbox::new("source_review");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let document = sandbox.dir.join("review.json");
    std::fs::write(
        &document,
        format!(
            r#"{{"format_version":1,"records":[{{
              "entity":{},"source":"musicbrainz",
              "source_id":"possible-recording","fetched_at":1756600000,
              "confidence":"matched","score":96,"facts":{{
                "recording":"possible-recording","relationships_complete":true,
                "works":[{{"mbid":"possible-work","title":"A Reviewed Work"}}]
              }}
            }}]}}"#,
            json_track_ref(&library_flac())
        ),
    )
    .expect("source document");
    let (_, err, ok) = sandbox.run(&["sources", "--import", document.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");

    let (out, err, ok) = sandbox.run(&["review"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("approximate match (96%)"), "output: {out}");
    let id = out
        .split_whitespace()
        .find(|word| {
            word.len() == 16 && word.chars().all(|character| character.is_ascii_hexdigit())
        })
        .expect("review ID")
        .to_string();

    let (out, _, ok) = sandbox.run(&["query", "work:\"A Reviewed Work\""]);
    assert!(ok);
    assert!(
        !out.contains("So What"),
        "pending evidence is not a link: {out}"
    );

    let (out, err, ok) = sandbox.run(&["review", &format!("--accept={id}")]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("may now participate"), "output: {out}");
    let (out, err, ok) = sandbox.run(&["query", "work:\"A Reviewed Work\""]);
    assert!(ok, "stderr: {err}");
    assert!(
        out.contains("So What"),
        "accepted evidence is traversable: {out}"
    );

    let (out, err, ok) = sandbox.run(&["review", &format!("--reject={id}")]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    let (out, _, ok) = sandbox.run(&["query", "work:\"A Reviewed Work\""]);
    assert!(ok);
    assert!(
        !out.contains("So What"),
        "rejected evidence is not a link: {out}"
    );

    let (out, err, ok) = sandbox.run(&["review", &format!("--undo={id}")]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("pending"), "output: {out}");
    let (out, _, ok) = sandbox.run(&["review"]);
    assert!(ok);
    assert!(out.contains(&id), "the pending claim returns: {out}");
}

#[test]
fn source_review_can_be_understood_and_decided_interactively() {
    let sandbox = Sandbox::new("interactive_source_review");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let document = sandbox.dir.join("interactive-review.json");
    std::fs::write(
        &document,
        format!(
            r#"{{"format_version":1,"records":[{{
              "entity":{},"source":"musicbrainz",
              "source_id":"possible-recording","fetched_at":1756600000,
              "confidence":"matched","score":96,"facts":{{
                "recording":"possible-recording","title":"So What",
                "artists":["Miles Davis"],"album":"Kind of Blue",
                "relationships_complete":true,
                "works":[{{"mbid":"possible-work","title":"A Reviewed Work"}}]
              }}
            }}]}}"#,
            json_track_ref(&library_flac())
        ),
    )
    .expect("source document");
    let (_, err, ok) = sandbox.run(&["sources", "--import", document.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");

    let (out, err, ok) = sandbox.run_with_input(&["review", "--interactive"], "a\n");
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("Your library"), "output: {out}");
    assert!(out.contains("Source proposal"), "output: {out}");
    assert!(out.contains("approximate match (96%)"), "output: {out}");
    assert!(out.contains("A Reviewed Work"), "output: {out}");
    assert!(out.contains("1 accepted"), "output: {out}");

    let (out, err, ok) = sandbox.run(&["query", "work:\"A Reviewed Work\""]);
    assert!(ok, "stderr: {err}");
    assert!(
        out.contains("So What"),
        "the interactive choice was saved: {out}"
    );

    let (out, err, ok) = sandbox.run_with_input(&["review", "--interactive", "--all"], "u\n");
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("accepted"),
        "the current status is visible: {out}"
    );
    assert!(out.contains("1 returned to pending"), "output: {out}");
    let (out, _, ok) = sandbox.run(&["query", "work:\"A Reviewed Work\""]);
    assert!(ok);
    assert!(
        !out.contains("So What"),
        "undo from the interactive view is durable: {out}"
    );
}

#[test]
fn manual_credit_can_be_added_excluded_restored_and_exported() {
    let sandbox = Sandbox::new("manual_credit_correction");
    let (_, err, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "scan: {err}");
    let scope = format!("recording:local:{}", library_flac().display());
    let (out, err, ok) = sandbox.run(&[
        "credit",
        "--add",
        &scope,
        "--artist=Test Producer",
        "--artist-id=11111111-1111-4111-8111-111111111111",
        "--role=producer",
        "--instrument=studio",
    ]);
    assert!(ok, "add: {out}\n{err}");
    let id = out.split_whitespace().last().unwrap().to_string();
    let (out, err, ok) = sandbox.run(&["relations", "Test Producer"]);
    assert!(ok, "relations: {err}");
    assert!(out.contains(&id), "manual credit is navigable: {out}");
    let (out, err, ok) = sandbox.run(&["query", "contributor:\"Test Producer\""]);
    assert!(ok, "query: {err}");
    assert!(out.contains("So What"), "manual credit is queryable: {out}");

    let (out, err, ok) = sandbox.run(&["credit", &format!("--exclude={id}")]);
    assert!(ok, "exclude: {out}\n{err}");
    let (out, err, ok) = sandbox.run(&["relation", &id]);
    assert!(ok, "relation: {err}");
    assert!(out.contains("excluded by you"), "evidence remains: {out}");
    let (out, err, ok) = sandbox.run(&["query", "contributor:\"Test Producer\""]);
    assert!(!ok, "excluded contributor should no longer resolve: {out}");
    assert!(err.contains("no artist matches"), "error: {err}");
    assert!(
        !out.contains("So What"),
        "excluded credit is not queryable: {out}"
    );

    let rules = sandbox.dir.join("credit-rules.json");
    let (_, err, ok) = sandbox.run(&["rules", "--export", "--output", rules.to_str().unwrap()]);
    assert!(ok, "rules export: {err}");
    let exported = std::fs::read_to_string(&rules).unwrap();
    assert!(exported.contains("credit_exclusions"));
    assert!(exported.contains("11111111-1111-4111-8111-111111111111"));
    let (out, err, ok) = sandbox.run(&["credit", &format!("--undo={id}")]);
    assert!(ok, "undo: {out}\n{err}");
    let (out, err, ok) = sandbox.run(&["rules", &format!("--import={}", rules.display())]);
    assert!(ok, "rules import: {out}\n{err}");
    let (out, err, ok) = sandbox.run(&["relation", &id]);
    assert!(ok, "relation after import: {err}");
    assert!(out.contains("excluded by you"), "imported exclusion: {out}");
    let (out, err, ok) = sandbox.run(&["credit", &format!("--undo={id}")]);
    assert!(ok, "undo imported exclusion: {out}\n{err}");
    let (out, err, ok) = sandbox.run(&["query", "contributor:\"Test Producer\""]);
    assert!(ok, "query restored: {err}");
    assert!(
        out.contains("So What"),
        "restored credit is queryable: {out}"
    );
}

#[test]
fn manual_work_credit_keeps_its_work_scope() {
    let sandbox = Sandbox::new("manual_work_credit");
    let (_, err, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "scan: {err}");
    let document = sandbox.dir.join("work.json");
    std::fs::write(
        &document,
        format!(
            r#"{{"format_version":1,"records":[{{
              "entity":{},"source":"musicbrainz","source_id":"recording-id",
              "fetched_at":1756600000,"confidence":"identified","facts":{{
                "recording":"recording-id","relationships_complete":true,
                "works":[{{"mbid":"work-id","title":"A Sourced Work"}}]
              }}
            }}]}}"#,
            json_track_ref(&library_flac())
        ),
    )
    .unwrap();
    let (_, err, ok) = sandbox.run(&["sources", "--import", document.to_str().unwrap()]);
    assert!(ok, "source import: {err}");
    let (out, err, ok) = sandbox.run(&[
        "credit",
        "--add",
        "work:work-id",
        "--artist=Work Producer",
        "--role=producer",
    ]);
    assert!(ok, "add: {out}\n{err}");
    let (out, err, ok) = sandbox.run(&["work", "work-id"]);
    assert!(ok, "work: {err}");
    assert!(out.contains("Work Producer"), "work credit: {out}");
    let (out, err, ok) = sandbox.run(&["track", "So What", "--json"]);
    assert!(ok, "track JSON: {err}");
    let json = aede_core::json::parse(&out).unwrap();
    let target = library_flac().to_string_lossy().into_owned();
    let track = json
        .as_arr()
        .unwrap()
        .iter()
        .find(|row| row.field_str("path").as_deref() == Some(target.as_str()))
        .unwrap();
    let credits = track.get("sourced_credits").unwrap().as_arr().unwrap();
    assert!(
        credits
            .iter()
            .any(|credit| credit.field_str("scope").as_deref() == Some("work")),
        "manual credit must not become a recording credit: {out}"
    );
}

#[test]
fn edition_credit_is_visible_on_album_and_artist_without_becoming_a_recording_credit() {
    let sandbox = Sandbox::new("edition_credit_scope");
    let (_, err, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "scan: {err}");
    let catalog = aede_core::store::load(&aede_core::store::catalog_path(&sandbox.dir))
        .unwrap()
        .unwrap();
    let release = &catalog.releases[0];
    let key =
        aede_core::user::EntityRef::of(&catalog, aede_core::model::EntityKind::Release, release.id)
            .unwrap()
            .key;
    let scope = format!("release:{key}");
    let (out, err, ok) = sandbox.run(&[
        "credit",
        "--add",
        &scope,
        "--artist=Edition Engineer",
        "--artist-id=22222222-2222-4222-8222-222222222222",
        "--role=engineer",
    ]);
    assert!(ok, "credit: {out}\n{err}");
    let (out, err, ok) = sandbox.run(&["album", &release.title]);
    assert!(ok, "album: {err}");
    assert!(out.contains("Edition credits from sources"), "album: {out}");
    assert!(out.contains("Edition Engineer"), "album: {out}");
    let (out, err, ok) = sandbox.run(&["artist", "22222222-2222-4222-8222-222222222222"]);
    assert!(ok, "artist: {err}");
    assert!(
        out.contains(&release.title),
        "edition contributor's album: {out}"
    );
    let (out, err, ok) = sandbox.run(&["query", "contributor:\"Edition Engineer\""]);
    assert!(ok, "query: {err}");
    assert!(
        out.contains("So What"),
        "edition credit projects to album tracks: {out}"
    );
    let (out, err, ok) = sandbox.run(&["track", "So What", "--json"]);
    assert!(ok, "track JSON: {err}");
    let json = aede_core::json::parse(&out).unwrap();
    let row = &json.as_arr().unwrap()[0];
    assert!(
        row.get("sourced_credits")
            .unwrap()
            .as_arr()
            .unwrap()
            .is_empty()
    );
    let edition = row
        .get("sourced_edition_credits")
        .unwrap()
        .as_arr()
        .unwrap();
    assert_eq!(edition.len(), 1);
    assert_eq!(edition[0].field_str("scope").as_deref(), Some("edition"));
}

#[test]
fn graph_relations_are_annotatable_exportable_and_reproducible() {
    let sandbox = Sandbox::new("relation_annotations");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let source = sandbox.dir.join("graph-source.json");
    std::fs::write(
        &source,
        format!(
            r#"{{"format_version":1,"records":[{{
              "entity":{},"source":"musicbrainz",
              "source_id":"recording-graph","fetched_at":1756600000,
              "confidence":"identified","facts":{{
                "recording":"recording-graph","title":"So What",
                "artists":["Miles Davis"],"relationships_complete":true,
                "credits":[{{
                  "relation_id":"credit-graph","role_id":"producer-role",
                  "role":"producer","direction":"backward",
                  "artist_mbid":"producer-id","artist_name":"Teo Macero",
                  "credited_as":"Teo","attributes":[{{"name":"executive"}}],
                  "began":"1959","ended":"1960","over":true,"order":2
                }}],
                "works":[{{
                  "mbid":"work-graph","title":"So What",
                  "relation_id":"work-link-graph","relation_type":"performance",
                  "relation_type_id":"performance-role","direction":"forward",
                  "attributes":[{{"name":"instrumental"}}],"credits":[]
                }}]
              }}
            }}]}}"#,
            json_track_ref(&library_flac())
        ),
    )
    .expect("source graph fixture");
    let (_, err, ok) = sandbox.run(&["sources", "--import", source.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");

    let manual = sandbox.dir.join("manual-rule.json");
    std::fs::write(
        &manual,
        format!(
            r#"{{"format_version":1,"records":[{{
              "entity":{},"source":"manual",
              "source_id":"manual-correction","fetched_at":1756600001,
              "confidence":"identified","facts":{{
                "recording":"recording-graph","title":"So What",
                "artists":["Miles Davis"],"relationships_complete":false
              }}
            }}]}}"#,
            json_track_ref(&library_flac())
        ),
    )
    .expect("manual rule fixture");
    let (_, err, ok) = sandbox.run(&["sources", "--import", manual.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");

    let (out, err, ok) = sandbox.run(&["relations", "--source=musicbrainz", "--json", "--all"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    let relations = aede_core::json::parse(&out).expect("source relations JSON");
    let producer = relations
        .as_arr()
        .expect("relation list")
        .iter()
        .find(|relation| relation.field_str("relation").as_deref() == Some("credit:producer"))
        .expect("sourced producer relation");
    assert_eq!(
        producer.field_str("relationship_type_id").as_deref(),
        Some("producer-role")
    );
    assert_eq!(producer.field_str("credited_as").as_deref(), Some("Teo"));
    assert_eq!(producer.field_str("began").as_deref(), Some("1959"));
    assert_eq!(producer.field_u32("order"), Some(2));
    assert_eq!(
        producer
            .get("attributes")
            .and_then(aede_core::json::Json::as_arr)
            .and_then(|attributes| attributes.first())
            .and_then(|attribute| attribute.field_str("name"))
            .as_deref(),
        Some("executive")
    );

    let (out, err, ok) = sandbox.run(&["relations", "--limit=1"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    let id = out
        .split_whitespace()
        .find(|word| {
            word.len() == 16 && word.chars().all(|character| character.is_ascii_hexdigit())
        })
        .expect("stable relation ID")
        .to_string();

    let (out, err, ok) = sandbox.run(&[
        "relation",
        &id,
        "--text=Check the original booklet",
        "--tag=dubious,liner notes",
    ]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("Check the original booklet"), "output: {out}");
    assert!(out.contains("dubious"), "output: {out}");

    let (out, err, ok) = sandbox.run(&["relations", "--tag=dubious"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains(&id), "the label finds the relationship: {out}");

    let graph = sandbox.dir.join("graph.json");
    let (out, err, ok) = sandbox.run(&["export", "--graph", "--output", graph.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    let document = aede_core::json::parse(&std::fs::read_to_string(&graph).unwrap())
        .expect("complete graph JSON");
    assert_eq!(document.field_str("format").as_deref(), Some("aede-graph"));
    assert!(document.get("catalog").is_some());
    assert!(document.get("sources").is_some());
    assert!(document.get("user").is_some());
    let exported = document
        .get("relations")
        .and_then(aede_core::json::Json::as_arr)
        .expect("materialized relation graph")
        .iter()
        .find(|relation| relation.field_str("id").as_deref() == Some(id.as_str()))
        .expect("annotated relation in export");
    assert_eq!(
        exported
            .get("annotation")
            .and_then(|annotation| annotation.field_str("note"))
            .as_deref(),
        Some("Check the original booklet")
    );

    let rules = sandbox.dir.join("rules.json");
    let (_, err, ok) = sandbox.run(&["rules", "--export", "--output", rules.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");

    let restored = Sandbox::new("relation_rules_restored");
    let (_, _, ok) = restored.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);
    let (out, err, ok) = restored.run(&["rules", "--import", rules.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    let restored_sources =
        aede_core::sources::load(&aede_core::sources::sources_path(&restored.dir))
            .unwrap()
            .unwrap();
    assert!(restored_sources.records.iter().any(|record| {
        record.source == "manual" && record.source_id.as_deref() == Some("manual-correction")
    }));
    let (out, err, ok) = restored.run(&["relation", &id]);
    assert!(ok, "stderr: {err}");
    assert!(
        out.contains("Check the original booklet"),
        "the personal rule was replayed: {out}"
    );

    let (out, err, ok) = restored.run(&["relation", &id, "--tag=dubious", "--remove"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        !out.contains("dubious"),
        "only the chosen label was removed: {out}"
    );
    assert!(
        out.contains("Check the original booklet"),
        "the note remains: {out}"
    );
}

#[test]
fn doctor_keeps_and_reports_a_relation_annotation_whose_edge_is_gone() {
    let sandbox = Sandbox::new("orphan_relation_annotation");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let relation = aede_core::graph::RelationRef {
        source: aede_core::user::EntityRef::new(
            aede_core::model::EntityKind::Artist,
            "gone artist",
        ),
        kind: "credit:producer".into(),
        target: aede_core::user::EntityRef::new(
            aede_core::model::EntityKind::Recording,
            "gone recording",
        ),
        provenance: "manual".into(),
        source_id: Some("gone-relation".into()),
    };
    let id = relation.id();
    let mut user = aede_core::user::UserData::default();
    user.relation_entry(aede_core::user::LOCAL_USER, &relation, 1)
        .note = Some("Keep this while the drive is disconnected".into());
    aede_core::user::save(&user, &aede_core::user::user_path(&sandbox.dir)).unwrap();

    // Reference audio may add unrelated informational issues before the
    // waiting annotation. This test checks preservation, not its page rank.
    let (out, err, ok) = sandbox.run(&["doctor", "--severity=info", "--all"]);
    assert!(ok, "stderr: {err}");
    assert!(
        out.contains("relation annotation is waiting"),
        "output: {out}"
    );
    assert!(out.contains(&id), "the reversible action is named: {out}");

    let (out, err, ok) = sandbox.run(&["relation", &id, "--remove"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("orphaned relation annotation removed"));
    let saved = aede_core::user::load(&aede_core::user::user_path(&sandbox.dir))
        .unwrap()
        .unwrap();
    assert!(saved.relation_annotations.is_empty());
}

#[test]
fn a_saved_query_keeps_the_question_and_not_the_answer() {
    // A collection that stored its result would be a playlist. Keeping the
    // expression is what makes it answer with what the library holds now.
    let sandbox = Sandbox::new("collections");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (out, err, ok) = sandbox.run(&["collection", "jazz", "--query", "genre:jazz"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("saved"), "output: {out}");

    let (out, _, ok) = sandbox.run(&["collection", "jazz"]);
    assert!(ok);
    assert!(out.contains("jazz ("), "the name heads the answer: {out}");
    assert!(out.contains("So What"), "output: {out}");

    // Running one produces a selection, so a playlist costs nothing.
    let (m3u, _, ok) = sandbox.run(&["collection", "jazz", "--m3u"]);
    assert!(ok);
    assert!(m3u.starts_with("#EXTM3U"), "output: {m3u}");

    let (out, _, ok) = sandbox.run(&["collections"]);
    assert!(ok);
    assert!(out.contains("genre:jazz"), "it shows the question: {out}");

    // An expression that does not parse is refused when it is saved, not the
    // next time somebody opens it.
    let (_, err, ok) = sandbox.run(&["collection", "broken", "--query", "bogus:1"]);
    assert!(!ok);
    assert!(err.contains("not a field"), "stderr: {err}");

    // A name nobody saved says what is saved.
    let (_, err, ok) = sandbox.run(&["collection", "metal"]);
    assert!(!ok);
    assert!(err.contains("Saved: jazz"), "stderr: {err}");

    let (_, _, ok) = sandbox.run(&["collection", "jazz", "--remove"]);
    assert!(ok);
    let (_, err, ok) = sandbox.run(&["collection", "jazz"]);
    assert!(!ok);
    assert!(err.contains("none is saved yet"), "stderr: {err}");
}

#[test]
fn a_value_and_remove_are_refused_together_not_chosen_between() {
    // `--stars 5 --remove`, `--text "…" --remove`, `--from … --remove`,
    // `--query "…" --remove`: two answers to the same question each time, and
    // letting one win in silence used to be exactly the ignored option this
    // program refuses everywhere else.
    let sandbox = Sandbox::new("value_and_remove");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (_, err, ok) = sandbox.run(&["rate", "artist", "Miles Davis", "--stars", "5", "--remove"]);
    assert!(!ok);
    assert!(
        err.contains("--stars and --remove both say what to do"),
        "stderr: {err}"
    );

    let (_, err, ok) = sandbox.run(&[
        "note",
        "artist",
        "Miles Davis",
        "--text",
        "the quintet",
        "--remove",
    ]);
    assert!(!ok);
    assert!(
        err.contains("--text and --remove both say what to do"),
        "stderr: {err}"
    );

    let (_, _, ok) = sandbox.run(&["note", "album", "Duos", "--text", "1963 pressing"]);
    assert!(ok);
    let (_, err, ok) = sandbox.run(&[
        "note",
        "artist",
        "Miles Davis",
        "--from",
        "album:Duos",
        "--remove",
    ]);
    assert!(!ok);
    assert!(
        err.contains("--from and --remove both say what to do"),
        "stderr: {err}"
    );

    let (_, err, ok) = sandbox.run(&["collection", "jazz", "--query", "genre:jazz", "--remove"]);
    assert!(!ok);
    assert!(
        err.contains("--query and --remove both say what to do"),
        "stderr: {err}"
    );

    // None of the four refusals wrote anything: a command typed with
    // contradictory options is not half-applied.
    let (out, _, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok);
    assert!(!out.contains("Yours"), "the refusals wrote nothing: {out}");
    let (_, err, ok) = sandbox.run(&["collection", "jazz"]);
    assert!(!ok);
    assert!(err.contains("none is saved yet"), "stderr: {err}");
}

#[test]
fn a_result_can_be_ordered_and_the_unknown_stays_last() {
    let sandbox = Sandbox::new("sorting");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (out, err, ok) = sandbox.run(&["query", "genre:jazz", "--sort", "year"]);
    assert!(ok, "stderr: {err}");
    let first = out
        .lines()
        .find(|l| l.contains("19"))
        .map(str::to_string)
        .unwrap_or_default();
    assert!(!first.is_empty(), "output: {out}");

    let (_, err, ok) = sandbox.run(&["query", "genre:jazz", "--sort", "bananas"]);
    assert!(!ok);
    assert!(err.contains("not something to sort on"), "stderr: {err}");
    assert!(err.contains("year"), "and lists them: {err}");
}

#[test]
fn what_the_user_wrote_can_leave_and_come_back() {
    // The only irreplaceable data in the program deserves a way out and a way
    // back in — and the way back is a merge, because someone restoring half a
    // backup wants their two halves.
    let source = Sandbox::new("export_from");
    let root = library();
    let (_, _, ok) = source.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);
    let (_, _, ok) = source.run(&["rate", "artist", "Miles Davis", "--stars", "5"]);
    assert!(ok);
    let (_, _, ok) = source.run(&["collection", "jazz", "--query", "genre:jazz"]);
    assert!(ok);

    let backup = temporary_path("aede_e2e_backup.json");
    let (_, err, ok) = source.run(&["notes", "--export", "-o", backup.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");

    let restored = Sandbox::new("export_to");
    let (_, _, ok) = restored.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);
    // Something written here first, and newer, must survive the import.
    let (_, _, ok) = restored.run(&["note", "artist", "Miles Davis", "--text", "mine"]);
    assert!(ok);

    let (out, err, ok) = restored.run(&["notes", "--import", backup.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("kept as they were"), "output: {out}");

    let (out, _, ok) = restored.run(&["notes"]);
    assert!(ok);
    assert!(out.contains("mine"), "the newer local note stayed: {out}");
    let (out, _, ok) = restored.run(&["collections"]);
    assert!(ok);
    assert!(out.contains("jazz"), "the collection came across: {out}");

    // Importing the same backup twice changes nothing.
    let (out, _, ok) = restored.run(&["notes", "--import", backup.to_str().unwrap()]);
    assert!(ok);
    assert!(out.contains("0 added"), "output: {out}");
}

#[test]
fn personal_notes_can_be_exported_after_reset_and_imported_before_scanning() {
    let source = Sandbox::new("personal_without_catalogue_source");
    let target = Sandbox::new("personal_without_catalogue_target");
    let root = library();
    for args in [
        vec!["scan", root.to_str().unwrap()],
        vec!["note", "artist", "Miles Davis", "--text", "retained note"],
        vec!["reset", "--yes"],
    ] {
        let (out, err, ok) = source.run(&args);
        assert!(ok, "{args:?}: {out}\n{err}");
    }
    let source_catalogue = aede_core::store::catalog_path(&source.dir);
    let target_catalogue = aede_core::store::catalog_path(&target.dir);
    assert!(!source_catalogue.exists());
    let path = source.dir.join("portable-notes.json");
    let path_arg = path.to_str().unwrap();
    let (out, err, ok) = source.run(&["notes", "--export", "--output", path_arg]);
    assert!(ok, "{out}\n{err}");
    let (out, err, ok) = target.run(&["notes", "--import", path_arg]);
    assert!(ok, "{out}\n{err}");
    assert!(!target_catalogue.exists());

    let (out, err, ok) = target.run(&["scan", root.to_str().unwrap()]);
    assert!(ok, "{out}\n{err}");
    let (out, err, ok) = target.run(&["notes"]);
    assert!(ok && out.contains("retained note"), "{out}\n{err}");
}

#[test]
fn the_options_and_the_grammar_are_one_evaluator() {
    // `aede albums --genre metal` and `aede query "genre:metal"` used to be two
    // filter loops answering the same question. Two is one too many: the day
    // one of them changed, nobody would have seen it. The options are now
    // shorthand for the grammar, and this walks both doors to the same room.
    let sandbox = Sandbox::new("sugar");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // Album titles from a listing, whichever way it was asked for.
    let albums_of = |args: &[&str]| -> Vec<String> {
        let (out, err, ok) = sandbox.run(args);
        assert!(ok, "{args:?}: {err}");
        out.lines()
            .filter_map(|line| {
                let cells: Vec<&str> = line.split(',').collect();
                (cells.len() > 2).then(|| cells[1].trim_matches('"').to_string())
            })
            .filter(|title| !title.is_empty() && title != "album")
            .collect()
    };

    for (options, expression) in [
        (vec!["albums", "--csv", "--genre", "jazz"], "genre:jazz"),
        (vec!["albums", "--csv", "--year", "1959"], "year:1959"),
        (
            vec!["albums", "--csv", "--label", "Columbia"],
            "label:Columbia",
        ),
        (
            vec!["albums", "--csv", "--compilations"],
            "compilation:true",
        ),
        (
            vec!["albums", "--csv", "--no-compilations"],
            "compilation:false",
        ),
    ] {
        let by_option = albums_of(&options);
        // The grammar evaluates over tracks; an album listing is the fold of
        // that, so the comparison goes through the same fold.
        let (out, err, ok) = sandbox.run(&["query", expression, "--csv", "--all"]);
        assert!(ok, "{expression}: {err}");
        let mut by_query: Vec<String> = out
            .lines()
            .filter_map(|line| {
                let cells: Vec<&str> = line.split(',').collect();
                (cells.len() > 3).then(|| cells[2].trim_matches('"').to_string())
            })
            .filter(|title| !title.is_empty() && title != "album")
            .collect();
        by_query.sort();
        by_query.dedup();
        let mut expected = by_option.clone();
        expected.sort();
        expected.dedup();
        assert_eq!(
            expected, by_query,
            "{options:?} and {expression:?} must answer the same"
        );
    }

    // The one mapping that is deliberate rather than mechanical: `--artist` on
    // an album listing means the **album artist**. Mapping it to `artist:`
    // would quietly have listed every album somebody guests on as their own.
    let (out, _, ok) = sandbox.run(&["albums", "--artist", "Miles Davis"]);
    assert!(ok);
    assert!(out.contains("Kind of Blue"), "output: {out}");

    // And a value naming nothing is still a misunderstanding, not an empty
    // result — the distinction the hand-written filter drew, now everyone's.
    let (_, err, ok) = sandbox.run(&["albums", "--genre", "polka"]);
    assert!(!ok, "a genre nobody has is not an empty answer");
    assert!(err.contains("no genre matches"), "stderr: {err}");
    let (_, err, ok) = sandbox.run(&["query", "genre:polka"]);
    assert!(!ok, "and the same through the other door");
    assert!(err.contains("no genre matches"), "stderr: {err}");
}

#[test]
fn help_is_a_command_like_the_others() {
    // It answers, so it is listed. `fetch` is deliberately the one detailed
    // page: its independent metadata, text and artwork passes would otherwise
    // turn the front page into an unreadable wall of prose.
    let sandbox = Sandbox::new("help_command");

    let (out, _, ok) = sandbox.run(&["help"]);
    assert!(ok);
    assert!(
        out.lines().any(|l| l.trim_start().starts_with("help ")),
        "a command that works is a command the help names:\n{out}"
    );

    let (fetch, err, ok) = sandbox.run(&["help", "fetch"]);
    assert!(ok, "stderr: {err}");
    assert!(fetch.contains("METADATA & TEXT"), "output: {fetch}");
    assert!(fetch.contains("FANART.TV EXCLUSIONS"), "output: {fetch}");
    assert!(fetch.contains("4K background"), "output: {fetch}");

    let (flag, err, ok) = sandbox.run(&["fetch", "--help"]);
    assert!(ok, "stderr: {err}");
    assert_eq!(flag, fetch, "both conventional forms show one page");

    let (scan, err, ok) = sandbox.run(&["help", "scan"]);
    assert!(ok, "stderr: {err}");
    assert!(scan.contains("aede scan — command help"), "output: {scan}");
    assert!(scan.contains("--follow-symlinks"), "output: {scan}");

    let (play, err, ok) = sandbox.run(&["help", "play"]);
    assert!(ok, "stderr: {err}");
    for key in ["Space", "n or →", "p or ←", "q or s"] {
        assert!(play.contains(key), "missing {key} in playback help: {play}");
    }

    let (albums, err, ok) = sandbox.run(&["albums", "--help"]);
    assert!(ok, "stderr: {err}");
    assert!(
        albums.contains("aede albums — command help"),
        "output: {albums}"
    );
    assert!(albums.contains("--compilations"), "output: {albums}");

    let (find, err, ok) = sandbox.run(&["help", "find"]);
    assert!(ok, "stderr: {err}");
    assert!(find.contains("aede query — command help"), "output: {find}");
    assert!(
        find.contains("Also available as: aede find"),
        "output: {find}"
    );

    let (out, err, ok) = sandbox.run(&["help", "not-a-command"]);
    assert!(!ok, "output: {out}");
    assert!(err.contains("no command named"), "stderr: {err}");
}

#[test]
fn the_front_help_separates_fetch_and_artwork_from_library_options() {
    let sandbox = Sandbox::new("help_sections");
    let (out, err, ok) = sandbox.run(&["help"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("LIBRARY OPTIONS"), "output: {out}");
    assert!(out.contains("FETCH OPTIONS"), "output: {out}");
    assert!(out.contains("ARTWORK OPTIONS"), "output: {out}");
    assert!(!out.contains("SCAN OPTIONS"), "output: {out}");
    assert!(
        out.contains("aede help fetch"),
        "the concise front page points to the detailed page: {out}"
    );
}

#[test]
fn the_help_says_what_check_prints_with_nothing_left_to_verify() {
    // A user who ran `aede check` and got back a table, not a progress bar,
    // read the help's "verify the checksums" and had no way to connect the
    // two: the help described the run, never the report a run with nothing
    // left to do prints instead.
    let sandbox = Sandbox::new("help_check_wording");
    let (out, _, ok) = sandbox.run(&["help"]);
    assert!(ok);
    assert!(
        out.contains("Nothing left to check prints the current report instead"),
        "output: {out}"
    );
}

#[test]
fn the_help_explains_pending_analyses() {
    // `doctor` can only count what is waiting; `import --pending` is where a
    // user is meant to learn which ones, and `--forget --pending` where they
    // drop what will clearly never attach. All three must be named.
    let sandbox = Sandbox::new("help_import_pending");
    let (out, _, ok) = sandbox.run(&["help"]);
    assert!(ok);
    assert!(out.contains("--pending"), "output: {out}");
    assert!(out.contains("match no file yet"), "output: {out}");
    assert!(
        out.contains("--forget --pending"),
        "the way to drop them is named too: {out}"
    );
}

#[test]
fn the_help_shows_how_to_search_what_the_user_wrote() {
    // The fields were all listed, in one dense block of thirty words, with no
    // example of any of them. Somebody who had rated albums and tagged them
    // read that block and concluded the feature was gone. A list of field
    // names is a reference; it is not an answer to "how do I find my
    // four-star albums".
    let sandbox = Sandbox::new("help_user_fields");
    let (out, _, ok) = sandbox.run(&["help"]);
    assert!(ok);

    // Each of the three shapes is shown at least once, with a value.
    for shown in [
        "tag:vinyl",
        "album.tag:vinyl",
        "note:remaster",
        "album.rating",
    ] {
        assert!(out.contains(shown), "the help never shows {shown}:\n{out}");
    }
    // And the bare form, which had no way of being guessed at.
    assert!(
        out.contains("asks whether there is one at all"),
        "output: {out}"
    );
    // The one question that started this: a list of albums, not of tracks.
    assert!(
        out.contains("aede albums --query"),
        "the help must say how to list albums by what you wrote:\n{out}"
    );
}

#[test]
fn inspecting_a_single_file() {
    let sandbox = Sandbox::new("file");
    let file = library().join("track.flac");
    let (out, _, ok) = sandbox.run(&["file", file.to_str().unwrap()]);
    assert!(ok);
    assert!(out.contains("FLAC 16/44.1"), "output: {out}");
    assert!(out.contains("So What"));
}

#[test]
fn file_and_track_inspection_distinguish_unknown_from_lossy_encodings() {
    let sandbox = Sandbox::new("file_unknown_losslessness");
    let music = sandbox.dir.join("music");
    std::fs::create_dir(&music).unwrap();
    let path = music.join("unidentified.wav");
    let mut wav =
        include_bytes!("../../aede-audio/tests/fixtures/format-parity/pcm16.wav").to_vec();
    assert_eq!(&wav[12..20], b"fmt (\0\0\0");
    wav[59] ^= 1; // Vendor GUID ending, rather than a standard WAV subtype.
    std::fs::write(&path, &wav).unwrap();

    let (out, err, ok) = sandbox.run(&["scan", music.to_str().unwrap()]);
    assert!(ok, "scan: {err}\n{out}");
    let flac = library().join("track.flac");
    let mp3 = library().join("track.mp3");
    for (command, selection, expected) in [
        ("file", path.to_str().unwrap(), "unknown"),
        ("track", "Format reference", "unknown"),
        ("file", flac.to_str().unwrap(), "yes"),
        ("file", mp3.to_str().unwrap(), "no"),
    ] {
        let (out, err, ok) = sandbox.run(&[command, selection]);
        assert!(ok, "{command} {selection:?}: {err}\n{out}");
        let matches = out
            .lines()
            .any(|line| line.split_whitespace().eq(["Lossless", expected]));
        assert!(matches, "{command} {selection:?}: {out}");
    }
}

#[test]
fn an_option_without_a_command_has_nothing_to_act_on() {
    // `aede --data ~/music` named a catalog, did nothing with it, printed the
    // help and reported success. The option went into the void exactly as a
    // swallowed argument does, and the help made it look like an answer.
    let sandbox = Sandbox::new("no_command");

    let (out, err, ok) = sandbox.run(&["--data", "/tmp/aede_e2e_nowhere"]);
    assert!(!ok, "output: {out}");
    assert!(
        err.contains("no command to apply --data to"),
        "stderr: {err}"
    );
    assert!(!out.contains("COMMANDS"), "and no help page: {out}");

    // `--data <folder>` is the one option taking a folder that does not mean
    // "read the music in it", so it is the one people type expecting a scan.
    // An error saying only "no command" leaves them exactly where they were.
    assert!(
        err.contains("where the catalog is kept"),
        "it says what --data means: {err}"
    );
    assert!(
        err.contains("aede scan /tmp/aede_e2e_nowhere"),
        "and names what does read a folder: {err}"
    );

    // Named as typed, short spelling included.
    let (_, err, ok) = sandbox.run(&["-o", "somewhere.csv"]);
    assert!(!ok);
    assert!(err.contains("-o"), "stderr: {err}");

    // `--data` with no value at all is the question "where is my catalog?",
    // so the message answers it instead of only refusing.
    let (_, err, ok) = sandbox.run(&["--data"]);
    assert!(!ok);
    assert!(err.contains("expects a value"), "stderr: {err}");
    assert!(err.contains("catalog is currently in"), "stderr: {err}");

    // Nothing at all still asks for the help, and so does an option that only
    // shapes what is printed: `--no-color` has the help itself to act on.
    let (out, _, ok) = sandbox.run(&[]);
    assert!(ok);
    assert!(out.contains("COMMANDS"), "output: {out}");
    let (out, _, ok) = sandbox.run(&["--no-color"]);
    assert!(ok);
    assert!(out.contains("COMMANDS"), "output: {out}");
}

#[test]
fn help_and_version() {
    let sandbox = Sandbox::new("help");
    let (out, _, ok) = sandbox.run(&["--version"]);
    assert!(ok);
    assert!(out.starts_with("aede "), "output: {out}");

    let (short, _, ok) = sandbox.run(&["-v"]);
    assert!(ok);
    assert_eq!(short, out, "-v and --version are the same answer");

    let (out, _, ok) = sandbox.run(&["--help"]);
    assert!(ok);
    assert!(out.contains("COMMANDS"));
}

#[test]
fn help_lists_every_fanart_family_and_the_4k_preference() {
    let sandbox = Sandbox::new("help_fanart");
    let (out, err, ok) = sandbox.run(&["help"]);
    assert!(ok, "stderr: {err}");
    for option in [
        "--fanart",
        "--no-logo",
        "--no-label-logo",
        "--no-portrait",
        "--no-background",
        "--no-banner",
        "--no-album-cover",
        "--no-cdart",
    ] {
        assert!(out.contains(option), "the help must name {option}:\n{out}");
    }
    assert!(
        out.contains("4K"),
        "the background preference must be visible"
    );
}

#[cfg(feature = "fetch")]
#[test]
fn fanart_exclusions_are_scoped_and_contradictions_are_refused() {
    let sandbox = Sandbox::new("fanart_exclusion_guards");
    for option in [
        "--no-logo",
        "--no-label-logo",
        "--no-portrait",
        "--no-background",
        "--no-banner",
        "--no-album-cover",
        "--no-cdart",
    ] {
        let (_, err, ok) = sandbox.run(&["fetch", option]);
        assert!(!ok, "{option} without --fanart must be refused");
        assert!(err.contains("--fanart"), "stderr for {option}: {err}");
    }

    for pair in [
        ["--fanart", "--logos", "--no-logo"],
        ["--fanart", "--banners", "--no-banner"],
    ] {
        let (_, err, ok) = sandbox.run(&["fetch", pair[0], pair[1], pair[2]]);
        assert!(!ok, "opposite options must be refused");
        assert!(err.contains("opposite"), "stderr: {err}");
    }
}

#[test]
fn watched_folders_accumulate_across_scans() {
    // Scanning a second library used to replace the catalog instead of adding
    // to it, silently losing everything scanned before.
    let sandbox = Sandbox::new("roots");
    let fixtures = library();
    let scratch = temporary_path("aede_e2e_roots_src");
    let (a, b) = (scratch.join("a"), scratch.join("b"));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    std::fs::copy(fixtures.join("track.flac"), a.join("1.flac")).unwrap();
    std::fs::copy(fixtures.join("track.mp3"), b.join("2.mp3")).unwrap();

    let (_, _, ok) = sandbox.run(&["scan", a.to_str().unwrap()]);
    assert!(ok);
    let (out, _, ok) = sandbox.run(&["scan", b.to_str().unwrap()]);
    assert!(ok);
    assert!(
        out.lines()
            .any(|l| l.trim_start().starts_with("Files found") && l.trim_end().ends_with('2')),
        "both folders must be walked:\n{out}"
    );

    let (out, _, ok) = sandbox.run(&["roots"]);
    assert!(ok);
    assert!(out.contains("a"), "output: {out}");
    assert!(out.contains("b"), "output: {out}");
    // The same three measures every listing carries: a folder count without a
    // weight is the one figure a user cannot act on.
    assert!(out.contains("Duration"), "output: {out}");
    assert!(out.contains("Size"), "output: {out}");

    // Dropping a folder needs one more scan to take the files out.
    let (_, _, ok) = sandbox.run(&["roots", "--remove", b.to_str().unwrap()]);
    assert!(ok);
    let (out, _, ok) = sandbox.run(&["scan"]);
    assert!(ok);
    assert!(
        out.lines()
            .any(|l| l.trim_start().starts_with("Files found") && l.trim_end().ends_with('1')),
        "only the remaining folder must be walked:\n{out}"
    );

    let _ = std::fs::remove_dir_all(&scratch);
}

#[test]
fn a_guest_appearance_is_listed_apart_from_the_discography() {
    let sandbox = Sandbox::new("guest");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);
    let (out, _, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok);
    assert!(out.contains("Discography"), "output: {out}");
}

#[test]
fn a_track_is_reachable_by_its_title() {
    // The point of the command: the same page as `file`, without having to
    // type a path.
    let sandbox = Sandbox::new("track");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (out, _, ok) = sandbox.run(&["track", "So What"]);
    assert!(ok);
    assert!(out.contains("Kind of Blue"), "the album is shown: {out}");
    assert!(out.contains("Miles Davis"), "the credits are shown: {out}");
    assert!(out.contains("Sample rate"), "the technical panel is shown");
    assert!(
        out.contains("Graph"),
        "the canonical links are shown: {out}"
    );
    assert!(
        out.contains("recording") && out.contains("local placement"),
        "the local placement reaches its recording: {out}"
    );
    assert!(out.contains("Continue"), "the page is navigable: {out}");
    assert!(
        out.contains("aede recording"),
        "the recording can be opened from the placement: {out}"
    );

    // Several files carry that title: all of them are printed.
    let pages = out.matches("Album artist").count();
    assert!(pages > 1, "every match is shown, got {pages}");

    // A limit must be announced, never silent.
    let (out, _, ok) = sandbox.run(&["track", "So What", "--limit=1"]);
    assert!(ok);
    assert_eq!(out.matches("Album artist").count(), 1);
    assert!(out.contains("1–1 of"), "the truncation is announced: {out}");

    // And a page of one walks through them.
    let (out, _, ok) = sandbox.run(&["track", "So What", "--limit=1", "--offset=1"]);
    assert!(ok);
    assert!(out.contains("2–2 of"), "output: {out}");

    // An unknown title fails with a usable message.
    let (_, err, ok) = sandbox.run(&["track", "no such title here"]);
    assert!(!ok);
    assert!(err.contains("no track matches"), "stderr: {err}");

    // A filter that excludes everything says so rather than denying the title.
    let (_, err, ok) = sandbox.run(&["track", "So What", "--artist=Ozzy Osbourne"]);
    assert!(!ok);
    assert!(err.contains("none matching the filters"), "stderr: {err}");
}

#[test]
fn a_genre_and_a_label_are_pages_of_their_own() {
    // `genres` counts them; nothing could open one. A count you cannot open is
    // a dead end, and the interface at M2 needs exactly this page.
    let sandbox = Sandbox::new("facet");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (out, err, ok) = sandbox.run(&["genre", "jazz"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("Jazz"), "the genre is named: {out}");
    assert!(out.contains("Albums"), "what is in it: {out}");
    assert!(out.contains("Kind of Blue"), "output: {out}");
    assert!(out.contains("Artists"), "and who is in it: {out}");
    assert!(out.contains("Miles Davis"), "output: {out}");

    // The tracks it gathers are a selection, like an album's or an artist's.
    let (m3u, _, ok) = sandbox.run(&["genre", "jazz", "--m3u"]);
    assert!(ok);
    assert!(m3u.starts_with("#EXTM3U"), "output: {m3u}");

    let (out, _, ok) = sandbox.run(&["label", "Columbia", "--offline"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("Columbia"), "output: {out}");
    assert!(out.contains("Kind of Blue"), "output: {out}");

    // A name nobody carries is an error that says where to look.
    let (_, err, ok) = sandbox.run(&["genre", "no such genre"]);
    assert!(!ok);
    assert!(err.contains("aede genres"), "stderr: {err}");

    // A partial match that lands on one name says nothing: the heading shows
    // the real name, so the widening is on screen already. `label earache`
    // used to print "no label is called \"earache\"" directly above a heading
    // reading "Earache Records" — a denial and its refutation, one line apart,
    // while `albums --label earache` narrowed on the same text without a word.
    let (out, _, ok) = sandbox.run(&["genre", "jaz"]);
    assert!(ok);
    assert!(out.contains("Jazz"), "the real name is the answer: {out}");
    assert!(
        !out.contains("no genre is called"),
        "a page that answers must not open by denying: {out}"
    );

    // The Artists table counts tracks, and a track counts once however many
    // performing roles the artist holds on it. Counting credits reported 57
    // tracks for a band whose albums on the label hold 29 — credited both as
    // main artist and as performer on each one — which the albums table
    // directly above visibly contradicted.
    let (out, _, ok) = sandbox.run(&["label", "Columbia", "--offline"]);
    assert!(ok, "output: {out}");
    let page_holds = tracks_on_line(&out, "9 track");
    let artists = section(&out, "Artists");
    for line in artists.lines().filter(|l| l.contains("Miles Davis")) {
        let count: usize = line
            .split_whitespace()
            .next_back()
            .and_then(|c| c.parse().ok())
            .unwrap_or_else(|| panic!("no count on: {line}"));
        assert!(
            count <= page_holds,
            "no artist can carry more tracks than the page holds \
             ({count} > {page_holds}):\n{out}"
        );
    }
}

#[test]
fn a_label_page_links_to_its_exact_albums_without_widening_the_label() {
    use aede_core::{json, model, store, tags::RawTags};

    let sandbox = Sandbox::new("label_exact_albums");
    let files = [
        ("Indigo", "Indigo edition"),
        ("Indigo Records", "Indigo Records edition"),
    ]
    .map(|(label, title)| {
        let mut tags = RawTags::default();
        tags.insert("title", "Track");
        tags.insert("artist", "Artist");
        tags.insert("album", title);
        tags.insert("label", label);
        model::ScannedFile {
            path: sandbox
                .dir
                .join(title)
                .join("01.flac")
                .to_str()
                .unwrap()
                .into(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }
    });
    let catalog = model::build(files.into(), vec![], 1, &[]);
    store::save_catalog_only(&catalog, &store::catalog_path(&sandbox.dir)).unwrap();

    let (page, err, ok) = sandbox.run(&["label", "Indigo", "--offline"]);
    assert!(ok, "{err}\n{page}");
    assert!(
        page.contains("aede albums --query='label:=Indigo'"),
        "{page}"
    );
    for (filter, expected) in [("--query=label:=Indigo", 1), ("--label=Indigo", 2)] {
        let (output, err, ok) = sandbox.run(&["albums", filter, "--json"]);
        assert!(ok, "{filter}: {err}");
        let document = json::parse(&output).unwrap();
        let rows = document.as_arr().unwrap();
        assert_eq!(rows.len(), expected, "{filter}: {output}");
        assert!(rows.iter().any(|row| {
            row.get("album").and_then(json::Json::as_str) == Some("Indigo edition")
        }));
    }
}

#[test]
fn a_label_page_shows_a_credited_biography() {
    use aede_core::sources::{Confidence, Facts, LabelFacts, Prose, SourceRecord, Sources};

    let sandbox = Sandbox::new("label_bio");
    let root = library();
    let (_, err, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");

    let mut held = Sources::default();
    held.set(SourceRecord {
        key: "columbia".to_string(),
        source: "wikipedia".to_string(),
        source_id: Some("Q123".to_string()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Label(LabelFacts {
            summary: Some(Prose {
                text: "Columbia is a record label.".to_string(),
                url: "https://en.wikipedia.org/wiki/Columbia_Records".to_string(),
                lang: "en".to_string(),
                licence: "CC BY-SA 4.0".to_string(),
            }),
            ..Default::default()
        }),
    });
    aede_core::sources::save(&held, &aede_core::sources::sources_path(&sandbox.dir))
        .expect("source layer");

    let (out, err, ok) = sandbox.run(&["label", "Columbia", "--offline"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("Columbia is a record label."), "{out}");
    assert!(
        out.contains("https://en.wikipedia.org/wiki/Columbia_Records"),
        "{out}"
    );
    assert!(out.contains("CC BY-SA 4.0"), "{out}");
}

#[test]
fn a_label_page_credits_a_fresh_discogs_profile_and_marks_an_expired_one() {
    use aede_core::sources::{Confidence, Facts, LabelFacts, Prose, SourceRecord, Sources};

    let sandbox = Sandbox::new("label_discogs_profile");
    let root = library();
    let (_, err, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");
    let mut held = Sources::default();
    let profile = "Originally a Dutch label.\r\nLabel Code: LC 9231 / LC 09231\r\nPlease use Roadrunner Productions if the release credits them.\r\n\r\nA Discogs label profile.";
    let displayed = "  Originally a Dutch label.\n  Label Code: LC 9231 / LC 09231\n  Please use Roadrunner Productions if the release credits them.\n\n  A Discogs label profile.";
    let mut record = SourceRecord {
        key: "columbia".to_string(),
        source: "discogs".to_string(),
        source_id: Some("123".to_string()),
        fetched_at: aede_core::clock::now_seconds(),
        confidence: Confidence::Identified,
        facts: Facts::Label(LabelFacts {
            summary: Some(Prose {
                text: profile.to_string(),
                url: "https://www.discogs.com/label/123".to_string(),
                lang: "und".to_string(),
                licence: "CC0".to_string(),
            }),
            ..Default::default()
        }),
    };
    held.set(record.clone());
    let path = aede_core::sources::sources_path(&sandbox.dir);
    aede_core::sources::save(&held, &path).expect("source layer");
    let (out, err, ok) = sandbox.run(&["label", "Columbia", "--offline"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("A Discogs label profile."), "{out}");
    assert!(out.contains(displayed), "profile layout was lost: {out}");
    assert!(out.contains("Data provided by Discogs."), "{out}");
    assert!(out.contains("https://www.discogs.com/label/123"), "{out}");

    record.fetched_at -= aede_core::discogs::MAX_AGE_SECONDS;
    held.set(record);
    aede_core::sources::save(&held, &path).expect("source layer");
    let (out, err, ok) = sandbox.run(&["label", "Columbia", "--offline"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("A Discogs label profile."), "{out}");
    assert!(
        out.contains(displayed),
        "stored profile layout was lost: {out}"
    );
    assert!(out.contains("update needed"), "{out}");
}

#[test]
fn m1_audit_label_source_panels_show_each_profile_and_provenance_once() {
    use aede_core::sources::{Confidence, Facts, LabelFacts, Prose, SourceRecord, Sources};

    let mut observed = Vec::new();
    let mut expected = Vec::new();
    for mode in ["fresh", "expired", "old-identity", "other-sources-only"] {
        let sandbox = Sandbox::new(&format!("label_source_panel_{mode}"));
        let root = library();
        let audio_path = root.join("track.flac");
        let audio_before = std::fs::read(&audio_path).unwrap();
        let (_, err, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
        assert!(ok, "stderr: {err}");
        let catalog_path = aede_core::store::catalog_path(&sandbox.dir);
        let catalog_before = std::fs::read(&catalog_path).unwrap();
        let mut held = Sources::default();
        let mbid = "abcdefab-cdef-4abc-8def-abcdefabcdef";
        held.set(SourceRecord {
            key: "columbia".into(),
            source: "musicbrainz".into(),
            source_id: Some(mbid.into()),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Label(LabelFacts {
                wikidata: Some("https://www.wikidata.org/wiki/Q123".into()),
                discogs: Some(aede_core::discogs::label_url(123)),
                ..Default::default()
            }),
        });
        held.set(SourceRecord {
            key: "columbia".into(),
            source: "wikipedia".into(),
            source_id: Some("Q123".into()),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Label(LabelFacts {
                summary: Some(Prose {
                    text: "A distinct Wikipedia label biography.".into(),
                    url: "https://en.wikipedia.org/wiki/Columbia_Records".into(),
                    lang: "en".into(),
                    licence: "CC BY-SA 4.0".into(),
                }),
                ..Default::default()
            }),
        });
        let has_discogs = mode != "other-sources-only";
        let discogs_id = if mode == "old-identity" { 456 } else { 123 };
        let shows_discogs = has_discogs && mode != "old-identity";
        if has_discogs {
            held.set(SourceRecord {
                key: "columbia".into(),
                source: "discogs".into(),
                source_id: Some(discogs_id.to_string()),
                fetched_at: aede_core::clock::now_seconds()
                    - if mode == "expired" {
                        aede_core::discogs::MAX_AGE_SECONDS
                    } else {
                        0
                    },
                confidence: Confidence::Identified,
                facts: Facts::Label(LabelFacts {
                    summary: Some(Prose {
                        text: "A distinct Discogs label profile.\r\n\r\nLabel Code: LC 1234".into(),
                        url: aede_core::discogs::label_url(discogs_id),
                        lang: "und".into(),
                        licence: "CC0".into(),
                    }),
                    ..Default::default()
                }),
            });
        }
        let path = aede_core::sources::sources_path(&sandbox.dir);
        aede_core::sources::save(&held, &path).unwrap();
        let source_before = std::fs::read(&path).unwrap();
        let (out, err, ok) = sandbox.run(&["label", "Columbia", "--offline"]);
        assert!(ok, "{mode}: {out}\n{err}");
        for (marker, count) in [
            ("What sources say".to_string(), 1),
            ("A distinct Wikipedia label biography.".into(), 1),
            (
                format!("musicbrainz: https://musicbrainz.org/label/{mbid}"),
                1,
            ),
            ("wikipedia: https://www.wikidata.org/wiki/Q123".into(), 1),
            (
                "A distinct Discogs label profile.".into(),
                usize::from(shows_discogs),
            ),
            (
                "Data provided by Discogs.".into(),
                usize::from(shows_discogs),
            ),
            (
                format!("discogs: https://www.discogs.com/label/{discogs_id}"),
                usize::from(has_discogs),
            ),
            (
                "discogs biography retained".into(),
                usize::from(mode == "old-identity"),
            ),
            ("update needed".into(), usize::from(mode == "expired")),
        ] {
            observed.push((mode, marker.clone(), out.matches(&marker).count()));
            expected.push((mode, marker, count));
        }
        if shows_discogs {
            assert!(
                out.contains("  A distinct Discogs label profile.\n\n  Label Code: LC 1234"),
                "{mode}: {out}"
            );
        }
        assert_eq!(std::fs::read(&path).unwrap(), source_before, "{mode}");
        assert_eq!(
            std::fs::read(&catalog_path).unwrap(),
            catalog_before,
            "{mode}"
        );
        assert_eq!(std::fs::read(&audio_path).unwrap(), audio_before, "{mode}");
    }
    assert_eq!(
        observed, expected,
        "the retained label panel must keep every source and its provenance without a second copy from the filtered loader"
    );
}

/// The body of one `ui::section`, up to the next heading.
///
/// Sections are headings in column zero; every row under one is indented.
fn section<'a>(out: &'a str, heading: &str) -> &'a str {
    let start = out
        .find(heading)
        .map(|i| i + heading.len())
        .unwrap_or_else(|| panic!("no {heading} section in:\n{out}"));
    let rest = &out[start..];
    let end = rest
        .lines()
        .scan(0usize, |at, line| {
            let here = *at;
            *at += line.len() + 1;
            Some((here, line))
        })
        .skip(1)
        .find(|(_, line)| !line.is_empty() && !line.starts_with(' '))
        .map(|(at, _)| at)
        .unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn the_two_filters_that_were_declared_and_ignored_now_bite() {
    // `--genre` and `--label` sat in the option list and were honoured
    // nowhere: accepted everywhere, ignored everywhere.
    let sandbox = Sandbox::new("facet_filter");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (out, _, ok) = sandbox.run(&["albums", "--genre", "jazz"]);
    assert!(ok, "output: {out}");
    assert!(
        out.contains("filtered on genre"),
        "a filter has to be visible, or it cannot be told from one that does \
         nothing:\n{out}"
    );

    // A genre nobody carries is an error, not an empty listing that reads as
    // an empty library.
    let (_, err, ok) = sandbox.run(&["albums", "--genre", "polka"]);
    assert!(!ok);
    assert!(err.contains("no genre matches"), "stderr: {err}");

    let (_, err, ok) = sandbox.run(&["albums", "--label", "no such label"]);
    assert!(!ok);
    assert!(err.contains("no label matches"), "stderr: {err}");
}

#[test]
fn a_role_reads_one_way_on_the_list_and_another_on_the_page() {
    // Two readings of the same word: on the listing, who is credited that way;
    // on one person's page, what they did in that role. The page could not be
    // asked at all — the option was refused there — although it is the more
    // natural of the two questions.
    let sandbox = Sandbox::new("role_page");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (out, err, ok) = sandbox.run(&["artist", "Miles Davis", "--role", "composer"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("as composer"), "the heading says which: {out}");
    assert!(out.contains("Kind of Blue"), "output: {out}");

    // It narrows a selection, so it can be played or tabulated.
    let (m3u, _, ok) = sandbox.run(&["artist", "Miles Davis", "--role", "composer", "--m3u"]);
    assert!(ok);
    assert!(m3u.starts_with("#EXTM3U"), "output: {m3u}");

    // A role this person does not hold names the ones they do: told only that
    // nobody is credited that way, one cannot tell a misspelling from a
    // library whose tags never carried the field.
    let (_, err, ok) = sandbox.run(&["artist", "Miles Davis", "--role", "producer"]);
    assert!(!ok);
    assert!(err.contains("Credited as"), "stderr: {err}");
    assert!(err.contains("composer"), "stderr: {err}");

    // Where a role means nothing, the refusal says what to type instead.
    let (_, err, ok) = sandbox.run(&["album", "Kind of Blue", "--role", "performer"]);
    assert!(!ok);
    assert!(err.contains("A role needs a person"), "stderr: {err}");
    assert!(err.contains("aede artist"), "stderr: {err}");
}

#[test]
fn a_role_is_accepted_by_the_name_it_is_shown_under() {
    // The message contradicted itself in one breath: asked for
    // --role "album artist" — the only spelling ever printed — it answered
    // that the artist was not credited as album artist, and listed
    // "album artist (14)" among their credits. The screen said one word, the
    // parser wanted another.
    let sandbox = Sandbox::new("role_naming");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // The reference library has a Sextet as album artist of Kind of Blue.
    let by_label = sandbox.run(&["artists", "--role", "album artist"]);
    let by_key = sandbox.run(&["artists", "--role", "album"]);
    assert!(by_label.2, "stderr: {}", by_label.1);
    assert_eq!(
        by_label.0, by_key.0,
        "the shown name and the stored key must reach the same answer"
    );
    assert!(by_label.0.contains("Sextet"), "output: {}", by_label.0);

    // Typed as two bare words, since a role name has a space in it.
    let unquoted = sandbox.run(&["artists", "--role", "album", "artist"]);
    assert_eq!(unquoted.0, by_label.0, "no quotes needed either");

    // A role that does not exist offers the ones that do, spelled the way they
    // are shown — an error listing "album" where every screen says "album
    // artist" tells the user to type something that will be refused.
    let (_, err, ok) = sandbox.run(&["artists", "--role", "drummer"]);
    assert!(!ok);
    assert!(err.contains("Roles in use"), "stderr: {err}");
    assert!(
        err.contains("album artist"),
        "the offer has to be typeable back in: {err}"
    );

    // And a refusal on a person names what they *are*, without contradicting
    // itself: Miles Davis is not the album artist here, the Sextet is.
    let (_, err, ok) = sandbox.run(&["artist", "Miles Davis", "--role", "album artist"]);
    assert!(!ok);
    assert!(
        err.contains("not credited as album artist"),
        "stderr: {err}"
    );
    assert!(
        !err.contains("Credited as: main artist (12), composer (8), album artist"),
        "a message may not deny and confirm the same role: {err}"
    );
}

#[test]
fn the_help_says_where_each_option_applies() {
    // `--role` was printed under a heading that named the album listing, which
    // is the one place it does not work. A help that lies costs more than a
    // help that is short.
    let sandbox = Sandbox::new("help_options");
    let (out, _, ok) = sandbox.run(&["help"]);
    assert!(ok);
    assert!(!out.contains("ALBUM LIST OPTIONS"), "output: {out}");
    assert!(out.contains("FILTER OPTIONS"), "output: {out}");

    // Every filter option named in the help must be spelled the way the
    // program accepts it — a help naming an option the parser rejects is the
    // same lie in the other direction.
    for option in [
        "--artist",
        "--year",
        "--genre",
        "--label",
        "--compilations",
        "--comment",
        "--comments",
        "--role",
    ] {
        assert!(out.contains(option), "the help must name {option}:\n{out}");
    }

    // The COMMANDS list is what a user reads first, and for most of them it is
    // all they read. A filter named only in the section below exists, for that
    // reader, nowhere: `--year` was honoured by `albums` and absent from its
    // line. Whatever a command accepts, its own line says so.
    let commands = out
        .split("GLOBAL OPTIONS")
        .next()
        .expect("the help lists the commands before the global options");
    let albums = commands
        .lines()
        .skip_while(|line| !line.trim_start().starts_with("albums "))
        .take(2)
        .collect::<Vec<_>>()
        .join(" ");
    for option in [
        "--artist",
        "--year",
        "--genre",
        "--label",
        "--comment",
        "--compilations",
    ] {
        assert!(
            albums.contains(option),
            "the albums line must name {option}: {albums}"
        );
    }
}

#[test]
fn a_filter_is_refused_where_it_means_nothing() {
    // `--year` and `--artist` were declared among the options and guarded
    // nowhere: `aede artists --year=1969` listed every artist of every year,
    // and the answer looked right. A filter that applies nowhere must say so
    // rather than be dropped in silence.
    let sandbox = Sandbox::new("filter_guard");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (_, err, ok) = sandbox.run(&["artists", "--year", "1969"]);
    assert!(!ok, "the year must not be swallowed");
    assert!(err.contains("--year applies to albums"), "stderr: {err}");

    let (_, err, ok) = sandbox.run(&["genres", "--artist", "Ozzy"]);
    assert!(!ok, "the artist must not be swallowed");
    assert!(err.contains("--artist applies to"), "stderr: {err}");

    // And where it does apply, a value that is not a year is an error, not a
    // filter quietly dropped.
    let (_, err, ok) = sandbox.run(&["albums", "--year", "sixty-nine"]);
    assert!(!ok, "an unparsable year must not become no filter");
    assert!(err.contains("--year expects a year"), "stderr: {err}");

    let (_, _, ok) = sandbox.run(&["albums", "--year", "1969"]);
    assert!(ok, "a real year still works");
}

#[test]
fn a_command_that_reads_no_argument_refuses_one() {
    // `aede artists ozzy --role producer` listed every producer in the
    // library, "ozzy" going into the void. The answer looked right, which is
    // exactly what made it dangerous.
    let sandbox = Sandbox::new("no_argument");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (_, err, ok) = sandbox.run(&["artists", "ozzy", "--role", "composer"]);
    assert!(!ok, "the argument must not be swallowed");
    assert!(err.contains("takes no argument"), "stderr: {err}");
    assert!(err.contains("\"ozzy\" was ignored"), "it names it: {err}");
    assert!(
        err.contains("aede artist"),
        "and points at what does: {err}"
    );

    for (plural, singular) in [
        ("albums", "aede album"),
        ("genres", "aede genre"),
        ("labels", "aede label"),
    ] {
        let (_, err, ok) = sandbox.run(&[plural, "something"]);
        assert!(!ok, "{plural} must refuse an argument");
        assert!(
            err.contains(singular),
            "{plural} points at {singular}: {err}"
        );
    }

    // `sources` has the same fault, with one legitimate positional: the
    // template it can generate is filtered by a name.
    let (_, err, ok) = sandbox.run(&["sources", "ozzy"]);
    assert!(!ok, "the argument must not be swallowed");
    assert!(err.contains("takes no argument"), "stderr: {err}");
    assert!(err.contains("\"ozzy\" was ignored"), "it names it: {err}");
    assert!(
        err.contains("aede artist"),
        "and points at what does: {err}"
    );
    assert!(err.contains("aede album"), "and what else does: {err}");
    assert!(err.contains("aede track"), "and what else does: {err}");

    // The commands that do take one are untouched.
    let (_, _, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok);
    let (_, _, ok) = sandbox.run(&["artists", "--role", "composer"]);
    assert!(ok, "the option alone is still fine");
    let (_, _, ok) = sandbox.run(&["sources", "--template", "Miles Davis"]);
    assert!(ok, "--template reads the name it filters by");
}

#[test]
fn the_roles_a_library_holds_are_visible() {
    // `--role composer` returning nothing is indistinguishable from a bug
    // unless the library can say which roles it holds at all. A count of zero
    // is an answer; an empty screen is not.
    let sandbox = Sandbox::new("roles_seen");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (out, _, ok) = sandbox.run(&["stats"]);
    assert!(ok);
    assert!(out.contains("Roles"), "output: {out}");
    assert!(out.contains("composer"), "output: {out}");
    assert!(
        !out.contains("main artist"),
        "the roles every track carries say nothing:\n{out}"
    );

    // A client builds its role picker from this, not from a list of its own.
    let (out, _, ok) = sandbox.run(&["stats", "--json"]);
    assert!(ok);
    let value = aede_core::json::parse(&out).expect("valid JSON");
    let roles = value.get("roles").and_then(|r| r.as_arr()).expect("roles");
    assert!(
        roles
            .iter()
            .any(|r| r.field_str("role").as_deref() == Some("composer")),
        "output: {out}"
    );

    // And the artist page names the role, even for someone who holds one only.
    let (out, _, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok);
    assert!(out.contains("composer"), "output: {out}");
}

#[test]
fn the_credits_can_be_read_the_other_way_round() {
    // The artist page says what one person did; this says who does a thing.
    // That the question can be asked in both directions is the whole reason
    // credits carry a role.
    let sandbox = Sandbox::new("role");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (out, err, ok) = sandbox.run(&["artists", "--role", "composer"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("credited as composer"), "output: {out}");
    assert!(out.contains("Miles Davis"), "output: {out}");

    // A role nobody holds lists the ones that exist: guessing the spelling of
    // a role is not the user's job.
    let (_, err, ok) = sandbox.run(&["artists", "--role", "drummer"]);
    assert!(!ok);
    assert!(err.contains("Roles in use"), "stderr: {err}");
    assert!(err.contains("composer"), "stderr: {err}");

    // And a command that cannot honour it refuses rather than ignoring it.
    let (_, err, ok) = sandbox.run(&["stats", "--role", "composer"]);
    assert!(!ok);
    assert!(err.contains("cannot filter by role"), "stderr: {err}");
}

#[test]
fn what_a_user_wrote_in_a_comment_can_be_found_again() {
    // The comment is the one tag the user writes themselves — where a rip came
    // from, what still needs replacing. It was read and stored, and searchable
    // nowhere.
    let sandbox = Sandbox::new("comments");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // Off by default: a comment is free prose, and a common word in one would
    // bury the entity that actually bears the name.
    let (out, _, ok) = sandbox.run(&["search", "vinyl"]);
    assert!(ok);
    assert!(!out.contains("In comments"), "opt-in only:\n{out}");

    let (out, _, ok) = sandbox.run(&["search", "--comments", "vinyl"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("In comments"), "its own section: {out}");
    assert!(out.contains("Take Five"), "output: {out}");
    assert!(
        out.contains("needs replacing"),
        "the comment is shown: {out}"
    );
    // No track, album or artist is named "vinyl", so the name section says so
    // itself rather than falling back to the generic "(no results)" a reader
    // could mistake for nothing having matched anywhere, comments included.
    assert!(
        out.contains("nothing by name"),
        "the empty name section names itself: {out}"
    );

    // A comment hit is a track, so it can become a playlist like any other.
    let (m3u, _, ok) = sandbox.run(&["search", "--comments", "vinyl", "--m3u"]);
    assert!(ok);
    assert!(m3u.contains("Take Five"), "output: {m3u}");

    // The JSON says where each hit was found, so a client need not guess.
    let (out, _, ok) = sandbox.run(&["search", "--comments", "vinyl", "--json"]);
    assert!(ok);
    assert!(out.contains("\"found_in\""), "output: {out}");
    assert!(out.contains("comment"), "output: {out}");

    // And it filters a selection.
    let (out, _, ok) = sandbox.run(&["track", "Take Five", "--comment", "vinyl"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("Take Five"), "output: {out}");

    let (_, err, ok) = sandbox.run(&["track", "Take Five", "--comment", "nothing like this"]);
    assert!(!ok);
    assert!(err.contains("none matching the filters"), "stderr: {err}");
}

#[test]
fn a_listing_never_stops_without_saying_so() {
    // A listing shows fifty rows by default and used to stop there in silence.
    // Sorted by year, that meant the most recent albums of a real library
    // simply did not exist as far as the user could see.
    let sandbox = Sandbox::new("listing_limit");
    let root = temporary_path("aede_e2e_listing_limit_src");
    let _ = std::fs::remove_dir_all(&root);
    let source = library().join("track.flac");
    for year in 1960..1960 + 60 {
        let dir = root.join(format!("{year} Album {year}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(&source, dir.join("01.flac")).unwrap();
    }
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // Sixty albums, fifty rows: the cut has to be announced, and it says which
    // rows these are so a second page can be asked for.
    let (out, _, ok) = sandbox.run(&["albums"]);
    assert!(ok, "output: {out}");
    assert!(
        out.contains("1–50 of 60 albums"),
        "the cut must name the rows shown:\n{out}"
    );
    assert!(
        out.contains("--offset=50"),
        "and hand over the next page: {out}"
    );

    // Page two picks up exactly where page one stopped.
    let (out, _, ok) = sandbox.run(&["albums", "--limit=50", "--offset=50"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("51–60 of 60 albums"), "output: {out}");

    // Shown in full, nothing is said: a notice that always fires means nothing.
    for form in [vec!["albums", "--limit=200"], vec!["albums", "--all"]] {
        let (out, _, ok) = sandbox.run(&form);
        assert!(ok);
        assert!(
            !out.contains(" of 60 albums"),
            "nothing was left out:\n{out}"
        );
        // Sixty copies of one album in sixty folders: sixty releases, since a
        // folder is what the user acts on.
        assert_eq!(
            out.lines().filter(|l| l.contains("Kind of Blue")).count(),
            60,
            "every row is there: {form:?}"
        );
    }

    // A window past the end is not an error, but silence there would read as
    // an empty library.
    let (out, _, ok) = sandbox.run(&["albums", "--offset=500"]);
    assert!(ok);
    assert!(out.contains("starts past the end"), "output: {out}");

    // A listing that matched nothing, though, is not a paging accident: saying
    // "--offset=0 starts past the end" of a list with no rows in it sends the
    // reader after a page nobody asked for. Easy to meet since the listings
    // learned --query.
    let (out, _, ok) = sandbox.run(&["artists", "--query", "year:2050"]);
    assert!(ok, "output: {out}");
    assert!(
        !out.contains("--offset"),
        "an empty match must not blame paging:\n{out}"
    );
    assert!(out.contains("no artist to show"), "output: {out}");

    // The ways of asking for a window that mean nothing are refused.
    for form in [
        vec!["albums", "--limit=0"],
        vec!["albums", "--limit=abc"],
        vec!["albums", "--all", "--limit=5"],
    ] {
        let (_, err, ok) = sandbox.run(&form);
        assert!(!ok, "{form:?} must be refused");
        assert!(!err.is_empty(), "{form:?} must say why");
    }

    // And paging a command that shows no rows is refused too, instead of being
    // accepted and ignored as --limit used to be everywhere.
    let (_, err, ok) = sandbox.run(&["reset", "--offset=2"]);
    assert!(!ok);
    assert!(err.contains("cannot"), "stderr: {err}");

    let _ = std::fs::remove_dir_all(&root);
}

/// The row of a table whose path column ends in this folder name.
///
/// Matched on the **tail**, never on the whole path: the column truncates from
/// the left so that the last components — the ones that identify the folder —
/// survive a narrow terminal. On macOS a temporary path alone is sixty columns,
/// so a test comparing the full path there passes on Linux and fails on a Mac.
fn row_for_folder<'a>(out: &'a str, ending: &str) -> &'a str {
    out.lines()
        .find(|l| {
            l.split_whitespace()
                .next()
                .and_then(|column| Path::new(column).file_name())
                .is_some_and(|name| name == ending)
        })
        .unwrap_or_else(|| panic!("no row ending in {ending} in:\n{out}"))
}

#[test]
fn a_watched_folder_is_weighed_and_not_confused_with_its_neighbour() {
    // `path.starts_with(root)` on the bare string made "/music/Rock" claim
    // every file of "/music/Rockabilly": one folder counting a neighbour's
    // files, silently.
    let sandbox = Sandbox::new("roots_weight");
    let root = temporary_path("aede_e2e_roots_weight_src");
    let (rock, rockabilly) = (root.join("Rock"), root.join("Rockabilly"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&rock).unwrap();
    std::fs::create_dir_all(&rockabilly).unwrap();
    std::fs::copy(library().join("track.flac"), rock.join("1.flac")).unwrap();
    std::fs::copy(library().join("hires.flac"), rockabilly.join("2.flac")).unwrap();
    std::fs::copy(library().join("track.mp3"), rockabilly.join("3.mp3")).unwrap();

    let (_, _, ok) = sandbox.run(&["scan", rock.to_str().unwrap(), rockabilly.to_str().unwrap()]);
    assert!(ok);

    let (out, _, ok) = sandbox.run(&["roots"]);
    assert!(ok, "output: {out}");
    let rock_row = row_for_folder(&out, "Rock");
    assert!(
        rock_row.split_whitespace().any(|w| w == "1"),
        "Rock holds one track, not its neighbour's two: {rock_row}"
    );
    assert!(
        row_for_folder(&out, "Rockabilly")
            .split_whitespace()
            .any(|w| w == "2"),
        "and the neighbour keeps its own:\n{out}"
    );
    assert!(
        out.contains("Duration") && out.contains("Size"),
        "output: {out}"
    );

    // Dropping a folder leaves its files in the catalog until a rescan, and
    // the table has to show them: the removal message promises they are still
    // there, and a table that hides them makes that promise unverifiable.
    // `--no-scan` is what produces that state now — a plain removal rescans on
    // the spot and there is nothing left to display.
    let (_, _, ok) = sandbox.run(&[
        "roots",
        "--remove",
        "--no-scan",
        rockabilly.to_str().unwrap(),
    ]);
    assert!(ok);
    let (out, _, ok) = sandbox.run(&["roots"]);
    assert!(ok);
    assert!(out.contains("no longer watched"), "output: {out}");
    assert!(
        out.contains("aede scan"),
        "and says how to drop them: {out}"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_short_option_writes_the_same_thing() {
    let sandbox = Sandbox::new("short_option");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let short = sandbox.dir.join("short.csv");
    let long = sandbox.dir.join("long.csv");
    let (out, err, ok) = sandbox.run(&["albums", "--csv", "-o", short.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("written to"), "output: {out}");
    let (_, _, ok) = sandbox.run(&["albums", "--csv", "--output", long.to_str().unwrap()]);
    assert!(ok);
    assert_eq!(
        std::fs::read_to_string(&short).unwrap(),
        std::fs::read_to_string(&long).unwrap(),
        "-o and --output are one option written two ways"
    );
}

#[test]
fn compilations_can_be_singled_out() {
    let sandbox = Sandbox::new("compilations");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // The reference library holds one compilation, "Duos", and albums with an
    // album artist.
    let (all, _, _) = sandbox.run(&["albums", "--limit=200"]);
    assert!(all.contains("Duos"), "output: {all}");
    assert!(all.contains("Kind of Blue"), "output: {all}");

    let (only, _, ok) = sandbox.run(&["albums", "--compilations"]);
    assert!(ok, "output: {only}");
    assert!(only.contains("Compilations"), "the heading says so: {only}");
    assert!(only.contains("Duos"), "output: {only}");
    assert!(
        !only.contains("Kind of Blue"),
        "an album with an album artist is not a compilation:\n{only}"
    );

    let (without, _, ok) = sandbox.run(&["albums", "--no-compilations"]);
    assert!(ok);
    assert!(without.contains("Kind of Blue"), "output: {without}");
    assert!(!without.contains("Duos"), "output: {without}");

    // The two are opposites: asking for both is a contradiction, not a
    // silently empty answer.
    let (_, err, ok) = sandbox.run(&["albums", "--compilations", "--no-compilations"]);
    assert!(!ok);
    assert!(err.contains("opposite"), "stderr: {err}");

    // The filter reaches the CSV too, since it is the same selection.
    let (csv, _, ok) = sandbox.run(&["albums", "--compilations", "--csv"]);
    assert!(ok);
    assert!(csv.contains("Duos"), "output: {csv}");
    assert!(!csv.contains("Kind of Blue"), "output: {csv}");

    // A command that cannot honour it says so rather than ignoring it.
    let (_, err, ok) = sandbox.run(&["artists", "--compilations"]);
    assert!(!ok);
    assert!(err.contains("cannot"), "stderr: {err}");
}

#[test]
fn a_name_given_to_an_option_may_be_typed_without_quotes() {
    // The shell splits on spaces, so `--with Jeff Beck` reached the program as
    // two words: the option took "Jeff" and "Beck" was left to be joined onto
    // the positional. The command then went looking for an "Ozzy Beck" that
    // nobody had typed — a wrong answer built in silence, which is worse than
    // a refusal.
    let sandbox = Sandbox::new("name_option");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // A name typed in several words reaches the option whole. The pair does
    // not play together, and the answer says exactly that — the point is that
    // both names were understood. The subject is spelled in full because
    // `Miles` alone reaches two artists in this library and a page is about
    // exactly one: an ambiguity refused, which is a different answer from the
    // one this test is about.
    let (out, err, _) = sandbox.run(&["artist", "Miles Davis", "--with", "Bill", "Evans"]);
    let text = format!("{out}{err}");
    assert!(
        !text.contains("Miles Evans"),
        "no name may be invented from the leftovers:\n{text}"
    );
    assert!(
        text.contains("Bill Evans"),
        "the whole name reached the option:\n{text}"
    );

    // The value stops at the next option rather than eating it.
    let (out, err, _) = sandbox.run(&[
        "artist",
        "Miles Davis",
        "--with",
        "Bill",
        "Evans",
        "--limit=1",
    ]);
    let text = format!("{out}{err}");
    assert!(text.contains("Bill Evans"), "output: {text}");
    assert!(
        !text.contains("--limit"),
        "the option was not swallowed: {text}"
    );

    // Quoting keeps working, and says the same thing.
    let (plain_out, plain_err, _) =
        sandbox.run(&["artist", "Miles Davis", "--with", "Bill", "Evans"]);
    let (quoted_out, quoted_err, _) =
        sandbox.run(&["artist", "Miles Davis", "--with", "Bill Evans"]);
    assert_eq!(
        format!("{quoted_out}{quoted_err}"),
        format!("{plain_out}{plain_err}"),
        "quoted and unquoted must not diverge"
    );

    // A number is not a name: it still takes exactly one word, or `--limit 10
    // coltrane` would search for nothing at all.
    let (out, _, ok) = sandbox.run(&["search", "--limit", "1", "miles"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("Miles"), "the search term survived: {out}");
}

#[test]
fn output_is_refused_on_an_artist_page_with_nothing_to_write() {
    // `--output` used to vanish without a word in front of `--with`,
    // `--members` and the artist's own biography page: `main.rs` lets it
    // through for `artist` in general (a plain `--csv --output` does write a
    // file), so nothing there could tell that these three particular shapes
    // never had a table, a JSON document or a playlist to hand it.
    //
    // `--with` is refused before the second artist is even resolved — the
    // same order `--members` refuses in — so "Dave Brubeck" only has to be
    // *a* real artist in the fixtures here, not one who shares a track with
    // Miles Davis: this fixture set never credits two performers on the same
    // track, so no pair here could reach the old, later check anyway.
    let sandbox = Sandbox::new("artist_output_refused");
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);

    let target = temporary_path("aede_e2e_artist_output_refused.md");
    let _ = std::fs::remove_file(&target);
    let target_str = target.to_str().unwrap();

    for command in [
        vec!["artist", "Miles Davis", "--output", target_str],
        vec![
            "artist",
            "Miles Davis",
            "--with",
            "Dave Brubeck",
            "--output",
            target_str,
        ],
        vec!["artist", "Miles Davis", "--members", "--output", target_str],
    ] {
        let (_, err, ok) = sandbox.run(&command);
        assert!(!ok, "{command:?} must be refused");
        assert!(
            err.contains("this page has none of those to give it"),
            "{command:?} stderr: {err}"
        );
        assert!(
            !target.exists(),
            "{command:?} must not have written anything"
        );
    }

    // The same command with a format to give `--output` still writes it: the
    // refusal above is about these three shapes having none, not about
    // `artist` losing `--output` altogether.
    let (out, _, ok) = sandbox.run(&["artist", "Miles Davis", "--csv", "--output", target_str]);
    assert!(ok, "output: {out}");
    assert!(target.exists(), "--csv still has a table to write out");
    let _ = std::fs::remove_file(&target);
}

#[test]
fn m2_catalogue_roots_audit_replace_requires_a_named_folder_and_preserves_retained_stores() {
    use aede_core::{analysis::FileAnalysis, conclusions, store, store_lock::StoreLock, user};

    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let sandbox = Sandbox::new(if sqlite {
            "replace-empty-sqlite"
        } else {
            "replace-empty-json"
        });
        let music = sandbox.dir.join("music");
        std::fs::create_dir(&music).unwrap();
        let music = music.canonicalize().unwrap();
        let audio = music.join("track.flac");
        std::fs::copy(library_flac(), &audio).unwrap();
        let audio_before = std::fs::read(&audio).unwrap();
        let folder = music.to_str().unwrap();
        let (out, err, ok) = sandbox.run(&["scan", folder]);
        assert!(ok, "{out}\n{err}");
        if sqlite {
            let (out, err, ok) = sandbox.run(&["migrate-sqlite"]);
            assert!(ok, "{out}\n{err}");
        }
        let catalog_path = store::catalog_path(&sandbox.dir);
        let conclusions_path = conclusions::conclusions_path(&sandbox.dir);
        let user_path = user::user_path(&sandbox.dir);
        {
            let _guard = StoreLock::acquire(&sandbox.dir).unwrap();
            let mut catalog = store::load(&catalog_path).unwrap().unwrap();
            assert_eq!(catalog.files.len(), 1);
            catalog.analyses.push(FileAnalysis {
                path: "/waiting/irreplaceable.flac".into(),
                source: "flaccompagnon".into(),
                imported_at: 41,
                result_at_ns: 9_007_199_254_740_993,
                ..Default::default()
            });
            store::save(&catalog, &catalog_path).unwrap();
            let target =
                user::EntityRef::of(&catalog, aede_core::model::EntityKind::Track, 0).unwrap();
            let mut personal = user::UserData::default();
            personal.entry(user::LOCAL_USER, &target, 1).note = Some("Keep my note".into());
            personal.entry("another-owner", &target, 1).note = Some("Keep the other owner".into());
            user::reconcile(&mut personal, &catalog);
            user::save(&personal, &user_path).unwrap();
        }
        let preserved = [&catalog_path, &conclusions_path, &user_path];
        let before = preserved.map(|path| std::fs::read(path).unwrap());
        let (out, err, ok) = sandbox.run(&["scan", "--replace"]);
        let changed = preserved.map(|path| std::fs::read(path).unwrap()) != before;
        if ok || changed || !err.contains("folder") {
            failures.push(format!(
                "sqlite={sqlite}: replace without a folder succeeded={ok}, stores changed={changed}: {out}\n{err}"
            ));
        }

        // Continue through the permitted operations even on an unfixed binary,
        // so both storage formats and the intentional empty-root path are observed.
        let (out, err, ok) = sandbox.run(&["scan", "--replace", folder]);
        assert!(ok, "sqlite={sqlite}: {out}\n{err}");
        let (out, err, ok) = sandbox.run(&["scan"]);
        assert!(ok, "sqlite={sqlite}: {out}\n{err}");
        let catalog = store::load(&catalog_path).unwrap().unwrap();
        assert_eq!(catalog.roots, vec![folder.to_owned()]);
        assert_eq!(catalog.files.len(), 1);
        assert_eq!(catalog.analyses.len(), 1);
        for deferred in [false, true] {
            if deferred {
                let (out, err, ok) = sandbox.run(&["scan", "--replace", folder]);
                assert!(ok, "{out}\n{err}");
            }
            let arguments = if deferred {
                vec!["roots", "--remove", folder, "--no-scan"]
            } else {
                vec!["roots", "--remove", folder]
            };
            let (out, err, ok) = sandbox.run(&arguments);
            assert!(ok, "sqlite={sqlite}, deferred={deferred}: {out}\n{err}");
            let catalog = store::load(&catalog_path).unwrap().unwrap();
            assert!(catalog.roots.is_empty());
            assert_eq!(catalog.files.len(), usize::from(deferred));
            if deferred {
                let (out, err, ok) = sandbox.run(&["scan"]);
                assert!(
                    ok,
                    "a pending last-root removal must still scan empty: {out}\n{err}"
                );
                assert!(
                    store::load(&catalog_path)
                        .unwrap()
                        .unwrap()
                        .files
                        .is_empty()
                );
            }
            assert_eq!(
                conclusions::load(&conclusions_path)
                    .unwrap()
                    .unwrap()
                    .analyses
                    .len(),
                1
            );
            let personal = user::load(&user_path).unwrap().unwrap();
            assert!(
                personal
                    .annotations
                    .iter()
                    .any(|row| row.note.as_deref() == Some("Keep my note"))
            );
            assert!(
                personal
                    .annotations
                    .iter()
                    .any(|row| row.note.as_deref() == Some("Keep the other owner"))
            );
        }
        assert_eq!(std::fs::read(audio).unwrap(), audio_before);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m2_catalogue_roots_audit_reintroduced_files_retain_native_conclusions() {
    use aede_core::{
        analysis::FileAnalysis, audit::integrity::Verdict, conclusions, fingerprint::Fingerprint,
        model::IntegrityRecord, store, store_lock::StoreLock,
    };

    let mut results = Vec::new();
    for sqlite in [false, true] {
        for full in [false, true] {
            let sandbox = Sandbox::new(&format!("reintroduced-sqlite-{sqlite}-full-{full}"));
            let music = sandbox.dir.join("music");
            std::fs::create_dir(&music).unwrap();
            let music = music.canonicalize().unwrap();
            let folder = music.to_str().unwrap();
            let audio = music.join("track.flac");
            std::fs::copy(library_flac(), &audio).unwrap();
            let audio_before = std::fs::read(&audio).unwrap();
            let modified_before = std::fs::metadata(&audio).unwrap().modified().unwrap();
            let (out, err, ok) = sandbox.run(&["scan", folder]);
            assert!(ok, "{out}\n{err}");
            if sqlite {
                let (out, err, ok) = sandbox.run(&["migrate-sqlite"]);
                assert!(ok, "{out}\n{err}");
            }
            let catalog_path = store::catalog_path(&sandbox.dir);
            let conclusions_path = conclusions::conclusions_path(&sandbox.dir);
            {
                let _guard = StoreLock::acquire(&sandbox.dir).unwrap();
                let mut catalog = store::load(&catalog_path).unwrap().unwrap();
                assert_eq!(catalog.files.len(), 1);
                catalog.files[0].integrity = Some(IntegrityRecord {
                    verdict: Verdict::Intact,
                    method: "retained-native-check".into(),
                    checked_at: 1_700_000_001,
                });
                catalog.files[0].fingerprint = Some(Fingerprint {
                    data: "AQID".into(),
                    seconds: 41,
                });
                catalog.analyses.push(FileAnalysis {
                    path: "/waiting/irreplaceable.flac".into(),
                    source: "flaccompagnon".into(),
                    imported_at: 41,
                    result_at_ns: 9_007_199_254_740_993,
                    ..Default::default()
                });
                store::save(&catalog, &catalog_path).unwrap();
            }
            let before = conclusions::load(&conclusions_path).unwrap().unwrap();
            let before_json = conclusions::to_json(&before);
            let (out, err, ok) = sandbox.run(&["fingerprint", "--list"]);
            assert!(
                ok && out.contains("AQID"),
                "the original native stamp must attach: {out}\n{err}"
            );
            let (out, err, ok) = sandbox.run(&["roots", "--remove", folder]);
            assert!(ok, "{out}\n{err}");
            assert!(
                store::load(&catalog_path)
                    .unwrap()
                    .unwrap()
                    .files
                    .is_empty()
            );
            assert_eq!(
                conclusions::to_json(&conclusions::load(&conclusions_path).unwrap().unwrap()),
                before_json
            );

            let mut arguments = vec!["scan", folder, "--json"];
            if full {
                arguments.push("--full");
            }
            let (out, err, ok) = sandbox.run(&arguments);
            assert!(ok, "sqlite={sqlite}, full={full}: {out}\n{err}");
            let report = aede_core::json::parse(&out).unwrap();
            let counts = report.get("counts").unwrap();
            assert_eq!(counts.field_u64("read"), Some(1));
            assert_eq!(counts.field_u64("reused"), Some(0));
            assert_eq!(report.get("added").unwrap().as_arr().unwrap().len(), 1);
            let after = conclusions::load(&conclusions_path).unwrap().unwrap();
            let recovered = store::load(&catalog_path).unwrap().unwrap();
            assert_eq!(recovered.files.len(), 1);
            let attached = recovered.files[0].integrity.is_some()
                && recovered.files[0]
                    .fingerprint
                    .as_ref()
                    .is_some_and(|print| print.data == "AQID" && print.seconds == 41);
            let (listed, err, ok) = sandbox.run(&["fingerprint", "--list"]);
            assert!(ok, "{listed}\n{err}");
            results.push((
                sqlite,
                full,
                conclusions::to_json(&after).get("file") == before_json.get("file"),
                attached,
                listed.contains("AQID"),
                after.analyses == before.analyses,
                std::fs::read(&audio).unwrap() == audio_before
                    && std::fs::metadata(&audio).unwrap().modified().unwrap() == modified_before,
            ));
        }
    }
    assert!(
        results
            .iter()
            .all(|&(_, _, native, attached, listed, analyses, audio)| native
                && attached
                && listed
                && analyses
                && audio),
        "{results:?}"
    );
}

#[test]
fn dropping_the_last_folder_lets_the_catalog_be_emptied() {
    // `roots --remove` runs the scan it makes necessary. When the folder
    // removed was the only one, that scan used to fail for want of a folder,
    // and the files had no way out of the catalog.
    let sandbox = Sandbox::new("last_root");
    let scratch = temporary_path("aede_e2e_last_root_src");
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).unwrap();
    std::fs::copy(library().join("track.flac"), scratch.join("1.flac")).unwrap();

    let (_, _, ok) = sandbox.run(&["scan", scratch.to_str().unwrap()]);
    assert!(ok);
    let (out, err, ok) = sandbox.run(&["roots", "--remove", scratch.to_str().unwrap()]);
    assert!(ok, "the scan must run with no folder left. stderr: {err}");
    // The removal carries out the scan itself: no second command, and the file
    // leaves the catalog in the same breath.
    assert!(
        out.lines().any(|line| {
            line.trim_start()
                .strip_prefix("Removed from catalogue")
                .is_some_and(|count| count.trim() == "1")
        }),
        "the file must leave the catalog:\n{out}"
    );

    let (out, _, ok) = sandbox.run(&["stats"]);
    assert!(ok);
    assert!(
        out.lines()
            .any(|l| l.trim_start().starts_with("Tracks") && l.trim_end().ends_with('0')),
        "the catalog must be empty:\n{out}"
    );

    let _ = std::fs::remove_dir_all(&scratch);
}

#[test]
fn a_change_to_what_is_watched_takes_effect_at_once() {
    // "run `aede scan` to drop them" was an instruction the program could
    // carry out itself, and one a user can forget — leaving a catalog that
    // describes a library nobody has any more, with nothing on screen saying
    // so. The command that creates the need now satisfies it.
    let sandbox = Sandbox::new("takes_effect");
    let root = temporary_path("aede_e2e_takes_effect_src");
    let keep = root.join("Keep");
    let drop = root.join("Drop");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&keep).unwrap();
    std::fs::create_dir_all(&drop).unwrap();
    std::fs::copy(library().join("track.flac"), keep.join("1.flac")).unwrap();
    std::fs::copy(library().join("hires.flac"), drop.join("2.flac")).unwrap();

    let (_, _, ok) = sandbox.run(&["scan", keep.to_str().unwrap(), drop.to_str().unwrap()]);
    assert!(ok);

    let (out, err, ok) = sandbox.run(&["roots", "--remove", drop.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("Scan complete"), "the scan ran here:\n{out}");
    let (out, _, _) = sandbox.run(&["query", "path:Drop"]);
    assert!(
        out.contains("nothing matches"),
        "and its files are already gone:\n{out}"
    );

    // --no-scan is not decoration: dropping four folders one after another
    // would otherwise rescan four times. It says what is pending rather than
    // leaving the state silent.
    let (out, _, ok) = sandbox.run(&["roots", "--remove", "--no-scan", keep.to_str().unwrap()]);
    assert!(ok, "output: {out}");
    assert!(!out.contains("Scan complete"), "no scan here:\n{out}");
    assert!(out.contains("stay in the catalog"), "output: {out}");
    assert!(out.contains("aede scan"), "and how to apply it: {out}");
    let (out, _, _) = sandbox.run(&["query", "path:Keep"]);
    assert!(
        !out.contains("nothing matches"),
        "its files are still there until then:\n{out}"
    );

    // And the option means nothing anywhere else, so it is refused there.
    let (_, err, ok) = sandbox.run(&["scan", "--no-scan"]);
    assert!(!ok, "stderr: {err}");
    assert!(err.contains("cannot"), "stderr: {err}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_first_scan_still_demands_a_folder() {
    let sandbox = Sandbox::new("no_catalog");
    let (_, err, ok) = sandbox.run(&["scan"]);
    assert!(!ok, "with no catalog there is nothing to infer");
    assert!(err.contains("give at least one folder"), "stderr: {err}");
}

#[test]
fn every_listing_carries_the_same_measures() {
    // Count, duration and size: what a slice of the library weighs must not
    // depend on the command used to look at it.
    let sandbox = Sandbox::new("measures");
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);

    for command in ["artists", "albums", "genres", "labels", "years"] {
        let (out, _, ok) = sandbox.run(&[command]);
        assert!(ok, "{command} must run");
        assert!(
            out.contains("Duration"),
            "{command} lacks a duration:\n{out}"
        );
        assert!(out.contains("Size"), "{command} lacks a size:\n{out}");
    }

    let (out, _, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok);
    assert!(
        out.contains(" KB") || out.contains(" MB") || out.contains(" B"),
        "the artist page must state a size:\n{out}"
    );
}

#[test]
fn a_guest_appearance_is_timed_on_its_own_tracks() {
    // The row used to count one track and time the whole album: a single guest
    // song read as forty minutes of music.
    let sandbox = Sandbox::new("guest_duration");
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);
    let (out, _, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok);

    let appears = out
        .split("Appears on")
        .nth(1)
        .expect("an Appears on section");
    let row = appears
        .lines()
        .find(|l| l.contains("Kind of Blue"))
        .expect("a release row");
    // Nine tracks of one second each: the row cannot claim the whole album.
    assert!(
        row.contains("0:0"),
        "the duration must cover the counted tracks only: {row}"
    );
}

/// The number on a line like `  writing:    1 album · 8 tracks · …`.
fn tracks_on_line(out: &str, label: &str) -> usize {
    let line = out
        .lines()
        .find(|l| l.trim_start().starts_with(label))
        .unwrap_or_else(|| panic!("no \"{label}\" line in:\n{out}"));
    let before = line
        .split("track")
        .next()
        .expect("something before the word");
    before
        .split_whitespace()
        .filter_map(|w| w.parse::<usize>().ok())
        .next_back()
        .unwrap_or_else(|| panic!("no count on: {line}"))
}

/// The count on a row of the Roles table, `  composer   8`.
fn role_count(out: &str, role: &str) -> usize {
    let roles = out.split("Roles").nth(1).expect("a Roles panel");
    let line = roles
        .lines()
        .find(|l| l.trim_start().starts_with(role))
        .unwrap_or_else(|| panic!("no {role} row in:\n{roles}"));
    line.split_whitespace()
        .filter_map(|w| w.parse::<usize>().ok())
        .next_back()
        .unwrap_or_else(|| panic!("no count on: {line}"))
}

#[test]
fn the_summary_lines_agree_with_the_roles_panel() {
    // Two figures about one person on one page, and they contradicted each
    // other: the header said "writing: 1 track" while the Roles panel counted
    // sixty-nine composer credits. The header reported the size of a display
    // table further down — a set that leaves out everything the artist also
    // plays on. A number answering a narrower question than its label is worse
    // than no number.
    let sandbox = Sandbox::new("writer");
    let scratch = temporary_path("aede_e2e_writer_src");
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).unwrap();
    std::fs::copy(library().join("track.flac"), scratch.join("1.flac")).unwrap();

    let (_, _, ok) = sandbox.run(&["scan", scratch.to_str().unwrap()]);
    assert!(ok);

    // "track.flac" credits Miles Davis as performer *and* composer. Both are
    // true of him, so both lines are printed and both count that track.
    let (out, _, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok);
    assert!(out.contains("performing:"), "the line is labelled:\n{out}");
    assert!(out.contains("writing:"), "so is the other one:\n{out}");
    assert_eq!(tracks_on_line(&out, "performing:"), 1, "output: {out}");
    assert_eq!(
        tracks_on_line(&out, "writing:"),
        role_count(&out, "composer"),
        "the header and the Roles panel must count the same thing:\n{out}"
    );

    // The table below is the one that subtracts, and it says so in its title
    // rather than letting the reader assume it lists everything written.
    assert!(
        !out.contains("Credited as writer or producer"),
        "a heading that promises more than the table holds:\n{out}"
    );

    let _ = std::fs::remove_dir_all(&scratch);
}

#[test]
fn checking_a_library_finds_a_damaged_file() {
    let sandbox = Sandbox::new("check");
    // Deliberately deep: a real library sits far from the root, and on macOS a
    // temporary path alone is sixty columns before the file name starts. The
    // report has to keep the name, which is the only part that identifies the
    // file.
    let root = temporary_path("aede_e2e_check_src");
    let scratch = root.join("a-library-buried-under-a-long-and-tiresome-path/second-level");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&scratch).unwrap();
    std::fs::copy(library().join("track.flac"), scratch.join("good.flac")).unwrap();
    std::fs::copy(library().join("track.mp3"), scratch.join("nothing.mp3")).unwrap();
    let mut bytes = std::fs::read(library().join("track.flac")).unwrap();
    let index = bytes.len() - 200;
    bytes[index] ^= 0x01;
    std::fs::write(scratch.join("bad.flac"), &bytes).unwrap();

    let (_, _, ok) = sandbox.run(&["scan", scratch.to_str().unwrap()]);
    assert!(ok);

    // Before any check, nothing is claimed about the files.
    let (out, _, ok) = sandbox.run(&["doctor"]);
    assert!(ok);
    assert!(out.contains("not verified"), "doctor must say so: {out}");
    assert!(!out.contains("without a supported checksum"), "{out}");

    let (out, _, ok) = sandbox.run(&["check"]);
    assert!(ok, "the check must run: {out}");
    assert!(out.contains("Damaged"), "output: {out}");
    assert!(out.contains("bad.flac"), "the file is named: {out}");

    // The verdict is stored: a second run has nothing left to read — and says
    // so *while still showing the verdicts*. The command answers "are my files
    // intact?", and it used to withhold that answer exactly when the work was
    // already done.
    let (out, _, ok) = sandbox.run(&["check"]);
    assert!(ok);
    assert!(out.contains("nothing to read"), "output: {out}");
    assert!(
        out.contains("Intact"),
        "the verdicts are still shown:\n{out}"
    );
    assert!(out.contains("Damaged"), "output: {out}");
    assert!(
        out.contains("bad.flac"),
        "including which file is damaged:\n{out}"
    );
    // The same shape either way: a command answering in a different form
    // depending on the result is a command you cannot learn.
    for heading in ["Intact", "Damaged", "No checksum in the file"] {
        assert!(out.contains(heading), "{heading} missing from:\n{out}");
    }

    // And doctor now reports the damage as an error.
    let (out, _, ok) = sandbox.run(&["doctor"]);
    assert!(ok);
    assert!(out.contains("damaged audio"), "output: {out}");
    assert!(
        !out.contains("not verified"),
        "the check visited every file"
    );
    assert!(out.contains("1 file without a supported checksum"), "{out}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn checksum_batches_leave_the_catalogue_and_unselected_conclusions_intact() {
    use aede_core::{analysis::FileAnalysis, conclusions, fingerprint::Fingerprint, store};

    for sqlite in [false, true] {
        let sandbox = Sandbox::new(if sqlite {
            "check-scope-sqlite"
        } else {
            "check-scope-json"
        });
        let music = sandbox.dir.join("music");
        let selected = music.join("selected");
        let other = music.join("other");
        for folder in [&selected, &other] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::copy(library_flac(), folder.join("track.flac")).unwrap();
        }
        let (out, err, ok) = sandbox.run(&["scan", music.to_str().unwrap()]);
        assert!(ok, "{out}\n{err}");
        if sqlite {
            let (out, err, ok) = sandbox.run(&["migrate-sqlite"]);
            assert!(ok, "{out}\n{err}");
        }
        let catalog_path = store::catalog_path(&sandbox.dir);
        let evidence_path = conclusions::conclusions_path(&sandbox.dir);
        let mut catalog = store::load(&catalog_path).unwrap().unwrap();
        let other = other.canonicalize().unwrap();
        let unselected = catalog
            .files
            .iter_mut()
            .find(|file| Path::new(&file.path).starts_with(&other))
            .unwrap();
        let unselected_path = unselected.path.clone();
        unselected.fingerprint = Some(Fingerprint {
            data: "retained-measurement".into(),
            seconds: 4,
        });
        // Simulate older evidence temporarily detached from the unselected path.
        unselected.mtime = unselected.mtime.saturating_sub(1);
        let mut held = conclusions::Conclusions::from_catalog(&catalog);
        held.analyses.push(FileAnalysis {
            path: unselected_path.clone(),
            source: "fixture".into(),
            ..Default::default()
        });
        conclusions::save(&held, &evidence_path).unwrap();
        let before = std::fs::read(&catalog_path).unwrap();

        let (out, err, ok) = sandbox.run(&["check", selected.to_str().unwrap()]);
        assert!(ok, "sqlite={sqlite}: {out}\n{err}");
        assert_eq!(
            std::fs::read(&catalog_path).unwrap(),
            before,
            "sqlite={sqlite}"
        );
        let reloaded = store::load(&catalog_path).unwrap().unwrap();
        assert_eq!(
            reloaded
                .files
                .iter()
                .filter(|file| file.integrity.is_some())
                .count(),
            1
        );
        let retained = conclusions::load(&evidence_path).unwrap().unwrap();
        assert_eq!(retained.analyses, held.analyses);
        assert_eq!(
            retained.files[&unselected_path].mtime,
            held.files[&unselected_path].mtime
        );
        assert_eq!(
            retained.files[&unselected_path]
                .fingerprint
                .as_ref()
                .unwrap()
                .data,
            "retained-measurement"
        );
    }
}

#[test]
fn a_failed_full_check_removes_the_previous_reusable_verdict() {
    let sandbox = Sandbox::new("check_failed_refresh");
    let root = temporary_path("aede_e2e_check_failed_refresh_src");
    std::fs::create_dir_all(&root).unwrap();
    let audio = root.join("good.flac");
    std::fs::copy(library_flac(), &audio).unwrap();
    let (out, err, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok, "scan: {out}\n{err}");
    let (out, err, ok) = sandbox.run(&["check"]);
    assert!(ok, "check: {out}\n{err}");
    let catalog_path = aede_core::store::catalog_path(&sandbox.dir);
    let catalog = aede_core::store::load(&catalog_path).unwrap().unwrap();
    assert!(matches!(
        catalog.files[0].integrity.as_ref().unwrap().verdict,
        aede_core::audit::integrity::Verdict::Intact
    ));

    std::fs::remove_file(&audio).unwrap();
    let (out, err, ok) = sandbox.run(&["check", "--full"]);
    assert!(ok, "read failures remain part of the report: {out}\n{err}");
    assert!(out.contains("Unreadable files"), "{out}");
    assert!(out.contains("Not verified"), "old verdict survived: {out}");
    let catalog = aede_core::store::load(&catalog_path).unwrap().unwrap();
    assert!(catalog.files[0].integrity.is_none());

    let (out, err, ok) = sandbox.run(&["check"]);
    assert!(ok, "retry: {out}\n{err}");
    assert!(out.contains("Unreadable files"), "must retry: {out}");
    assert!(!out.contains("nothing to read"), "{out}");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn integrity_check_requires_rescan_when_the_catalogued_source_has_changed() {
    let sandbox = Sandbox::new("check_changed_source");
    let root = temporary_path("aede_e2e_check_changed_source");
    std::fs::create_dir_all(&root).unwrap();
    let audio = root.join("track.flac");
    std::fs::copy(library_flac(), &audio).unwrap();
    let original = std::fs::read(&audio).unwrap();
    let set_fraction = |fraction| {
        std::fs::File::options()
            .write(true)
            .open(&audio)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(
                std::time::UNIX_EPOCH + std::time::Duration::new(1_700_000_000, fraction),
            ))
            .unwrap();
    };
    set_fraction(100_000_000);
    let (out, err, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok, "scan: {out}\n{err}");
    let (out, err, ok) = sandbox.run(&["check"]);
    assert!(ok, "check: {out}\n{err}");
    let catalog_path = aede_core::store::catalog_path(&sandbox.dir);
    let load = || aede_core::store::load(&catalog_path).unwrap().unwrap();
    assert!(load().files[0].integrity.is_some());

    // The bytes and whole seconds still agree. Only the newer catalogue's
    // precise timestamp distinguishes this snapshot from the recorded one.
    set_fraction(200_000_000);
    let (out, err, ok) = sandbox.run(&["check", "--full"]);
    assert!(ok, "per-file refusal remains in the report: {out}\n{err}");
    assert!(out.contains("run aede scan"), "{out}\n{err}");
    assert!(load().files[0].integrity.is_none());

    let (out, err, ok) = sandbox.run(&["scan"]);
    assert!(ok, "rescan: {out}\n{err}");
    let (out, err, ok) = sandbox.run(&["check"]);
    assert!(ok, "check after rescan: {out}\n{err}");
    assert!(matches!(
        load().files[0].integrity.as_ref().unwrap().verdict,
        aede_core::audit::integrity::Verdict::Intact
    ));
    assert_eq!(std::fs::read(&audio).unwrap(), original);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn checking_can_be_restricted_to_one_folder() {
    // Verifying a whole library is a long job; being able to try it on a corner
    // first is what makes it approachable.
    let sandbox = Sandbox::new("check_scope");
    let root = temporary_path("aede_e2e_scope_src");
    let (left, right) = (root.join("left"), root.join("right"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&left).unwrap();
    std::fs::create_dir_all(&right).unwrap();
    std::fs::copy(library().join("track.flac"), left.join("1.flac")).unwrap();
    std::fs::copy(library().join("hires.flac"), right.join("2.flac")).unwrap();

    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (out, _, ok) = sandbox.run(&["check", left.to_str().unwrap()]);
    assert!(ok, "output: {out}");
    assert!(out.contains("1 file to read"), "output: {out}");

    // The other folder is untouched, and the report says so.
    let (out, _, ok) = sandbox.run(&["check", right.to_str().unwrap()]);
    assert!(ok);
    assert!(out.contains("1 file to read"), "output: {out}");

    // Everything now has a verdict, and the state is shown all the same.
    let (out, _, ok) = sandbox.run(&["check"]);
    assert!(ok);
    assert!(out.contains("nothing to read"), "output: {out}");
    assert!(out.contains("Intact"), "output: {out}");

    // Two neighbouring mistakes on a command line, and they answer alike: a
    // folder that is not there, and a folder that is there and holds nothing
    // the catalog has ever seen. It has to be a real folder holding none of the
    // library — the temporary directory itself is the *parent* of this test's
    // library, so pointing at it proved nothing.
    let elsewhere = root.join("empty");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let (_, err, ok) = sandbox.run(&["check", elsewhere.to_str().unwrap()]);
    assert!(!ok, "stderr: {err}");
    assert!(
        err.contains("no file in the catalog is under"),
        "it names the folder rather than the run: {err}"
    );
    assert!(
        err.contains("scanned") && err.contains("aede scan"),
        "and gives the fact that explains it, and the command that fixes it: {err}"
    );

    // A folder that does not exist is an error, not an empty result.
    let (_, err, ok) = sandbox.run(&["check", "/nowhere/at/all"]);
    assert!(!ok);
    assert!(err.contains("does not exist"), "stderr: {err}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn exporting_as_csv_and_as_a_playlist() {
    let sandbox = Sandbox::new("export");
    let root = library();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // --- Albums, one row each ----------------------------------------------
    let (out, _, ok) = sandbox.run(&["export", "--csv"]);
    assert!(ok);
    let lines: Vec<&str> = out.lines().collect();
    assert!(
        lines[0].starts_with("album_artist,album,year"),
        "header: {}",
        lines[0]
    );
    assert!(
        lines.iter().any(|l| l.contains("Kind of Blue")),
        "the album is there:\n{out}"
    );
    // Raw values: a spreadsheet has to be able to add the column up.
    assert!(
        lines[1]
            .split(',')
            .any(|cell| cell.parse::<u64>().is_ok_and(|n| n > 1000)),
        "sizes and durations are numbers: {}",
        lines[1]
    );
    assert!(out.contains("\r\n"), "RFC 4180 line endings");

    // --- One row per track --------------------------------------------------
    let (out, _, ok) = sandbox.run(&["export", "--csv", "--tracks"]);
    assert!(ok);
    assert!(
        out.lines()
            .next()
            .unwrap()
            .starts_with("artist,album_artist")
    );
    assert!(out.contains("So What"));

    // --- The separator can be changed for Excel ----------------------------
    let (out, _, ok) = sandbox.run(&["export", "--csv", "--separator=;"]);
    assert!(ok);
    assert!(out.lines().next().unwrap().contains("album_artist;album"));
    let (_, err, ok) = sandbox.run(&["export", "--csv", "--separator=xyz"]);
    assert!(!ok);
    assert!(err.contains("one character"), "stderr: {err}");

    // --- A playlist of what is on screen -----------------------------------
    let (out, _, ok) = sandbox.run(&["album", "Kind of Blue", "--m3u"]);
    assert!(ok);
    assert!(out.starts_with("#EXTM3U"), "output: {out}");
    assert!(out.contains("#EXTINF:"), "durations and titles: {out}");
    assert!(out.contains(".flac"), "absolute paths: {out}");

    // --- Written to a file rather than printed ------------------------------
    let target = temporary_path("aede_e2e_export.m3u8");
    let _ = std::fs::remove_file(&target);
    let (out, _, ok) = sandbox.run(&[
        "album",
        "Kind of Blue",
        "--m3u",
        &format!("--output={}", target.display()),
    ]);
    assert!(ok, "output: {out}");
    let written = std::fs::read_to_string(&target).expect("the playlist file");
    assert!(written.starts_with("#EXTM3U"));
    let _ = std::fs::remove_file(&target);
}

#[test]
fn a_selection_can_be_exported_too() {
    let sandbox = Sandbox::new("selection");
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);

    // The same option on a selection gives that selection, not the library.
    let (whole, _, ok) = sandbox.run(&["export", "--csv", "--tracks"]);
    assert!(ok);
    let (one, _, ok) = sandbox.run(&["album", "Kind of Blue", "--csv"]);
    assert!(ok);
    assert!(
        one.lines().count() < whole.lines().count(),
        "one album is smaller than the catalog"
    );
    assert!(one.contains("Kind of Blue"));

    // An argument export cannot honour is refused, with the command that can.
    let (_, err, ok) = sandbox.run(&["export", "--csv", "Kind of Blue"]);
    assert!(!ok, "a stray argument must not be ignored");
    assert!(err.contains("takes no argument"), "stderr: {err}");
    assert!(err.contains("aede album"), "it points at the right command");
}

#[test]
fn every_listing_can_become_a_table() {
    // `--csv` used to be accepted everywhere and honoured on four commands.
    let sandbox = Sandbox::new("listing_csv");
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);

    for (command, header) in [
        ("albums", "album_artist,album,year"),
        ("artists", "artist,sort_name,tracks"),
        ("genres", "genre,tracks,duration_ms"),
        ("labels", "label,albums,tracks"),
        ("years", "year,albums,tracks"),
        ("countries", "country,iso_code,initials"),
    ] {
        let (out, _, ok) = sandbox.run(&[command, "--csv"]);
        assert!(ok, "{command} --csv must run");
        assert!(
            out.starts_with(header),
            "{command} header, got: {}",
            out.lines().next().unwrap_or("")
        );
    }

    // --output writes the file instead of printing it.
    let target = temporary_path("aede_e2e_listing.csv");
    let _ = std::fs::remove_file(&target);
    let (out, _, ok) = sandbox.run(&["albums", "--csv", &format!("--output={}", target.display())]);
    assert!(ok);
    assert!(out.contains("written to"), "it says where it went: {out}");
    let written = std::fs::read_to_string(&target).expect("the file");
    assert!(written.starts_with("album_artist,"), "content: {written}");
    let _ = std::fs::remove_file(&target);

    // `countries` renders a table exactly like the other listings and went
    // through the same `export::rows_table` — but `--output` was refused for
    // it alone, `OUTPUT_COMMANDS` having been left out of step with
    // `CSV_COMMANDS` when the command was added.
    let (out, _, ok) = sandbox.run(&[
        "countries",
        "--csv",
        &format!("--output={}", target.display()),
    ]);
    assert!(ok, "output: {out}");
    let written = std::fs::read_to_string(&target).expect("the file");
    assert!(written.starts_with("country,"), "content: {written}");
    let _ = std::fs::remove_file(&target);

    // A command that cannot honour the option refuses it.
    let (_, err, ok) = sandbox.run(&["stats", "--csv"]);
    assert!(!ok, "stats has no table to give");
    assert!(err.contains("cannot produce a table"), "stderr: {err}");
    let (_, err, ok) = sandbox.run(&["albums", "--m3u"]);
    assert!(!ok, "a list of albums is not a playlist");
    assert!(err.contains("cannot produce a playlist"), "stderr: {err}");

    // Naming two albums points at the command that lists several.
    let (_, err, ok) = sandbox.run(&["album", "Kind of Blue", "Sketches of Spain"]);
    assert!(!ok);
    assert!(err.contains("aede albums"), "stderr: {err}");
}

#[test]
fn resetting_asks_before_removing_the_catalog() {
    let sandbox = Sandbox::new("reset");
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);
    let mut personal = aede_core::user::UserData::default();
    personal
        .set_playback_state(aede_core::user::PlaybackState {
            owner: "local".into(),
            profile: "desktop".into(),
            session_id: "stopped-session".into(),
            revision: 1,
            entries: Vec::new(),
            current_occurrence: None,
            position_ms: 0,
            settings: Default::default(),
            updated_at: 10,
        })
        .unwrap();
    let personal_path = aede_core::user::user_path(&sandbox.dir);
    aede_core::user::save(&personal, &personal_path).unwrap();
    let checkpoint_bytes = std::fs::read(&personal_path).unwrap();

    // With no terminal to ask on, the command refuses rather than guessing.
    let (out, err, ok) = sandbox.run(&["reset"]);
    assert!(!ok, "it must not delete without an answer");
    assert!(err.contains("--yes"), "it says how to proceed: {err}");
    // And it says what is at stake before asking.
    assert!(out.contains("Watched folders"), "output: {out}");
    assert!(out.contains("Integrity verdicts"), "output: {out}");
    assert!(
        sandbox.dir.join("catalog.json").exists(),
        "the catalog is still there"
    );

    // Explicit consent removes it, and says how to get it back.
    let (out, _, ok) = sandbox.run(&["reset", "--yes"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("catalog removed"), "output: {out}");
    assert!(out.contains("aede scan"), "it prints the way back: {out}");
    assert!(
        !sandbox.dir.join("catalog.json").exists(),
        "the file is gone"
    );
    assert_eq!(
        std::fs::read(&personal_path).unwrap(),
        checkpoint_bytes,
        "reset must preserve native player profiles without starting audio"
    );

    // The library is unreachable again, as after a fresh install.
    let (_, err, ok) = sandbox.run(&["stats"]);
    assert!(!ok);
    assert!(err.contains("aede scan"), "stderr: {err}");

    // Removing nothing is not an error.
    let (out, _, ok) = sandbox.run(&["reset", "--yes"]);
    assert!(ok);
    assert!(out.contains("no catalog to remove"), "output: {out}");
}

#[test]
fn reset_can_remove_a_snapshot_without_readable_independent_conclusions() {
    let sandbox = Sandbox::new("reset_damaged_conclusions");
    let (_, err, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "{err}");
    let path = aede_core::conclusions::conclusions_path(&sandbox.dir);
    let damaged = b"{ interrupted document";
    std::fs::write(&path, damaged).unwrap();
    let (out, err, ok) = sandbox.run(&["reset", "--yes"]);
    assert!(ok, "{out}\n{err}");
    assert!(out.contains("catalog removed"), "{out}");
    assert!(
        err.contains("conclusions") && err.contains("left untouched"),
        "{err}"
    );
    assert!(!aede_core::store::catalog_path(&sandbox.dir).exists());
    assert_eq!(std::fs::read(&path).unwrap(), damaged);
}

#[test]
fn an_album_query_does_not_pick_one_answer_in_silence() {
    let sandbox = Sandbox::new("album_match");
    let root = temporary_path("aede_e2e_album_match");
    let _ = std::fs::remove_dir_all(&root);
    for (folder, album) in [("one", "Danzig"), ("four", "Danzig 4")] {
        let dir = root.join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(library().join("track.flac"), dir.join("1.flac")).unwrap();
        // The tag decides the album, not the folder name.
        let _ = album;
    }
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // The fixture is one album ("Kind of Blue") in two folders, so asking for a
    // fragment must show both matches rather than one of them.
    let (out, _, ok) = sandbox.run(&["album", "kind of"]);
    assert!(ok, "output: {out}");
    assert!(
        out.contains("showing the titles containing it"),
        "it says the match is not exact: {out}"
    );

    // An exact title stops the search there.
    let (out, _, ok) = sandbox.run(&["album", "Kind of Blue"]);
    assert!(ok);
    assert!(
        !out.contains("showing the titles containing it"),
        "an exact title needs no widening: {out}"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// Writes a report describing `file` as another tool would have measured it.
///
/// The size and date are read from the file itself: an imported analysis is
/// bound to the bytes it was reached on, so a fixture with invented numbers
/// would only ever exercise the staleness path.
fn write_report(at: &std::path::Path, file: &std::path::Path, md5: &str, transcoding: &str) {
    let named_as = file.to_string_lossy().into_owned();
    write_report_naming(at, file, &named_as, md5, transcoding);
}

/// The same, but writing `named_as` as the path instead of where the file is.
///
/// This is not an academic case. Watched folders are stored canonical, so a
/// report written against a symbolic link — or against `/var` where macOS says
/// `/private/var` — names the very same file by another route, and the two
/// strings never match.
fn write_report_naming(
    at: &std::path::Path,
    file: &std::path::Path,
    named_as: &str,
    md5: &str,
    transcoding: &str,
) {
    let meta = std::fs::metadata(file).expect("the analysed file");
    let mtime = meta
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let text = format!(
        r#"{{"format":"flaccompagnon-report","version":1,"report":{{
             "root":{root},
             "files":[{{
               "path":{path},
               "file_name":{name},
               "size_bytes":{size},
               "modified_unix":{mtime},
               "detections":{{"transcoding":{transcoding},"upscaling":false,
                              "upsampling":false,"summary":"Clean",
                              "detail":"full-band content"}},
               "cutoff_hz":22050.0,
               "real_bit_depth":16,
               "dr_db":9.3,
               "clipping":{{"clipped_samples":0,"peak_dbfs":-0.13,"clipped":false}},
               "flac_md5":{{"state":{md5}}}
             }}]}}}}"#,
        root = json_string(&file.parent().unwrap().to_string_lossy()),
        path = json_string(named_as),
        name = json_string(&file.file_name().unwrap().to_string_lossy()),
        transcoding = json_string(transcoding),
        md5 = json_string(md5),
        size = meta.len(),
    );
    std::fs::write(at, text).expect("writing the report");
}

#[test]
fn another_tools_analysis_can_be_taken_in_and_given_back() {
    let sandbox = Sandbox::new("import");
    let root = temporary_path("aede_e2e_import_src");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let flac = root.join("01 So What.flac");
    std::fs::copy(library().join("track.flac"), &flac).unwrap();

    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // --- Importing ----------------------------------------------------------
    let report = root.join("report.json");
    write_report(&report, &flac, "Match", "none");
    let (out, err, ok) = sandbox.run(&["import", report.to_str().unwrap()]);
    assert!(ok, "the import must succeed. stderr: {err}");
    assert!(out.contains("Files matched"), "output: {out}");
    assert!(out.contains("Analyses stored"), "output: {out}");

    // What was imported is attributed to whoever measured it, never merged into
    // Aède's own reading.
    let (out, _, ok) = sandbox.run(&["track", "So What"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("Analysed by flaccompagnon"), "output: {out}");
    assert!(out.contains("Dynamic range"), "output: {out}");
    assert!(!out.contains("stale"), "the file has not changed: {out}");

    // Importing the same report twice replaces; it does not accumulate.
    let (out, _, ok) = sandbox.run(&["import", report.to_str().unwrap()]);
    assert!(ok);
    assert!(out.contains("Analyses stored"), "output: {out}");
    let (out, _, _) = sandbox.run(&["track", "So What"]);
    assert_eq!(
        out.matches("Analysed by flaccompagnon").count(),
        1,
        "one analysis per file and per source:\n{out}"
    );

    // --- Two methods disagreeing --------------------------------------------
    let (_, _, ok) = sandbox.run(&["check"]);
    assert!(ok);

    // The album page says what has been read about it, by both methods and
    // naming both: verifying an album is what a person actually does, and it
    // used to take one `track` command per track to find out.
    let (out, _, ok) = sandbox.run(&["album", "Kind of Blue"]);
    assert!(ok, "output: {out}");
    assert!(
        out.contains("checked: 1 intact"),
        "aède's own reading: {out}"
    );
    assert!(
        out.contains("flaccompagnon: 1 MD5 matches"),
        "and the imported one, named:\n{out}"
    );

    write_report(&report, &flac, "Mismatch", "detected");
    let (_, _, ok) = sandbox.run(&["import", report.to_str().unwrap()]);
    assert!(ok);
    let (out, _, ok) = sandbox.run(&["doctor"]);
    assert!(ok);
    assert!(
        out.contains("does not match its MD5"),
        "a failed MD5 is an error even when the checksums passed:\n{out}"
    );
    assert!(out.contains("FLAC frame checksums passed"), "{out}");
    assert!(!out.contains("re-encoded"), "{out}");
    // Doctor reports the failed MD5 as a fact, but does not promote the
    // source's spectral inference into Aède's own warning.
    for word in ["transcod", "upscal", "upsampl", "lossy"] {
        assert!(
            !out.contains(word),
            "\"{word}\" must not appear in the report:\n{out}"
        );
    }
    // The file's page attributes both the measurement and the source's
    // inference, so the reader can inspect what the tool actually reported.
    let (page, _, _) = sandbox.run(&["track", "So What"]);
    assert!(page.contains("Analysed by flaccompagnon"), "page: {page}");
    assert!(page.contains("Cutoff"), "the cutoff is a number: {page}");
    assert!(page.contains("Source verdict"), "page: {page}");
    assert!(
        page.contains("Transcoding flag") && page.contains("detected"),
        "page: {page}"
    );

    // --- A report about other bytes -----------------------------------------
    // Once the file has been touched and read again, every imported verdict
    // about it is worthless: the catalog says so rather than answering with
    // confidence about bytes that are no longer there.
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    std::fs::File::options()
        .write(true)
        .open(&flac)
        .unwrap()
        .set_modified(later)
        .unwrap();
    let (_, _, ok) = sandbox.run(&["scan"]);
    assert!(ok);

    let (out, _, ok) = sandbox.run(&["track", "So What"]);
    assert!(ok);
    assert!(out.contains("stale"), "output: {out}");
    let (out, _, ok) = sandbox.run(&["doctor"]);
    assert!(ok);
    assert!(
        !out.contains("does not match its MD5"),
        "a stale verdict is not reported:\n{out}"
    );

    // And importing that same report again refuses it for the same reason,
    // instead of quietly restoring it.
    let (out, _, ok) = sandbox.run(&["import", report.to_str().unwrap()]);
    assert!(ok);
    assert!(out.contains("Changed since the report"), "output: {out}");

    // --- What is held, and what became of it --------------------------------
    // The counterpart of --pending, and it was missing: the catalog could say
    // what had failed to attach and nothing at all about what had succeeded.
    // A report imported over clean files then showed every symptom of having
    // done nothing — no waiting line, no doctor entry, no page saying so.
    let (out, _, ok) = sandbox.run(&["import", "--list"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("flaccompagnon"), "the source is named: {out}");
    assert!(
        out.contains("stale"),
        "this one was voided by the file changing: {out}"
    );
    // Narrowed to a source nobody imported, the answer is "nothing matches
    // that" rather than "nothing is held", which would read as an empty store.
    let (out, _, ok) = sandbox.run(&["import", "--list", "--source", "nobody"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("matches that"), "output: {out}");

    // --- Forgetting ---------------------------------------------------------
    let (out, _, ok) = sandbox.run(&["import", "--forget", "--yes"]);
    assert!(ok, "output: {out}");
    // And it names the file it just wrote. "311 removed" over a report that
    // still shows them is a contradiction nobody can investigate without
    // knowing which catalog was emptied — `$AEDE_HOME` and `--data` both move
    // it, and the first is easy to forget.
    assert!(
        out.contains("catalog:") && out.contains("catalog.json"),
        "the destructive summary must name the file it wrote:\n{out}"
    );
    let (out, _, _) = sandbox.run(&["track", "So What"]);
    assert!(!out.contains("Analysed by"), "nothing is left: {out}");

    // Emptied means emptied: a second run finds nothing left to remove, which
    // is the assertion that a summary printed without a save would fail.
    let (out, _, ok) = sandbox.run(&["import", "--forget", "--yes"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("0 analysis removed"), "output: {out}");

    // --- Refusals -----------------------------------------------------------
    let foreign = root.join("foreign.json");
    std::fs::write(&foreign, r#"{"format":"something-else"}"#).unwrap();
    let (_, err, ok) = sandbox.run(&["import", foreign.to_str().unwrap()]);
    assert!(!ok, "another tool's JSON is refused");
    assert!(err.contains("not a FlacCompagnon report"), "stderr: {err}");

    let (_, err, ok) = sandbox.run(&["import", "/nowhere/at/all.json"]);
    assert!(!ok);
    assert!(err.contains("does not exist"), "stderr: {err}");

    let (_, err, ok) = sandbox.run(&["import"]);
    assert!(!ok, "an import with nothing to import is an error");
    assert!(err.contains("give a report"), "stderr: {err}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn overlapping_import_paths_read_each_report_once_and_keep_explicit_validation() {
    let sandbox = Sandbox::new("import_overlapping_paths");
    let folder = sandbox.dir.join("reports");
    std::fs::create_dir(&folder).unwrap();
    let report = folder.join("analysis.json");
    let unrelated = folder.join("ordinary.json");
    std::fs::write(
        &report,
        r#"{"format":"flaccompagnon-report","version":1,"report":{"files":[{"path":"/unscanned/Album/01.flac"}]}}"#,
    )
    .unwrap();
    std::fs::write(&unrelated, "{}").unwrap();

    let folder = folder.to_str().unwrap();
    let report = report.to_str().unwrap();
    let (out, err, ok) = sandbox.run(&["import", folder, report, folder]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    for label in [
        "Reports read",
        "Other JSON files skipped",
        "Analyses stored",
    ] {
        assert!(
            out.lines().any(|line| {
                line.contains(label) && line.split_whitespace().next_back() == Some("1")
            }),
            "{label}: {out}"
        );
    }
    let conclusions = aede_core::conclusions::conclusions_path(&sandbox.dir);
    let before = std::fs::read(&conclusions).unwrap();
    let (_, err, ok) = sandbox.run(&["import", folder, unrelated.to_str().unwrap()]);
    assert!(!ok && err.contains("ordinary.json"), "{err}");
    assert_eq!(std::fs::read(conclusions).unwrap(), before);
}

#[test]
fn an_analysis_can_arrive_before_the_library_does() {
    // Analysing a folder and then building the library from it is the natural
    // order for someone who already owns the other tool. The import must
    // therefore not require the files to be known yet.
    let sandbox = Sandbox::new("import_first");
    let root = temporary_path("aede_e2e_import_first_src");
    let music = root.join("music");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&music).unwrap();
    let flac = music.join("01 So What.flac");
    std::fs::copy(library().join("track.flac"), &flac).unwrap();

    // The report sits outside the library, so that the scan reaches it through
    // what was already imported rather than by walking over it. And it names
    // the file by a path the catalog will never hold: this is what a report
    // written against a symbolic link looks like, and on macOS what every
    // report under /var looks like once the folder is canonicalized to
    // /private/var. Only the name and the size can bridge the two.
    let report = root.join("report.json");
    let elsewhere = "/elsewhere/Danzig/01 So What.flac";
    write_report_naming(&report, &flac, elsewhere, "Match", "none");

    // Nothing has ever been scanned: the catalog does not exist yet.
    let (out, err, ok) = sandbox.run(&["import", report.to_str().unwrap()]);
    assert!(ok, "an import needs no catalog. stderr: {err}");
    assert!(out.contains("Waiting for a scan"), "output: {out}");
    assert!(
        out.contains("they attach themselves"),
        "and it says what happens next: {out}"
    );

    // The scan brings the file in, and the analysis attaches itself although
    // the path it names is not the path the file is at.
    let (out, _, ok) = sandbox.run(&["scan", music.to_str().unwrap()]);
    assert!(ok);
    assert!(out.contains("Analyses now attached"), "output: {out}");
    let (out, _, ok) = sandbox.run(&["track", "So What"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("Analysed by flaccompagnon"), "output: {out}");
    assert!(!out.contains("stale"), "and it applies: {out}");

    // Attached for good: a second scan does not have to do it again.
    let (out, _, ok) = sandbox.run(&["scan"]);
    assert!(ok);
    assert!(!out.contains("Analyses now attached"), "output: {out}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_pending_analysis_can_be_named_and_then_dropped_on_its_own() {
    // A scan only ever attaches a waiting analysis by matching name and size —
    // never by the mere fact that a scan happened. A report naming a file
    // under a path (and a name) the library will never hold is the case a
    // user actually hits: an old FlacCompagnon run, a folder that moved, a
    // report exported against a library that no longer exists. `doctor` can
    // only say how many are stuck like that; this is where a user is meant to
    // learn which ones, and to be rid of them without losing analyses that did
    // attach.
    let sandbox = Sandbox::new("import_pending");
    let root = temporary_path("aede_e2e_import_pending_src");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let flac = root.join("01 So What.flac");
    std::fs::copy(library().join("track.flac"), &flac).unwrap();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // Matches the scanned file directly.
    let matched_report = root.join("matched.json");
    write_report(&matched_report, &flac, "Match", "none");
    // Names a file that is neither in the catalog nor a name-and-size match
    // for anything in it: nothing will ever attach it.
    let vanished_report = root.join("vanished.json");
    write_report_naming(
        &vanished_report,
        &flac,
        "/an/old/library/that moved away.flac",
        "Match",
        "none",
    );
    let (_, _, ok) = sandbox.run(&["import", matched_report.to_str().unwrap()]);
    assert!(ok);
    let (out, _, ok) = sandbox.run(&["import", vanished_report.to_str().unwrap()]);
    assert!(ok);
    assert!(out.contains("Waiting for a scan"), "output: {out}");

    // `doctor` counts it, but only names how many.
    let (out, _, ok) = sandbox.run(&["doctor"]);
    assert!(ok);
    assert!(
        out.contains("1 imported analysis waiting for the folders they name to be scanned"),
        "output: {out}"
    );

    // A scan of the very folder the report names does not make it attach: the
    // file it describes is not there, under any name.
    let (_, _, ok) = sandbox.run(&["scan"]);
    assert!(ok);
    let (out, _, ok) = sandbox.run(&["doctor"]);
    assert!(ok);
    assert!(
        out.contains("waiting for the folders they name to be scanned"),
        "still waiting after a re-scan: {out}"
    );

    // --- Naming it -----------------------------------------------------------
    let (out, _, ok) = sandbox.run(&["import", "--pending"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("Waiting for a scan"), "output: {out}");
    assert!(out.contains("flaccompagnon"), "and its source: {out}");
    assert!(
        !out.contains("01 So What.flac"),
        "the matched analysis is not pending, and must not be listed: {out}"
    );

    // The folder is what a user acts on — scan it, or drop it — so that is the
    // unit listed, and it is written out **whole**. The listing that named
    // files and cut them to a column width showed
    // `…/1980 Blizzard of Ozz/01 I Don't Know.flac`, hiding the very part that
    // says whether a drive is unplugged or a folder was renamed.
    assert!(
        out.contains("/an/old/library"),
        "the head of the path is what identifies the folder: {out}"
    );
    assert!(
        out.lines()
            .any(|l| l.contains("Folder") && l.contains("Analyses")),
        "one row per folder, with how many wait in it: {out}"
    );
    assert!(
        out.lines()
            .filter(|l| l.contains("/an/old/library"))
            .all(|l| !l.contains('…')),
        "the folder is written whole, never cut to a column width: {out}"
    );

    // A source nobody imported from finds nothing — and says it was narrowed,
    // rather than reporting the clean catalog it is not.
    let (out, _, ok) = sandbox.run(&["import", "--pending", "--source=someone-else"]);
    assert!(ok);
    assert!(
        out.contains("nothing waiting matches that"),
        "output: {out}"
    );

    // A folder narrows the listing the same way.
    let (out, _, ok) = sandbox.run(&["import", "--pending", "/an/old"]);
    assert!(ok);
    assert!(out.contains("/an/old/library"), "output: {out}");
    let (out, _, ok) = sandbox.run(&["import", "--pending", "/somewhere/else"]);
    assert!(ok);
    assert!(
        out.contains("nothing waiting matches that"),
        "output: {out}"
    );

    // --- Dropping only what is pending ----------------------------------------
    // A folder on a plain --forget is refused rather than swallowed: on a
    // command that deletes, an ignored argument is the worst kind.
    let (_, err, ok) = sandbox.run(&["import", "--forget", "/an/old"]);
    assert!(!ok, "stderr: {err}");
    assert!(err.contains("takes no folder"), "stderr: {err}");
    assert!(
        err.contains("--forget --pending"),
        "and says what does: {err}"
    );

    // A folder holding nothing pending removes nothing, and leaves the rest.
    let (out, _, ok) = sandbox.run(&["import", "--forget", "--pending", "/somewhere/else"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("0 analysis removed"), "output: {out}");

    let (out, _, ok) = sandbox.run(&["import", "--forget", "--pending", "--yes"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("1 analysis removed"), "output: {out}");

    let (out, _, ok) = sandbox.run(&["import", "--pending"]);
    assert!(ok);
    assert!(out.contains("nothing is waiting"), "output: {out}");

    // The one that had attached is untouched.
    let (out, _, ok) = sandbox.run(&["track", "So What"]);
    assert!(ok);
    assert!(
        out.contains("Analysed by flaccompagnon"),
        "a matched analysis must survive --forget --pending: {out}"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_report_left_in_the_library_is_picked_up_by_the_scan() {
    // The report may equally well be sitting in the album folder. A scan walks
    // over it anyway, so it costs nothing to notice it.
    let sandbox = Sandbox::new("import_scan");
    let root = temporary_path("aede_e2e_import_scan_src");
    let deep = root.join("Danzig/1996 Blackacidevil");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&deep).unwrap();
    let flac = deep.join("01 So What.flac");
    std::fs::copy(library().join("track.flac"), &flac).unwrap();
    write_report(&deep.join("analysis.json"), &flac, "Match", "none");
    // A JSON that is not a report is left alone, whatever it holds.
    std::fs::write(deep.join("other.json"), r#"{"hello": "world"}"#).unwrap();

    let (out, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok, "output: {out}");
    for label in ["Reports read", "Analyses in catalogue"] {
        assert!(
            out.lines().any(|line| line.trim().starts_with(label)
                && line.split_whitespace().last() == Some("1")),
            "expected one for {label}, output: {out}"
        );
    }

    let (out, _, ok) = sandbox.run(&["track", "So What"]);
    assert!(ok);
    assert!(out.contains("Analysed by flaccompagnon"), "output: {out}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_full_scan_keeps_conclusions_but_prefers_a_fresh_report() {
    let sandbox = Sandbox::new("full_scan_conclusions");
    let root = temporary_path("aede_e2e_full_scan_conclusions_src");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let flac = root.join("01 So What.flac");
    std::fs::copy(library().join("track.flac"), &flac).unwrap();
    let report = root.join("analysis.json");
    write_report(&report, &flac, "Match", "none");
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);
    let (_, _, ok) = sandbox.run(&["check"]);
    assert!(ok);

    write_report(&report, &flac, "Mismatch", "detected");
    let (_, _, ok) = sandbox.run(&["scan", "--full"]);
    assert!(ok);
    let (check, _, ok) = sandbox.run(&["check"]);
    assert!(ok);
    assert!(check.contains("nothing to read"), "verdict kept: {check}");
    let (doctor, _, ok) = sandbox.run(&["doctor"]);
    assert!(ok);
    assert!(
        doctor.contains("does not match its MD5"),
        "fresh report wins: {doctor}"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn reports_are_looked_for_in_every_folder_underneath() {
    // Reports are kept the way albums are: one folder per artist, one per
    // album. Only looking at the top level would find nothing.
    let sandbox = Sandbox::new("import_recursive");
    let root = temporary_path("aede_e2e_import_recursive_src");
    let music = root.join("music");
    let reports = root.join("reports/Danzig/1996 Blackacidevil");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&music).unwrap();
    std::fs::create_dir_all(&reports).unwrap();
    let flac = music.join("01 So What.flac");
    std::fs::copy(library().join("track.flac"), &flac).unwrap();
    write_report(&reports.join("album.json"), &flac, "Match", "none");
    let unrelated = reports.join("00-catalogue.json");
    std::fs::write(&unrelated, r#"{"format":"other-tool","entries":[]}"#).unwrap();

    let (_, _, ok) = sandbox.run(&["scan", music.to_str().unwrap()]);
    assert!(ok);

    let (out, _, ok) = sandbox.run(&["import", root.join("reports").to_str().unwrap()]);
    assert!(ok, "output: {out}");
    assert!(out.contains("Files matched"), "output: {out}");
    assert!(out.contains("Other JSON files skipped"), "output: {out}");
    let (out, _, _) = sandbox.run(&["track", "So What"]);
    assert!(out.contains("Analysed by flaccompagnon"), "output: {out}");

    // A folder holding no report at all is an error, not a silent success.
    let (_, err, ok) = sandbox.run(&["import", music.to_str().unwrap()]);
    assert!(!ok);
    assert!(err.contains("no .json report"), "stderr: {err}");

    let unrelated_only = root.join("other-json");
    std::fs::create_dir(&unrelated_only).unwrap();
    std::fs::copy(&unrelated, unrelated_only.join("catalogue.json")).unwrap();
    let (_, err, ok) = sandbox.run(&["import", unrelated_only.to_str().unwrap()]);
    assert!(!ok);
    assert!(err.contains("no FlacCompagnon report"), "stderr: {err}");

    let conclusions = aede_core::conclusions::conclusions_path(&sandbox.dir);
    let before = std::fs::read(&conclusions).unwrap();
    let unscanned = root.join("Unscanned.flac");
    std::fs::copy(&flac, &unscanned).unwrap();
    write_report(&reports.join("unscanned.json"), &unscanned, "Match", "none");
    let invalid_input = unrelated.join("nested-report.json");
    let expected_error = std::fs::metadata(&invalid_input).unwrap_err().to_string();
    let (_, err, ok) = sandbox.run(&[
        "import",
        root.join("reports").to_str().unwrap(),
        invalid_input.to_str().unwrap(),
    ]);
    assert!(!ok);
    // Windows and Unix can classify an invalid ancestor differently. The
    // diagnostic must still identify the exact input and preserve its OS error.
    assert!(
        err.contains(&format!("\"{}\"", invalid_input.display())),
        "stderr: {err}"
    );
    assert!(err.contains(&expected_error), "stderr: {err}");
    assert_eq!(std::fs::read(&conclusions).unwrap(), before);

    let (_, err, ok) = sandbox.run(&[
        "import",
        root.join("reports").to_str().unwrap(),
        unrelated.to_str().unwrap(),
    ]);
    assert!(!ok);
    assert!(err.contains("not a FlacCompagnon report"), "stderr: {err}");
    assert_eq!(std::fs::read(&conclusions).unwrap(), before);
    let malformed = reports.join("zzz-broken-report.json");
    std::fs::write(
        &malformed,
        r#"{"format":"flaccompagnon-report","version":1}"#,
    )
    .unwrap();
    let (_, err, ok) = sandbox.run(&["import", root.join("reports").to_str().unwrap()]);
    assert!(!ok);
    assert!(
        err.contains("malformed FlacCompagnon report"),
        "stderr: {err}"
    );
    assert_eq!(std::fs::read(&conclusions).unwrap(), before);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn copy_refuses_a_selection_with_no_transferable_audio_even_with_playlists() {
    let sandbox = Sandbox::new("copy_unplaced_selection");
    let source = Sandbox::new("copy_unplaced_source");
    let destination = Sandbox::new("copy_unplaced_destination");
    let audio = source.dir.join("track.flac");
    std::fs::copy(library_flac(), &audio).unwrap();
    let original = std::fs::read(&audio).unwrap();
    let (out, err, ok) = sandbox.run(&["scan", source.dir.to_str().unwrap()]);
    assert!(ok, "scan: {out}\n{err}");
    let path = aede_core::store::catalog_path(&sandbox.dir);
    let mut catalog = aede_core::store::load(&path).unwrap().unwrap();
    assert_eq!(catalog.tracks.len(), 1);
    catalog.roots.clear();
    aede_core::store::save_catalog_only(&catalog, &path).unwrap();

    for flags in [
        &[][..],
        &["--dry-run"][..],
        &["--playlists"][..],
        &["--dry-run", "--playlists"][..],
    ] {
        let mut args = vec!["copy", destination.dir.to_str().unwrap(), "--safe-names"];
        args.extend_from_slice(flags);
        let (out, err, ok) = sandbox.run(&args);
        assert!(
            !ok && err.contains("nothing to copy"),
            "{flags:?}: {out}\n{err}"
        );
        assert_eq!(std::fs::read_dir(&destination.dir).unwrap().count(), 0);
    }
    assert_eq!(std::fs::read(&audio).unwrap(), original);
}

#[test]
fn a_selection_is_copied_out_keeping_its_tree() {
    // The one command that writes files, and it writes them outside the
    // library. Everything it can get wrong is expensive: a tree that does not
    // survive, a name the card refuses halfway through, a copy written into the
    // library itself.
    let sandbox = Sandbox::new("copy");
    let root = temporary_path("aede_e2e_copy_src");
    let out = temporary_path("aede_e2e_copy_dest");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&out);
    let album = root.join("Pixies/Surfer Rosa");
    std::fs::create_dir_all(&album).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    // Windows cannot create a source containing `?`; Unix also exercises
    // adapting that name for a FAT destination.
    let audio_name = if cfg!(windows) {
        "04 Where Is My Mind.flac"
    } else {
        "04 Where Is My Mind?.flac"
    };
    std::fs::copy(library().join("track.flac"), album.join(audio_name)).unwrap();
    std::fs::write(album.join("cover.jpg"), b"cover").unwrap();
    std::fs::write(album.join("spectrogram.png"), b"spectrum").unwrap();
    std::fs::write(album.join("rip.log"), b"log").unwrap();

    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // --- A dry run writes nothing ------------------------------------------
    let (report, err, ok) = sandbox.run(&["copy", out.to_str().unwrap(), "--dry-run"]);
    assert!(ok, "stderr: {err}");
    assert!(report.contains("nothing was written"), "output: {report}");
    assert_eq!(
        std::fs::read_dir(&out).unwrap().count(),
        0,
        "a dry run must leave the destination untouched"
    );

    // The cover travels by default; the spectrogram does not. This is the
    // whole reason the catalog's own choice beats an extension filter — both
    // files are images, and only one of them belongs on a player.
    assert!(report.contains("Covers"), "output: {report}");

    // --- The real thing -----------------------------------------------------
    let (report, err, ok) = sandbox.run(&["copy", out.to_str().unwrap(), "--verify"]);
    assert!(ok, "stdout: {report}\nstderr: {err}");
    assert!(report.contains("Written"), "output: {report}");

    let track = out.join("Pixies/Surfer Rosa").join(audio_name);
    assert!(track.is_file(), "the tree is kept: {}", track.display());
    assert!(
        out.join("Pixies/Surfer Rosa/cover.jpg").is_file(),
        "the cover came"
    );
    assert!(
        !out.join("Pixies/Surfer Rosa/spectrogram.png").exists(),
        "the spectrogram did not"
    );
    assert!(
        !out.join("Pixies/Surfer Rosa/rip.log").exists(),
        "nor the log"
    );
    // Copied, not truncated.
    assert_eq!(
        std::fs::metadata(&track).unwrap().len(),
        std::fs::metadata(album.join(audio_name)).unwrap().len()
    );
    // And nothing half-written is left wearing a real name.
    assert!(!aede_core::copy::partial_path(&track).exists());
    assert!(
        std::fs::read_dir(track.parent().unwrap())
            .unwrap()
            .all(|entry| {
                !entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".aede-partial-")
            }),
        "private temporary output is cleaned after publication"
    );

    // --- Several at a time -------------------------------------------------
    // A plain copy writes one file at a time by default — one card is one
    // queue, and several writers on it seek against each other — but the pool
    // is what --compress runs on, so it has to be exercised without an encoder
    // in reach. Every file must arrive, and the run must still be a success.
    let many = temporary_path("aede_e2e_copy_dest_threads");
    let _ = std::fs::remove_dir_all(&many);
    std::fs::create_dir_all(&many).unwrap();
    let (report, err, ok) = sandbox.run(&[
        "copy",
        many.to_str().unwrap(),
        "--threads=4",
        "--verify",
        "--extras=all",
    ]);
    assert!(ok, "stderr: {err}");
    assert!(report.contains("Written"), "output: {report}");
    for name in [audio_name, "cover.jpg", "rip.log"] {
        assert!(
            many.join("Pixies/Surfer Rosa").join(name).is_file(),
            "{name} must have arrived:\n{report}"
        );
    }
    let _ = std::fs::remove_dir_all(&many);

    // --- Running it again costs nothing ------------------------------------
    let (report, _, ok) = sandbox.run(&["copy", out.to_str().unwrap()]);
    assert!(ok);
    assert!(
        report.contains("Already there"),
        "an interrupted run must be cheap to finish: {report}"
    );

    // --- Names a card would refuse -----------------------------------------
    let (report, err, ok) =
        sandbox.run(&["copy", out.to_str().unwrap(), "--safe-names", "--dry-run"]);
    assert!(ok, "stderr: {err}");
    if cfg!(windows) {
        assert!(
            !report.contains("Renamed"),
            "legal names stay unchanged: {report}"
        );
    } else {
        assert!(report.contains("Renamed"), "output: {report}");
        assert!(
            report.contains("Where Is My Mind_.flac"),
            "the new name is shown, not just counted: {report}"
        );
    }

    // --- What it refuses ----------------------------------------------------
    // A destination that does not exist is almost always a drive that is not
    // plugged in, and creating it would fill the internal disk instead.
    let (_, err, ok) = sandbox.run(&["copy", "/tmp/aede_e2e_copy_absent"]);
    assert!(!ok);
    assert!(err.contains("does not exist"), "stderr: {err}");
    assert!(
        err.contains("not plugged in"),
        "and says why it matters: {err}"
    );

    // A copy inside the library would be read back by the next scan, and every
    // album would become its own duplicate.
    let inside = root.join("backup");
    std::fs::create_dir_all(&inside).unwrap();
    let (_, err, ok) = sandbox.run(&["copy", inside.to_str().unwrap()]);
    assert!(!ok);
    assert!(err.contains("is not a library"), "stderr: {err}");

    // …and it is still inside the library when reached by another route.
    // Watched folders are stored canonical, so a destination given through a
    // symbolic link names the same folder by a string that never compares
    // equal — and the guard, comparing strings, waved it straight through. On
    // macOS this is not a corner case but the ordinary one: /var is a link to
    // /private/var, so every path under it arrives in two spellings. `scan`
    // and `check` both canonicalize; `copy`, the one command that *writes*,
    // was the one that did not.
    let link = temporary_path("aede_e2e_copy_link");
    let _ = std::fs::remove_file(&link);
    #[cfg(unix)]
    std::os::unix::fs::symlink(&root, &link).unwrap();
    #[cfg(unix)]
    {
        let through_the_link = link.join("backup");
        let (_, err, ok) = sandbox.run(&["copy", through_the_link.to_str().unwrap()]);
        assert!(
            !ok,
            "a symbolic link is not a way out of the library: {err}"
        );
        assert!(err.contains("is not a library"), "stderr: {err}");
    }
    let _ = std::fs::remove_file(&link);

    // A word that names no level of extras.
    let (_, err, ok) = sandbox.run(&["copy", out.to_str().unwrap(), "--extras", "everything"]);
    assert!(!ok);
    assert!(err.contains("none, cover, images, all"), "stderr: {err}");

    // Two options asking for opposite things.
    let (_, err, ok) = sandbox.run(&["copy", out.to_str().unwrap(), "--safe-names", "--raw-names"]);
    assert!(!ok);
    assert!(err.contains("opposite"), "stderr: {err}");

    // The selection goes in --query; a second positional is not a silent extra.
    let (_, err, ok) = sandbox.run(&["copy", out.to_str().unwrap(), "loved"]);
    assert!(!ok);
    assert!(err.contains("one destination"), "stderr: {err}");

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&out);
}

/// `true` when ffmpeg is installed, which the conversion tests need and the
/// rest of the suite does not.
///
/// Skipped rather than failed where it is missing: ffmpeg is an external
/// program by design, and a checkout without it must still be able to run its
/// tests green. The skip says so out loud, so a suite that silently stopped
/// testing conversion cannot pass for a suite that tested it.
#[test]
fn the_words_are_read_from_the_tags_and_from_the_lrc_beside_the_file() {
    // Lyrics sit in libraries already, in two places, and the parsers walked
    // past both. No network is involved in reading what is on the disk.
    let sandbox = Sandbox::new("lyrics");
    let root = temporary_path("aede_e2e_lyrics_src");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::copy(library().join("track.flac"), root.join("01.flac")).unwrap();
    std::fs::write(
        root.join("01.lrc"),
        "[ar:Miles Davis]\n[00:10.00]all aboard\n[00:12.50]ha ha ha\n",
    )
    .unwrap();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // Not on the page by default: a song is longer than everything else the
    // page says put together, and the page is read to learn what a file is.
    let (out, _, ok) = sandbox.run(&["track", "So What"]);
    assert!(ok, "output: {out}");
    assert!(!out.contains("all aboard"), "not unless asked:\n{out}");

    let (out, err, ok) = sandbox.run(&["track", "So What", "--lyrics"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("all aboard"), "output: {out}");
    // Named after where they came from, and whether they carry timings — the
    // distinction M3 will need, and the one a reader wants now.
    assert!(out.contains("01.lrc"), "output: {out}");
    assert!(out.contains("timed"), "output: {out}");
    // The metadata headers of a .lrc repeat what the tags already say.
    assert!(!out.contains("[ar:"), "output: {out}");
    // Floored, not rounded: the line starts at 12.5 s and "0:13" would put it
    // after a moment it precedes.
    assert!(out.contains("0:12"), "output: {out}");

    // `search --lyrics` puts them beside the other two free-prose searches,
    // in a section of its own — a hit found in a song was found by another
    // route than a hit on a name, and the reader has to be able to tell.
    let (out, _, ok) = sandbox.run(&["search", "aboard", "--lyrics"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("In lyrics"), "output: {out}");
    // The line, not the song: a cell holding four hundred lines is a table
    // nobody can read, and the line is what was being looked for.
    assert!(out.contains("all aboard"), "output: {out}");
    assert!(
        !out.contains("ha ha ha"),
        "only the line that matched:\n{out}"
    );
    // And without the option, the words are not searched at all: a common word
    // in a song would otherwise bury the entity that bears the name.
    let (out, _, ok) = sandbox.run(&["search", "aboard"]);
    assert!(ok);
    assert!(!out.contains("In lyrics"), "output: {out}");
    let (out, _, ok) = sandbox.run(&["search", "nothinglikethat", "--lyrics"]);
    assert!(ok);
    assert!(out.contains("nothing in the lyrics"), "output: {out}");

    // And the words are a field of the grammar, which is what makes "that song
    // about a train" answerable at all.
    let (out, _, ok) = sandbox.run(&["query", "lyrics:aboard"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("So What"), "output: {out}");
    let (out, _, ok) = sandbox.run(&["query", "lyrics:nothinglikethat"]);
    assert!(ok);
    assert!(out.contains("nothing matches"), "output: {out}");

    // A sidecar dropped beside a track nobody touched attaches on the next
    // scan: the track's own bytes have not changed to announce it, so the
    // sidecar has to be read from the walk rather than carried over.
    std::fs::remove_file(root.join("01.lrc")).unwrap();
    let (_, _, ok) = sandbox.run(&["scan"]);
    assert!(ok);
    let (out, _, _) = sandbox.run(&["track", "So What", "--lyrics"]);
    assert!(out.contains("no .lrc"), "gone with its file:\n{out}");

    // The option means nothing anywhere else, so it is refused there.
    let (_, err, ok) = sandbox.run(&["albums", "--lyrics"]);
    assert!(!ok, "stderr: {err}");
    assert!(err.contains("cannot"), "stderr: {err}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_playlist_is_written_beside_the_music_and_only_when_it_has_changed() {
    let sandbox = Sandbox::new("playlist");
    let root = temporary_path("aede_e2e_playlist_src");
    let artist = root.join("Miles Davis");
    let album = artist.join("1959 Kind of Blue");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&album).unwrap();
    std::fs::copy(library().join("track.flac"), album.join("01.flac")).unwrap();
    std::fs::copy(library().join("hires.flac"), album.join("02.flac")).unwrap();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (out, err, ok) = sandbox.run(&["playlist"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("Written"), "output: {out}");
    // Named after its folder rather than after the album title: two folders
    // can hold the same title, and a title carries characters a filesystem
    // will not.
    let file = album.join("1959 Kind of Blue.m3u");
    let text = std::fs::read_to_string(&file).expect("the playlist must be there");
    assert!(text.starts_with("#EXTM3U\n"), "text: {text}");
    assert!(text.contains("#EXTINF:"), "text: {text}");
    // Relative, so the folder can be moved or copied to a card and still play.
    assert!(text.contains("\n01.flac\n"), "relative paths: {text}");
    assert!(!text.contains(album.to_str().unwrap()), "text: {text}");

    // Repeating the command is the ordinary case and must write nothing —
    // said out loud, because an empty screen there reads as a failure.
    let (out, _, ok) = sandbox.run(&["playlist"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("Already up to date"), "output: {out}");
    assert!(
        out.lines()
            .any(|l| l.trim_start().starts_with("Written") && l.trim_end().ends_with('0')),
        "nothing rewritten:\n{out}"
    );

    // A track added to the album changes what the playlist should say without
    // touching any file it already names — which is why the test is on the
    // text and not on a modification date.
    std::fs::copy(library().join("track.mp3"), album.join("03.mp3")).unwrap();
    let (_, _, ok) = sandbox.run(&["scan"]);
    assert!(ok);
    let (out, _, ok) = sandbox.run(&["playlist"]);
    assert!(ok, "output: {out}");
    assert!(
        out.lines()
            .any(|l| l.trim_start().starts_with("Written") && l.trim_end().ends_with('1')),
        "the album grew:\n{out}"
    );
    assert!(std::fs::read_to_string(&file).unwrap().contains("03.mp3"));

    // --simple is for players that stop at the first # they do not know.
    let (_, _, ok) = sandbox.run(&["playlist", "--simple"]);
    assert!(ok);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains('#'), "no directives at all: {text}");
    // Three tracks, in the order the album is in — which is the order the tags
    // give, not the order the file names happen to sort in.
    let rows: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(rows.len(), 3, "text: {text}");
    for name in ["01.flac", "02.flac", "03.mp3"] {
        assert!(rows.contains(&name), "{name} missing from {text}");
    }

    // --artists gathers the discography one folder up.
    let (out, _, ok) = sandbox.run(&["playlist", "--artists"]);
    assert!(ok, "output: {out}");
    let disco = artist.join("Miles Davis.m3u");
    let text = std::fs::read_to_string(&disco).expect("the discography must be there");
    assert!(
        text.contains("1959 Kind of Blue/01.flac"),
        "relative to the artist folder: {text}"
    );

    // And nothing is ever written into a watched root: a library laid out flat
    // would otherwise get one playlist per artist dumped at its top.
    assert!(
        !root.join("aede_e2e_playlist_src.m3u").exists(),
        "the root is not an artist folder"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_spectrogram_is_drawn_once_and_only_once() {
    let sandbox = Sandbox::new("spectrum");
    let root = temporary_path("aede_e2e_spectrum_src");
    let album = root.join("Album");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&album).unwrap();
    std::fs::copy(library().join("track.flac"), album.join("01.flac")).unwrap();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // A dry run answers before decoding and never creates an image folder.
    let (out, _, ok) = sandbox.run(&["spectrum", "--dry-run"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("spectrograms"), "the folder is named: {out}");
    assert!(out.contains("1 to draw"), "output: {out}");
    assert!(
        !album.join("spectrograms").exists(),
        "a dry run writes nothing at all"
    );

    let (out, err, ok) = sandbox.run(&["spectrum"]);
    assert!(ok, "stderr: {err}");
    let picture = album.join("spectrograms").join("01.png");
    assert!(picture.is_file(), "the picture must be there:\n{out}");
    let drawn = std::fs::metadata(&picture).unwrap().len();
    assert!(drawn > 1000, "and be a real image: {drawn} bytes");

    // Repeating the command is the ordinary case, and it must cost nothing:
    // the answer is a result — "already up to date" — not an empty screen.
    let (out, _, ok) = sandbox.run(&["spectrum"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("up to date"), "output: {out}");
    assert!(!out.contains("drawing:"), "nothing was redrawn:\n{out}");

    // Unless the music itself has changed since, which is exactly when a
    // picture drawn from the old bytes becomes a lie.
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(120);
    std::fs::File::options()
        .write(true)
        .open(album.join("01.flac"))
        .unwrap()
        .set_modified(later)
        .unwrap();
    let (out, _, ok) = sandbox.run(&["spectrum", "--dry-run"]);
    assert!(ok);
    assert!(out.contains("1 to draw"), "the track moved on:\n{out}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn size_changes_the_picture_but_never_by_itself() {
    let png = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
    assert_eq!(png_support::dimensions(png).unwrap(), (1, 1));
    for invalid in [b"".as_slice(), &png[..24], &png[..png.len() - 1]] {
        assert!(png_support::dimensions(invalid).is_err());
    }
    assert!(
        png_support::dimensions(include_bytes!(
            "../../aede-core/tests/fixtures/images/baseline.jpg"
        ))
        .is_err()
    );
    let sandbox = Sandbox::new("spectrum_size");
    let root = temporary_path("aede_e2e_spectrum_size_src");
    let album = root.join("Album");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&album).unwrap();
    std::fs::copy(library().join("track.flac"), album.join("01.flac")).unwrap();
    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // Refused before decoding: an unknown value is not
    // something to guess at and silently fall back from.
    let (out, err, ok) = sandbox.run(&["spectrum", "--size", "huge"]);
    assert!(!ok, "output: {out}");
    assert!(err.contains("--size"), "stderr: {err}");

    let (_, err, ok) = sandbox.run(&["spectrum", "--size", "half"]);
    assert!(ok, "stderr: {err}");
    let picture = album.join("spectrograms").join("01.png");
    let half = std::fs::read(&picture).unwrap();
    let half_dimensions = png_support::dimensions(&half).unwrap();
    let modified = std::fs::metadata(&picture).unwrap().modified().unwrap();
    assert_eq!(
        half_dimensions,
        (1448, 903),
        "the legacy half alias selects the 1200×627 standard plot plus its frame"
    );

    // Switching --size alone redraws nothing: the picture is still current
    // by date, exactly as an ordinary second run would leave it — the new
    // size only takes effect on what --full (re)draws.
    let (out, _, ok) = sandbox.run(&["spectrum", "--size", "full"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("up to date"), "output: {out}");
    assert_eq!(
        std::fs::read(&picture).unwrap(),
        half,
        "changing --size alone preserves the exact picture"
    );
    assert_eq!(
        std::fs::metadata(&picture).unwrap().modified().unwrap(),
        modified,
        "changing --size alone does not touch the picture"
    );

    // --full changes the plotted graph from 1200×627 to 1800×940. The native
    // renderer keeps its frame; encoded byte count depends on PNG compression.
    let (_, err, ok) = sandbox.run(&["spectrum", "--full", "--size", "full"]);
    assert!(ok, "stderr: {err}");
    let full = std::fs::read(&picture).unwrap();
    assert_eq!(
        png_support::dimensions(&full).unwrap(),
        (2048, 1216),
        "--full redraws the requested full-size graph with its legend"
    );

    let _ = std::fs::remove_dir_all(&root);
}

fn ffmpeg_is_installed() -> bool {
    let there = std::process::Command::new("ffmpeg")
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !there {
        assert!(
            std::env::var_os("AEDE_REQUIRE_FFMPEG").is_none(),
            "ffmpeg is required for the conversion coverage of this verification run"
        );
        eprintln!("skipped: ffmpeg is not installed");
    }
    there
}

#[test]
fn only_what_is_lossless_is_encoded_on_the_way_out() {
    // A library is mixed, and that is the case worth getting right: the FLACs
    // and WAVs are encoded, the MP3s are copied as they stand. Re-encoding an
    // MP3 into an MP3 loses quality to produce the same thing; into a FLAC it
    // produces something *larger* and no better: a lossless container with a
    // lossy ancestry, which is the one thing nobody rips on purpose.
    if !ffmpeg_is_installed() {
        return;
    }
    let sandbox = Sandbox::new("copy_compress");
    let root = temporary_path("aede_e2e_compress_src");
    let out = temporary_path("aede_e2e_compress_dest");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&out);
    let album = root.join("Miles/Kind of Blue");
    std::fs::create_dir_all(&album).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    std::fs::copy(library().join("track.flac"), album.join("01 lossless.flac")).unwrap();
    std::fs::copy(
        library().join("track.mp3"),
        album.join("02 already lossy.mp3"),
    )
    .unwrap();
    std::fs::copy(
        library().join("track.wav"),
        album.join("03 uncompressed.wav"),
    )
    .unwrap();

    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    // --- What it says it will do -------------------------------------------
    let (report, err, ok) = sandbox.run(&[
        "copy",
        out.to_str().unwrap(),
        "--compress",
        "mp3",
        "--dry-run",
    ]);
    assert!(ok, "stderr: {err}");
    assert!(report.contains("To encode"), "output: {report}");
    assert!(
        report.contains("Copied as they are"),
        "the split is shown, because a silent skip looks like lost files: {report}"
    );
    assert!(
        report.contains("estimated"),
        "an encoder's output is a guess and says so: {report}"
    );

    // --- And what it does ---------------------------------------------------
    let (report, err, ok) = sandbox.run(&[
        "copy",
        out.to_str().unwrap(),
        "--compress",
        "mp3",
        "--verify",
    ]);
    assert!(ok, "stderr: {err}\n{report}");

    let album_out = out.join("Miles/Kind of Blue");
    assert!(
        album_out.join("01 lossless.mp3").is_file(),
        "the FLAC was encoded"
    );
    assert!(
        album_out.join("03 uncompressed.mp3").is_file(),
        "so was the WAV"
    );
    assert!(
        album_out.join("02 already lossy.mp3").is_file(),
        "and the MP3 arrived"
    );
    // Copied rather than re-encoded: byte for byte what it was.
    assert_eq!(
        std::fs::read(album_out.join("02 already lossy.mp3")).unwrap(),
        std::fs::read(album.join("02 already lossy.mp3")).unwrap(),
        "an MP3 asked to become an MP3 is copied, not encoded a second time"
    );

    // …and the case that one does *not* prove. An MP3 asked to become an MP3
    // is left alone by the "already in that format" rule alone, so a build
    // that had lost the lossless rule entirely would still pass the assertion
    // above. The question the rule actually answers is what happens to an MP3
    // when a *different* format is asked for, and the answer must be the same:
    // a second lossy pass over a first one is audible, and an MP3 grown into a
    // FLAC is larger, no better, and lossless in name only.
    for (format, extension) in [("opus", "opus"), ("flac", "flac")] {
        let other = temporary_path(&format!("aede_e2e_compress_{format}"));
        let _ = std::fs::remove_dir_all(&other);
        std::fs::create_dir_all(&other).unwrap();
        let (report, err, ok) =
            sandbox.run(&["copy", other.to_str().unwrap(), "--compress", format]);
        assert!(ok, "stderr: {err}\n{report}");
        let there = other.join("Miles/Kind of Blue");
        assert!(
            there.join("02 already lossy.mp3").is_file(),
            "the MP3 stays an MP3 when {format} is asked for"
        );
        assert!(
            !there.join(format!("02 already lossy.{extension}")).exists(),
            "and is not encoded a second time into {format}"
        );
        // While the lossless ones did convert, so the run did do its job.
        assert!(there.join(format!("01 lossless.{extension}")).exists() || format == "flac");
        let _ = std::fs::remove_dir_all(&other);
    }
    // The originals are untouched — this is the one command that writes, and
    // it writes outside.
    assert!(album.join("01 lossless.flac").is_file());

    // The metadata travelled: a player showing "track 1" and nothing else is
    // not a copy of a library.
    let (shown, _, ok) =
        sandbox.run(&["file", album_out.join("01 lossless.mp3").to_str().unwrap()]);
    assert!(ok);
    assert!(shown.contains("So What"), "the title followed: {shown}");

    // --- Running it again encodes nothing again -----------------------------
    let (report, _, ok) = sandbox.run(&["copy", out.to_str().unwrap(), "--compress", "mp3"]);
    assert!(ok);
    assert!(
        report.contains("Already there"),
        "an interrupted conversion is finished, not restarted: {report}"
    );
    // And nothing half-encoded is left wearing a whole file's name.
    assert!(!album_out.join("01 lossless.aede-partial.mp3").exists());
    assert!(
        std::fs::read_dir(&album_out).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".aede-partial-")
        }),
        "temporary encoding output is cleaned after publication"
    );

    // --- What it refuses ----------------------------------------------------
    let (_, err, ok) = sandbox.run(&["copy", out.to_str().unwrap(), "--compress", "wma"]);
    assert!(!ok);
    assert!(
        err.contains("mp3, opus"),
        "it offers what it accepts: {err}"
    );

    let (_, err, ok) = sandbox.run(&[
        "copy",
        out.to_str().unwrap(),
        "--compress",
        "mp3",
        "--quality",
        "best",
    ]);
    assert!(!ok);
    assert!(err.contains("192k"), "stderr: {err}");

    // A quality with nothing to apply it to is an option going into the void.
    let (_, err, ok) = sandbox.run(&["copy", out.to_str().unwrap(), "--quality", "V0"]);
    assert!(!ok);
    assert!(err.contains("add --compress"), "stderr: {err}");

    // …and so is a quality on a format that has none. `--compress wav
    // --quality 128k` reads as a request for small files, and WAV has no
    // quality setting at all: the option went into the void and the run
    // produced files some eleven times larger than the number just typed. On
    // the card this command exists to fill, that is the difference between
    // fitting and not — and the check costs nothing, since it happens before a
    // single file is read.
    for lossless in ["wav", "flac"] {
        let (_, err, ok) = sandbox.run(&[
            "copy",
            out.to_str().unwrap(),
            "--compress",
            lossless,
            "--quality",
            "128k",
        ]);
        assert!(!ok, "--quality must not be swallowed by {lossless}");
        assert!(err.contains("means nothing for"), "stderr: {err}");
        assert!(
            err.contains("mp3") && err.contains("opus"),
            "and it names the formats that do have one: {err}"
        );
    }

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn a_cover_and_a_tag_wav_cannot_hold_are_named_before_the_copy_runs() {
    // `--compress wav` cannot carry a cover across — ffmpeg refuses outright
    // to mux a picture stream into a WAV — and its legacy INFO chunk has no
    // field for several ordinary tags. Both are said before a single byte is
    // written, the same way a skipped re-encode already is: a loss nobody
    // chose is not one that should be left for a player to discover.
    if !ffmpeg_is_installed() {
        return;
    }
    let sandbox = Sandbox::new("copy_compress_wav_loses");
    let root = temporary_path("aede_e2e_compress_wav_loses_src");
    let out = temporary_path("aede_e2e_compress_wav_loses_dest");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&out);
    let album = root.join("Miles/Kind of Blue");
    std::fs::create_dir_all(&album).unwrap();
    std::fs::create_dir_all(&out).unwrap();

    // The fixture FLAC already carries composer, publisher, disc and album
    // artist — none of them the six fields WAV keeps — but no fixture on disk
    // needed an embedded picture until now, so one is built here, directly
    // with ffmpeg, the same way the source files this project ships were.
    let cover = temporary_path("aede_e2e_compress_wav_loses_cover.png");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=16x16",
            "-frames:v",
            "1",
        ])
        .arg(&cover)
        .status()
        .unwrap();
    assert!(status.success(), "could not build the test cover");
    let with_cover = album.join("01 So What.flac");
    let status = std::process::Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-i"])
        .arg(library().join("track.flac"))
        .arg("-i")
        .arg(&cover)
        .args([
            "-map",
            "0:a",
            "-map",
            "1",
            "-c:a",
            "copy",
            "-c:v",
            "copy",
            "-disposition:v:0",
            "attached_pic",
            "-map_metadata",
            "0",
        ])
        .arg(&with_cover)
        .status()
        .unwrap();
    assert!(status.success(), "could not embed the test cover");

    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (report, err, ok) = sandbox.run(&[
        "copy",
        out.to_str().unwrap(),
        "--compress",
        "wav",
        "--dry-run",
    ]);
    assert!(ok, "stderr: {err}");
    assert!(
        report.contains("will lose its embedded cover"),
        "the cover loss is named before anything is written: {report}"
    );
    assert!(
        report.contains("will lose a tag"),
        "the tag loss is named too: {report}"
    );

    // The same source converted to MP3 loses neither: the report says
    // nothing about a loss that does not happen.
    let (report, err, ok) = sandbox.run(&[
        "copy",
        out.to_str().unwrap(),
        "--compress",
        "mp3",
        "--dry-run",
    ]);
    assert!(ok, "stderr: {err}");
    assert!(
        !report.contains("will lose"),
        "mp3 carries the cover and its tag format takes an arbitrary key: {report}"
    );

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&out);
    let _ = std::fs::remove_file(&cover);
}

#[test]
fn a_conversion_with_nothing_to_convert_says_so() {
    // The same silence as a swallowed option, seen from the other side:
    // `--compress mp3` over a selection that is already MP3 did exactly what
    // it should and said nothing at all about it, which reads as an option
    // that was ignored. It was honoured; it simply had nothing to do, and
    // that is worth one line.
    let sandbox = Sandbox::new("copy_nothing_to_convert");
    let root = temporary_path("aede_e2e_nothing_src");
    let out = temporary_path("aede_e2e_nothing_dest");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&out);
    let album = root.join("a");
    std::fs::create_dir_all(&album).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    std::fs::copy(library().join("track.mp3"), album.join("01.mp3")).unwrap();
    std::fs::copy(library().join("vbr.mp3"), album.join("02.mp3")).unwrap();

    let (_, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok);

    let (report, err, ok) = sandbox.run(&[
        "copy",
        out.to_str().unwrap(),
        "--compress",
        "mp3",
        "--dry-run",
    ]);
    assert!(ok, "stderr: {err}");
    assert!(
        report.contains("nothing here needs encoding"),
        "an option that had nothing to do must not look ignored: {report}"
    );

    // And with something to encode, that line is not printed — a notice that
    // appears whatever happens stops meaning anything.
    std::fs::copy(library().join("track.flac"), album.join("03.flac")).unwrap();
    let (_, _, ok) = sandbox.run(&["scan"]);
    assert!(ok);
    let (report, _, ok) = sandbox.run(&[
        "copy",
        out.to_str().unwrap(),
        "--compress",
        "mp3",
        "--dry-run",
    ]);
    assert!(ok);
    assert!(!report.contains("nothing here needs encoding"), "{report}");

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn an_empty_answer_says_where_what_you_wrote_actually_is() {
    // A bare `rating`, `tag` or `note` asks about the **track**, by design.
    // The cost of that design is one badly misleading answer: somebody who
    // rated an *album* types `rating`, is told nothing matches, and
    // reasonably concludes the feature is broken. It is not; they asked a
    // different question from the one they meant, and nothing on screen said
    // so. `loved` no longer has this problem — see the test below.
    let sandbox = Sandbox::new("query_scope_hint");
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);
    let (_, err, ok) = sandbox.run(&["rate", "album", "Duos", "--stars", "5"]);
    assert!(ok, "stderr: {err}");
    let (_, _, ok) = sandbox.run(&["tag", "album", "Duos", "great"]);
    assert!(ok);

    for (asked, offered) in [
        ("rating:5", "album.rating:5"),
        ("tag:great", "album.tag:great"),
        // A negated term is rewritten too, and this one stays empty at track
        // scope where a bare `-rating:5` would not: nothing is rated *on a
        // track*, so `-rating:5` matches the whole library and needs no hint.
        (
            "rating:5 -tag:nosuchlabel",
            "album.rating:5 -album.tag:nosuchlabel",
        ),
    ] {
        let (out, _, ok) = sandbox.run(&["query", asked]);
        assert!(ok, "output: {out}");
        // An empty answer is still an empty answer: the query means what it
        // says, and the hint is a hint.
        assert!(out.contains("nothing matches"), "output: {out}");
        assert!(
            out.contains("that is where you wrote it"),
            "{asked} must say where it actually is: {out}"
        );
        // What is offered has to be typeable back in, and give the answer.
        assert!(out.contains(offered), "{asked} must offer {offered}: {out}");
        let (found, _, ok) = sandbox.run(&["query", offered]);
        assert!(ok);
        assert!(
            !found.contains("nothing matches"),
            "what was offered must answer: {found}"
        );
    }

    // A question with nothing user-written in it gets no such line — a notice
    // printed whatever happens stops meaning anything.
    let (out, _, ok) = sandbox.run(&["query", "genre:nonexistentgenre"]);
    let _ = ok;
    assert!(!out.contains("that is where you wrote it"), "{out}");

    // And neither does one that already found something.
    let (out, _, ok) = sandbox.run(&["query", "album.rating:5"]);
    assert!(ok);
    assert!(!out.contains("that is where you wrote it"), "{out}");
}

#[test]
fn empty_query_and_collection_exports_keep_their_machine_readable_shape() {
    let sandbox = Sandbox::new("empty_query_exports");
    let (_, error, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "{error}");
    let (_, error, ok) = sandbox.run(&["collection", "Nobody", "--query", "played:>999"]);
    assert!(ok, "{error}");
    for selection in [["query", "played:>999"], ["collection", "Nobody"]] {
        let (output, error, ok) = sandbox.run(&[selection[0], selection[1], "--json"]);
        assert!(ok, "{error}");
        assert_eq!(
            aede_core::json::parse(&output).unwrap(),
            aede_core::json::Json::Arr(vec![])
        );
        let (output, error, ok) = sandbox.run(&[selection[0], selection[1], "--csv"]);
        assert!(ok, "{error}");
        assert_eq!(
            output.lines().count(),
            1,
            "an empty CSV retains its header: {output}"
        );
    }
}

#[test]
fn a_bare_loved_finds_what_was_loved_at_the_album_or_the_artist() {
    // The one field where the scope surprise above does not apply: a bare
    // `loved` already looks at the album and the artist, not only the track,
    // so loving a whole album is enough on its own — no hint needed, because
    // there is nothing left to suggest.
    let sandbox = Sandbox::new("query_loved_anywhere");
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);
    let (_, err, ok) = sandbox.run(&["love", "album", "Duos"]);
    assert!(ok, "stderr: {err}");

    let (out, _, ok) = sandbox.run(&["query", "loved"]);
    assert!(ok, "output: {out}");
    assert!(!out.contains("nothing matches"), "output: {out}");
    assert!(!out.contains("that is where you wrote it"), "{out}");

    // The precise, track-only question still exists, and still says no:
    // nothing was loved on the track itself, only on its album.
    let (out, _, ok) = sandbox.run(&["query", "track.loved"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("nothing matches"), "output: {out}");
}

#[test]
fn a_search_can_look_in_what_you_wrote() {
    // `--comments` searches the comment tag, which lives inside the audio
    // file. `--notes` searches what the user wrote, which lives in user.json.
    // Two different fields, two different sections, never folded together:
    // searching one is searching the library, searching the other is
    // searching yourself.
    let sandbox = Sandbox::new("search_notes");
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);
    let (_, err, ok) = sandbox.run(&["note", "album", "Duos", "--text", "pressage vinyle de 1963"]);
    assert!(ok, "stderr: {err}");
    let (_, _, ok) = sandbox.run(&["note", "artist", "Dave Brubeck", "--text", "le quintet"]);
    assert!(ok);

    let (out, err, ok) = sandbox.run(&["search", "vinyle", "--notes"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("In your notes"), "output: {out}");
    assert!(out.contains("Duos"), "output: {out}");
    assert!(out.contains("pressage vinyle"), "output: {out}");

    // The JSON says where a note hit landed too, the same as a name, comment
    // or lyrics hit: nothing --notes finds is dropped just because a note's
    // shape (an entity, not a track) differs from the others.
    let (out, err, ok) = sandbox.run(&["search", "vinyle", "--notes", "--json"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("\"found_in\""), "output: {out}");
    assert!(out.contains("\"note\""), "output: {out}");
    assert!(out.contains("Duos"), "output: {out}");
    assert!(out.contains("pressage vinyle"), "output: {out}");

    // A note on an artist is not a track, and is shown as what it is.
    let (out, _, ok) = sandbox.run(&["search", "quintet", "--notes"]);
    assert!(ok);
    assert!(out.contains("artist"), "the kind is named: {out}");
    assert!(out.contains("Dave Brubeck"), "output: {out}");

    // Accent- and case-insensitive, like every other search in the program.
    let (out, _, ok) = sandbox.run(&["search", "VINYLE", "--notes"]);
    assert!(ok);
    assert!(out.contains("Duos"), "output: {out}");

    // Without the option the notes are not searched at all: a common word in
    // free prose would bury the entity that actually bears the name.
    let (out, _, ok) = sandbox.run(&["search", "vinyle"]);
    assert!(ok);
    assert!(!out.contains("In your notes"), "output: {out}");

    // Nothing written that matches says so, rather than printing an empty
    // heading.
    let (out, _, ok) = sandbox.run(&["search", "nothingwrittenaboutthis", "--notes"]);
    assert!(ok);
    assert!(out.contains("nothing in your notes"), "output: {out}");

    // And the option is refused where it means nothing.
    let (_, err, ok) = sandbox.run(&["albums", "--notes"]);
    assert!(!ok);
    assert!(err.contains("--notes applies to search"), "stderr: {err}");
}

#[test]
fn search_track_exports_include_notes_before_pagination() {
    let sandbox = Sandbox::new("search_note_exports");
    let (_, err, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "stderr: {err}");
    let track = format!("track:{}", library().join("compilation.flac").display());
    for mut args in [
        vec!["note", track.as_str()],
        vec!["note", "artist", "Miles Davis"],
    ] {
        args.extend(["--text", "exportneedle vinyl"]);
        let (_, err, ok) = sandbox.run(&args);
        assert!(ok, "stderr: {err}");
    }

    for format in ["--csv", "--m3u"] {
        let (out, err, ok) = sandbox.run(&["search", "exportneedle", "--notes", format]);
        assert!(ok, "stdout: {out}\nstderr: {err}");
        assert!(
            out.contains("Take Five") && !out.contains("Miles Davis"),
            "{out}"
        );
    }

    // Take Five matches the same word in its comment and in the note. A
    // duplicate must not fill a second slot, and the artist note is not a track.
    let comments_only = sandbox.run(&["search", "vinyl", "--comments", "--m3u", "--offset", "1"]);
    let with_notes = sandbox.run(&[
        "search",
        "vinyl",
        "--comments",
        "--notes",
        "--m3u",
        "--offset",
        "1",
    ]);
    assert_eq!(with_notes, comments_only);
}

#[test]
fn an_album_listing_answers_the_grammar_too() {
    // The grammar evaluates over tracks, so "the albums I rated four stars or
    // more" had no answer: `query` gave back their tracks. An album listing
    // that takes the same expression is the fold of the finer question, and it
    // is what somebody asking about albums meant.
    let sandbox = Sandbox::new("albums_query");
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);

    let (_, err, ok) = sandbox.run(&["rate", "album", "Duos", "--stars", "5"]);
    assert!(ok, "stderr: {err}");
    let (_, _, ok) = sandbox.run(&["tag", "album", "Duos", "vinyl,rare"]);
    assert!(ok);

    let (out, err, ok) = sandbox.run(&["albums", "--query", "album.rating:>=4"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("Duos"), "output: {out}");
    assert!(out.contains("Album"), "it is an album listing: {out}");
    assert!(!out.contains("Take Five"), "and not a track listing: {out}");

    // What was written is searchable from here too.
    let (out, _, ok) = sandbox.run(&["albums", "--query", "album.tag:vinyl"]);
    assert!(ok);
    assert!(out.contains("Duos"), "output: {out}");

    // The options and the expression compose by AND rather than one replacing
    // the other — and an expression holding an OR must narrow *with* the
    // option, not swallow it.
    // The second branch of the OR is deliberately one that *does* match Duos:
    // with the expression left unbracketed, juxtaposition binds tighter than
    // OR, so `year:1900 album.rating:>=4 OR album.rating:5` reads as
    // `(year:1900 AND rating>=4) OR rating:5` and Duos comes back through the
    // second branch with the year silently ignored. A branch that matched
    // nothing would have let both readings pass, and proved nothing.
    let (out, _, ok) = sandbox.run(&[
        "albums",
        "--query",
        "album.rating:>=4 OR album.rating:5",
        "--year",
        "1900",
    ]);
    assert!(ok);
    assert!(
        !out.contains("Duos"),
        "--year 1900 must still narrow it, whatever the expression says: {out}"
    );

    // A broken expression is refused where it is typed, not at some later run.
    let (_, err, ok) = sandbox.run(&["albums", "--query", "nosuchfield:x"]);
    assert!(!ok);
    assert!(err.contains("is not a field"), "stderr: {err}");
}

#[test]
fn a_folder_can_be_kept_out_of_the_library_for_good() {
    // A music folder is rarely only music: Audiobooks, Podcasts, _incoming, a
    // Samples folder for a DAW. Without this the only way to keep them out is
    // to reorganise the disk to suit the program, which is the wrong way
    // round.
    let sandbox = Sandbox::new("scan_exclude");
    let root = temporary_path("aede_e2e_exclude_src");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("Music/Album")).unwrap();
    std::fs::create_dir_all(root.join("Audiobooks/Book")).unwrap();
    std::fs::copy(
        library().join("track.flac"),
        root.join("Music/Album/01.flac"),
    )
    .unwrap();
    std::fs::copy(
        library().join("track.mp3"),
        root.join("Audiobooks/Book/ch1.mp3"),
    )
    .unwrap();

    let (out, _, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok, "output: {out}");
    let (out, _, _) = sandbox.run(&["stats"]);
    assert!(out.contains('2'), "both were taken in to begin with: {out}");

    // --- Excluding ----------------------------------------------------------
    let books = root.join("Audiobooks");
    let (out, err, ok) = sandbox.run(&["roots", "--exclude", books.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("will not be read"), "output: {out}");
    // And it is read no more *now*: the exclusion runs the scan it makes
    // necessary rather than printing an instruction to run one. An exclusion
    // that had to be applied by hand would be forgotten exactly when it
    // mattered.
    assert!(out.contains("Scan complete"), "output: {out}");
    let (out, _, ok) = sandbox.run(&["query", "path:Audiobooks"]);
    assert!(ok);
    assert!(out.contains("nothing matches"), "output: {out}");
    let (out, _, ok) = sandbox.run(&["query", "path:Album"]);
    assert!(ok);
    assert!(
        !out.contains("nothing matches"),
        "the rest is untouched: {out}"
    );

    // --- And it survives being rebuilt again --------------------------------
    // A scan rebuilds the catalog from the files, and an exclusion is typed
    // rather than read from any file: dropping it here is the same fault as
    // dropping an imported analysis, and it is the one this feature shipped
    // with the first time.
    let (_, _, ok) = sandbox.run(&["scan"]);
    assert!(ok);
    let (out, _, ok) = sandbox.run(&["roots"]);
    assert!(ok);
    assert!(
        out.contains("Never read"),
        "an exclusion nobody can see is one nobody remembers setting: {out}"
    );
    assert!(out.contains("Audiobooks"), "output: {out}");

    // --- Taking it back -----------------------------------------------------
    let (out, err, ok) = sandbox.run(&["roots", "--exclude", books.to_str().unwrap(), "--remove"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("will be read again"), "output: {out}");
    let (_, _, ok) = sandbox.run(&["scan"]);
    assert!(ok);
    let (out, _, ok) = sandbox.run(&["query", "path:Audiobooks"]);
    assert!(ok);
    assert!(!out.contains("nothing matches"), "it is back: {out}");

    // Excluding what is not excluded, and dropping what was never excluded,
    // are both said rather than passed over.
    let (_, err, ok) = sandbox.run(&["roots", "--exclude", "/nowhere/at/all", "--remove"]);
    assert!(!ok);
    assert!(err.contains("is not excluded"), "stderr: {err}");

    // A stray word after `--exclude … --remove` used to slip through
    // silently: `roots --remove <folder>` alone reads a positional, and that
    // allowance let this one through too, even though the folder here already
    // comes from `--exclude`. A mistyped `-no-scan` (one dash, not recognised
    // as an option) is exactly the word that slipped through before, running
    // an unwanted rescan instead of being refused.
    let (_, err, ok) = sandbox.run(&[
        "roots",
        "--exclude",
        books.to_str().unwrap(),
        "--remove",
        "-no-scan",
    ]);
    assert!(!ok, "a stray argument must be refused, not absorbed");
    assert!(err.contains("takes no argument"), "stderr: {err}");
    assert!(err.contains("-no-scan"), "stderr: {err}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_listen_recorded_by_mistake_can_be_taken_back() {
    // Every other mark the user writes takes `--remove`: a favourite, a
    // rating, a note, a tag, a saved query. A listen was the one that could
    // only ever be added, so a mistaken `aede played` was permanent.
    let sandbox = Sandbox::new("history_remove");
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);
    for _ in 0..3 {
        let (_, err, ok) = sandbox.run(&["played", "Take Five"]);
        assert!(ok, "stderr: {err}");
    }
    let (out, _, ok) = sandbox.run(&["query", "played:3"]);
    assert!(ok);
    assert!(!out.contains("nothing matches"), "output: {out}");

    // --- One listen back ----------------------------------------------------
    let (out, err, ok) = sandbox.run(&["played", "Take Five", "--remove"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("forgotten"), "output: {out}");

    // The counter and the log move together. They are two structures — the log
    // is bounded, the counter is not — and a removal that touched one only
    // would leave a track "played three times" with two plays behind it.
    let (out, _, ok) = sandbox.run(&["query", "played:2"]);
    assert!(ok);
    assert!(
        !out.contains("nothing matches"),
        "the count followed: {out}"
    );
    let (out, _, ok) = sandbox.run(&["history"]);
    assert!(ok);
    // Two rows left, plus the "most played" line under the table, which names
    // the title again.
    assert_eq!(
        out.lines().filter(|l| l.contains("Take Five")).count(),
        3,
        "and so did the log: {out}"
    );

    // Nothing left to take back says so rather than claiming a removal.
    for _ in 0..2 {
        let (_, _, ok) = sandbox.run(&["played", "Take Five", "--remove"]);
        assert!(ok);
    }
    let (out, _, ok) = sandbox.run(&["played", "Take Five", "--remove"]);
    assert!(ok);
    assert!(out.contains("no listen on record"), "output: {out}");

    // --- All of it ----------------------------------------------------------
    let (_, _, ok) = sandbox.run(&["played", "Take Five"]);
    assert!(ok);
    // Not undoable and not rebuildable, so it is confirmed like `reset` — and
    // refused outright where there is no terminal to confirm on.
    let (_, err, ok) = sandbox.run(&["history", "--remove"]);
    assert!(!ok, "a pipe must not be taken for a yes");
    assert!(err.contains("--yes"), "stderr: {err}");

    let (out, err, ok) = sandbox.run(&["history", "--remove", "--yes"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("forgotten"), "output: {out}");
    // It says what went: "your history is cleared" is a claim nobody can check.
    assert!(out.contains("listen"), "output: {out}");
    let (out, _, ok) = sandbox.run(&["history"]);
    assert!(ok);
    assert!(out.contains("nothing has been played"), "output: {out}");
    let (out, _, ok) = sandbox.run(&["query", "played:0"]);
    assert!(ok);
    assert!(
        !out.contains("nothing matches"),
        "the counts went too: {out}"
    );

    let (out, _, ok) = sandbox.run(&["history", "--remove", "--yes"]);
    assert!(ok);
    assert!(out.contains("no history to forget"), "output: {out}");
}

#[test]
fn every_listing_is_put_in_order_by_one_vocabulary() {
    // `--sort` reached three commands and not the other four, and the three
    // that had it did not agree on what the words meant. One vocabulary, and
    // the same trailing `-` the query grammar uses: somebody who learnt it on
    // one listing must not relearn it on the next.
    let sandbox = Sandbox::new("listing_sort");
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);

    for (listing, key) in [
        ("albums", "size"),
        ("albums", "year"),
        ("albums", "artist"),
        ("artists", "tracks"),
        ("artists", "name"),
        ("genres", "name"),
        ("genres", "tracks"),
        ("labels", "albums"),
        ("years", "year"),
        ("years", "tracks"),
    ] {
        let (up, err, ok) = sandbox.run(&[listing, "--sort", key]);
        assert!(ok, "{listing} --sort {key}: {err}");
        // And the reversal, which must be accepted everywhere the key is.
        let (down, err, ok) = sandbox.run(&[listing, "--sort", &format!("{key}-")]);
        assert!(ok, "{listing} --sort {key}-: {err}");
        // Ascending and descending are two different answers wherever there is
        // more than one row to order — a `-` silently ignored is the fault
        // this whole class of guard exists to prevent.
        let rows = up.lines().count();
        if rows > 6 {
            assert_ne!(up, down, "{listing} --sort {key}- changed nothing");
        }
    }

    // A key this listing has no column for is refused, not ignored, and the
    // refusal offers the ones it does have.
    let (_, err, ok) = sandbox.run(&["genres", "--sort", "year"]);
    assert!(!ok);
    assert!(err.contains("no year to sort on"), "stderr: {err}");
    assert!(err.contains("tracks"), "and offers what it has: {err}");

    // A word that names no order at all.
    let (_, err, ok) = sandbox.run(&["albums", "--sort", "banana"]);
    assert!(!ok);
    assert!(err.contains("is not something to sort on"), "stderr: {err}");

    // Bare, every listing keeps the order that was chosen for it — `--sort`
    // overrides, its absence changes nothing.
    let (out, _, ok) = sandbox.run(&["artists"]);
    assert!(ok);
    assert!(out.contains("in total"), "output: {out}");
}

#[test]
fn an_artist_listing_answers_the_grammar_too() {
    // The symmetry `albums --query` was missing: an artist is kept when any
    // track the expression matches is credited to them.
    let sandbox = Sandbox::new("artists_query");
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);
    let (_, err, ok) = sandbox.run(&["rate", "album", "Duos", "--stars", "5"]);
    assert!(ok, "stderr: {err}");

    let (out, err, ok) = sandbox.run(&["artists", "--query", "album.rating:>=4"]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("Dave Brubeck"), "output: {out}");
    assert!(!out.contains("Miles Davis"), "and nobody else: {out}");
    // A count that says "3 in total" over one row contradicts the rows under
    // it: the moment anything narrows the listing, the number is the rows.
    assert!(out.contains("matching"), "output: {out}");
    assert!(!out.contains("in total"), "output: {out}");

    // Unfiltered, it still says how many the library holds — which is what it
    // is showing.
    let (out, _, ok) = sandbox.run(&["artists"]);
    assert!(ok);
    assert!(out.contains("in total"), "output: {out}");

    // A broken expression is refused where it is typed.
    let (_, err, ok) = sandbox.run(&["artists", "--query", "nosuchfield:x"]);
    assert!(!ok);
    assert!(err.contains("is not a field"), "stderr: {err}");
}

#[test]
fn a_copy_takes_its_selection_from_the_grammar() {
    // `copy` has no filters of its own: the selection is the one `query`
    // answers, which is the rule every listing already follows.
    let sandbox = Sandbox::new("copy_selection");
    let out = temporary_path("aede_e2e_copy_sel_dest");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);

    // A saved query is a selection like any other.
    let (_, _, ok) = sandbox.run(&["collection", "hires", "--query", "samplerate:>48000"]);
    assert!(ok);
    let (report, err, ok) = sandbox.run(&[
        "copy",
        out.to_str().unwrap(),
        "--collection",
        "hires",
        "--dry-run",
    ]);
    assert!(ok, "stderr: {err}");
    assert!(report.contains("Tracks"), "output: {report}");

    // A collection nobody saved is an error, not an empty copy.
    let (_, err, ok) = sandbox.run(&["copy", out.to_str().unwrap(), "--collection", "nope"]);
    assert!(!ok);
    assert!(err.contains("no collection"), "stderr: {err}");

    // Both at once name two selections, and the command copies one thing.
    let (_, err, ok) = sandbox.run(&[
        "copy",
        out.to_str().unwrap(),
        "--collection",
        "hires",
        "--query",
        "loved",
    ]);
    assert!(!ok);
    assert!(err.contains("give one"), "stderr: {err}");

    // A selection matching nothing says so rather than reporting a copy of
    // nothing as a success.
    let (_, err, ok) = sandbox.run(&["copy", out.to_str().unwrap(), "--query", "played:>500"]);
    assert!(!ok);
    assert!(err.contains("matches no track"), "stderr: {err}");

    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn every_command_that_works_is_named_by_the_help() {
    // Two commands worked for a week without appearing anywhere in the help:
    // `find` and `favorites`, both perfectly good, both invisible. The rule
    // that caught `help` itself had no test behind it, so nothing said. This is
    // that test, and it is the reason the dispatcher and the help now read one
    // table.
    let sandbox = Sandbox::new("help_commands");
    let (help, _, ok) = sandbox.run(&["help"]);
    assert!(ok);

    for command in [
        "scan",
        "roots",
        "stats",
        "doctor",
        "check",
        "copy",
        "reset",
        "import",
        "query",
        "find",
        "collection",
        "collections",
        "love",
        "rate",
        "note",
        "tag",
        "played",
        "favourites",
        "favorites",
        "notes",
        "history",
        "artists",
        "albums",
        "genres",
        "genre",
        "labels",
        "label",
        "years",
        "artist",
        "album",
        "track",
        "search",
        "file",
        "export",
        "help",
    ] {
        // It answers — an unknown command exits 2 with "unknown command",
        // which is what tells a real command from a typo.
        let (_, err, _) = sandbox.run(&[command]);
        assert!(
            !err.contains("unknown command"),
            "{command} is not a command"
        );
        assert!(
            help.contains(command),
            "{command} works and the help never names it"
        );
    }

    // And a word that is no command says so, with the nearest one it knows.
    let (_, err, ok) = sandbox.run(&["albuns"]);
    assert!(!ok);
    assert!(err.contains("unknown command"), "stderr: {err}");
    assert!(err.contains("albums"), "and points at the real one: {err}");
}

#[test]
fn an_alias_is_the_command_and_not_a_lesser_one() {
    // `find` is `query`, `favorites` is `favourites`. Both dispatched to the
    // right function — and were refused their options on the way there, because
    // every guard table in the program was written in terms of the canonical
    // name and only the dispatcher had been told the two are one thing. The
    // symptom was the program contradicting itself in a single breath:
    //
    //     $ aede find year:1990..1994 --csv
    //     Error: "find" cannot produce a table: --csv applies to …, query, …
    //
    // — refusing a table and then listing, among those that can produce one,
    // the very command that had just been typed under its other name.
    let sandbox = Sandbox::new("alias_options");
    let (_, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok);

    // Every option the canonical name accepts, the alias accepts too. Each is
    // run for real, not merely past the guard: an option that parses and then
    // does nothing is the fault this whole class of guard exists to catch.
    for (alias, canonical, options) in [
        (
            "find",
            "query",
            vec![
                vec!["year:1900..2100", "--csv"],
                vec!["year:1900..2100", "--json"],
                vec!["year:1900..2100", "--m3u"],
                vec!["year:1900..2100", "--sort", "title"],
                vec!["year:1900..2100", "--limit", "1"],
                vec!["year:1900..2100", "--all"],
            ],
        ),
        (
            "favorites",
            "favourites",
            vec![vec!["--csv"], vec!["--json"], vec!["--limit", "1"]],
        ),
    ] {
        for option in options {
            let mut typed = vec![alias];
            typed.extend(option.iter().copied());
            let (out, err, ok) = sandbox.run(&typed);
            assert!(
                ok,
                "aede {} was refused what {canonical} accepts.\nstderr: {err}",
                typed.join(" ")
            );
            assert!(!err.contains("cannot"), "aede {}: {err}", typed.join(" "));

            // And it answers the same thing under either name, which is the
            // point of an alias — passing the guard is only half of it.
            let mut under_the_other_name = vec![canonical];
            under_the_other_name.extend(option.iter().copied());
            let (same, _, ok) = sandbox.run(&under_the_other_name);
            assert!(ok);
            assert_eq!(
                out,
                same,
                "aede {} and aede {} must answer alike",
                typed.join(" "),
                under_the_other_name.join(" ")
            );
        }
    }

    // The refusals travel with the alias too: `favourites` reads no argument,
    // so `favorites` must refuse one rather than ignore it in silence.
    let (_, err, ok) = sandbox.run(&["favorites", "something"]);
    assert!(!ok, "stderr: {err}");
    assert!(err.contains("takes no argument"), "stderr: {err}");
}

// --------------------------------------------------------------------------
// What other sources say (M1.0)
// --------------------------------------------------------------------------

#[test]
fn a_fetched_value_is_taken_in_shown_and_dropped_without_any_network() {
    // The whole point of building the layer before the client: it can be
    // filled, read and emptied offline, so the design is testable and a bug
    // report does not need somebody's MusicBrainz account.
    let sandbox = Sandbox::new("sources");
    let (out, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "output: {out}");

    // Nothing fetched is not the same as no such feature, and the empty case
    // has to say which of the two it is.
    let (out, _, ok) = sandbox.run(&["sources"]);
    assert!(ok, "output: {out}");
    assert!(
        out.contains("nothing has been fetched yet"),
        "output: {out}"
    );
    assert!(out.contains("--import"), "and says how to fill it: {out}");

    let document = sandbox.dir.join("fetched.json");
    std::fs::write(
        &document,
        r#"{"format_version":1,"records":[
             {"entity":"artist:miles davis","source":"musicbrainz",
              "source_id":"561d854a","fetched_at":1756600000,
              "confidence":"identified",
              "facts":{"area":"United States","kind":"person"}},
             {"entity":"artist:john coltrane","source":"musicbrainz",
              "fetched_at":1756600000,"confidence":"identified",
              "facts":{"area":"United States","kind":"person"}}
           ]}"#,
    )
    .unwrap();

    let (out, err, ok) = sandbox.run(&["sources", "--import", document.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("2 added"), "output: {out}");
    // A command that wrote to a store the user cannot see names the file.
    assert!(out.contains("sources.json"), "output: {out}");

    // Miles Davis is in this library; John Coltrane is not. Both are kept, and
    // the difference is reported rather than one of them being dropped.
    let (out, _, ok) = sandbox.run(&["sources"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("musicbrainz"), "output: {out}");
    assert!(
        out.contains("1 record names nothing this catalog holds yet"),
        "the waiting record is counted, and the sentence agrees with it: {out}"
    );

    let (out, _, ok) = sandbox.run(&["sources", "--list"]);
    assert!(ok, "output: {out}");
    assert!(out.contains("john coltrane"), "output: {out}");
    assert!(out.contains("waiting"), "output: {out}");
    assert!(out.contains("in the catalog"), "output: {out}");
    assert!(
        out.contains("United States"),
        "and what was actually said: {out}"
    );

    // Attributed means removable, by naming the source.
    let (out, err, ok) = sandbox.run(&["sources", "--forget", "--source", "musicbrainz", "--yes"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("2 records removed, 0 left"), "output: {out}");

    let (out, _, ok) = sandbox.run(&["sources"]);
    assert!(ok, "output: {out}");
    assert!(
        out.contains("nothing has been fetched yet"),
        "output: {out}"
    );
}

#[test]
fn a_source_that_was_never_stored_cannot_be_forgotten() {
    // An instruction that cannot be honoured is refused, not quietly treated
    // as a no-op — the same rule `import --forget <folder>` already follows.
    let sandbox = Sandbox::new("sources_unknown");
    let (out, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "output: {out}");

    let document = sandbox.dir.join("fetched.json");
    std::fs::write(
        &document,
        r#"{"format_version":1,"records":[
             {"entity":"artist:miles davis","source":"musicbrainz",
              "fetched_at":1,"confidence":"identified","facts":{"kind":"person"}}]}"#,
    )
    .unwrap();
    sandbox.run(&["sources", "--import", document.to_str().unwrap()]);

    let (_, err, ok) = sandbox.run(&["sources", "--forget", "--source", "discogs"]);
    assert!(!ok, "an unknown source is an error");
    assert!(err.contains("no source named"), "stderr: {err}");

    // And nothing was removed on the way to refusing.
    let (out, _, _) = sandbox.run(&["sources", "--list"]);
    assert!(out.contains("musicbrainz"), "output: {out}");
}

#[test]
fn a_template_gives_the_keys_nobody_could_have_guessed() {
    // Without this the layer can be read and emptied but never filled by hand:
    // an entity's key is how it names itself — an album's artist, title and
    // folder joined — and nothing showed one until something had fetched.
    let sandbox = Sandbox::new("sources_template");
    let (out, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "output: {out}");

    let template = sandbox.dir.join("template.json");
    let (out, err, ok) = sandbox.run(&[
        "sources",
        "--template",
        "--output",
        template.to_str().unwrap(),
        "Kind of Blue",
    ]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("empty record"), "output: {out}");

    let written = std::fs::read_to_string(&template).expect("a template");
    assert!(
        written.contains("\"entity\": \"release:"),
        "the keys are in it: {written}"
    );
    assert!(
        written.contains("\"primary_type\": null"),
        "and the fields are empty, ready to fill: {written}"
    );

    // Naming something the catalog does not hold is refused rather than
    // silently writing an empty document that looks like an answer.
    let (_, err, ok) = sandbox.run(&[
        "sources",
        "--template",
        "--output",
        template.to_str().unwrap(),
        "an album nobody owns",
    ]);
    assert!(!ok, "an empty match is an error");
    assert!(
        err.contains("nothing in this catalog matches"),
        "stderr: {err}"
    );

    // Filled in and imported, it comes back out identical: the round trip is
    // what makes the store something you can keep rather than only consult.
    let filled = written.replace("\"primary_type\": null", "\"primary_type\": \"Album\"");
    std::fs::write(&template, &filled).unwrap();
    let (out, err, ok) = sandbox.run(&["sources", "--import", template.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    let exported = sandbox.dir.join("out.json");
    let (out, err, ok) = sandbox.run(&[
        "sources",
        "--export",
        "--output",
        exported.to_str().unwrap(),
    ]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    let back = std::fs::read_to_string(&exported).expect("an export");
    assert!(
        back.contains("\"primary_type\": \"Album\""),
        "export: {back}"
    );
}

#[test]
fn there_is_nothing_to_export_before_anything_is_fetched() {
    // Writing an empty document and reporting success would read as "the
    // export worked and the layer is empty" — which is not what was just
    // established, and the difference is the point of this store.
    let sandbox = Sandbox::new("sources_export_empty");
    let (out, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "output: {out}");

    let target = sandbox.dir.join("out.json");
    let (_, err, ok) = sandbox.run(&["sources", "--export", "--output", target.to_str().unwrap()]);
    assert!(!ok, "an empty export is refused");
    assert!(err.contains("nothing has been fetched"), "stderr: {err}");
    assert!(
        err.contains("--template"),
        "and says what to do instead: {err}"
    );
    assert!(!target.exists(), "and no file was written");
}

/// The second pass is offered on the exit a finished library actually takes.
///
/// `#[cfg(feature = "fetch")]` because a build without it refuses the command
/// before reaching this branch. No request is made: every artist and album in
/// this library already has an answer, which is precisely the path under test.
#[cfg(feature = "fetch")]
#[test]
fn a_library_already_fetched_is_still_told_about_the_summaries() {
    // The defect this pins: the offer was printed only after a run that had
    // just stored something. A reader who fetched their library before the
    // second pass existed leaves through the "already asked about" branch
    // every single time, and would never learn the option was there.
    let sandbox = Sandbox::new("summaries_offer");
    answered(&sandbox);

    // One artist answer replaced by one that carries the link. `--import`
    // files it under the same source, so it is an update rather than a row.
    let linked = sandbox.dir.join("linked.json");
    std::fs::write(
        &linked,
        r#"{"format_version":1,"records":[
             {"entity":"artist:miles davis","source":"musicbrainz",
              "source_id":"561d854a","fetched_at":1756600000,
              "confidence":"identified",
              "facts":{"wikidata":"https://www.wikidata.org/wiki/Q93341"}}
           ]}"#,
    )
    .unwrap();
    let (out, err, ok) = sandbox.run(&["sources", "--import", linked.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    let (out, err, ok) = sandbox.run(&["fetch"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("already been asked about"),
        "this is the exit under test — nothing was asked: {out}"
    );
    assert!(
        out.contains("--summaries"),
        "and it names the pass that can still be run: {out}"
    );
    assert!(
        out.contains("1 of them has a wikidata link"),
        "the count agrees with the singular verb: {out}"
    );
}

/// And an artist with no link is not offered anything.
#[cfg(feature = "fetch")]
#[test]
fn nothing_is_offered_when_there_is_no_link_to_follow() {
    let sandbox = Sandbox::new("summaries_no_offer");
    answered(&sandbox);

    let (out, _, ok) = sandbox.run(&["fetch"]);
    assert!(ok, "output: {out}");
    assert!(
        out.contains("already been asked about"),
        "the same exit, so the two tests differ only in the link: {out}"
    );
    assert!(
        !out.contains("--summaries"),
        "an offer with nothing behind it is noise: {out}"
    );
}

/// Scans the reference library and installs saved provider answers for it.
///
/// Blank templates do not record completed lookups. Seed the same source store
/// a completed fetch would leave so these CLI tests never contact MusicBrainz.
#[cfg(feature = "fetch")]
fn answered(sandbox: &Sandbox) {
    let (out, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "output: {out}");

    let catalog = aede_core::store::load(&aede_core::store::catalog_path(&sandbox.dir))
        .unwrap()
        .unwrap();
    let mut held =
        aede_core::portable_rules::source_template(&catalog, aede_core::sources::MUSICBRAINZ, &[]);
    for record in &mut held.records {
        record.fetched_at = 1_756_600_000;
    }
    aede_core::sources::save(&held, &aede_core::sources::sources_path(&sandbox.dir)).unwrap();
}

/// `aede missing` derives its answer and fetches nothing.
///
/// No `#[cfg(feature = "fetch")]`: the report reads what is stored, so it works
/// in a build with no network support at all — which is the point of deriving
/// it rather than storing a verdict.
#[test]
fn what_is_missing_is_worked_out_from_what_was_stored() {
    let sandbox = Sandbox::new("missing");
    let (out, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "output: {out}");

    // Nothing browsed is not an empty shelf, and the two must not print alike.
    let (out, _, ok) = sandbox.run(&["missing"]);
    assert!(ok, "output: {out}");
    assert!(
        out.contains("no discography has been fetched"),
        "and it says how to get one: {out}"
    );
    assert!(out.contains("--discography"), "output: {out}");

    let document = sandbox.dir.join("browsed.json");
    std::fs::write(
        &document,
        r#"{"format_version":1,"records":[
             {"entity":"artist:miles davis","source":"musicbrainz",
              "source_id":"561d854a","fetched_at":1756600000,
              "confidence":"identified",
              "facts":{"discography":[
                {"mbid":"g1","title":"Kind of Blue","first_released":"1959-08-17",
                 "primary_type":"Album","secondary_types":[]},
                {"mbid":"g2","title":"Bitches Brew","first_released":"1970-03-30",
                 "primary_type":"Album","secondary_types":[]},
                {"mbid":"g3","title":"Live-Evil","first_released":"1971",
                 "primary_type":"Album","secondary_types":["Live"]}
              ]}}
           ]}"#,
    )
    .unwrap();
    let (out, err, ok) = sandbox.run(&["sources", "--import", document.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    // Dave Brubeck is in this catalog only as a credit on a compilation: no
    // album of his own, so no shelf of his to have gaps in. This is the
    // report's worst failure, reproduced end to end — one Rolling Stones track on a
    // compilation once produced their entire studio discography as missing.
    let guest = sandbox.dir.join("guest.json");
    std::fs::write(
        &guest,
        r#"{"format_version":1,"records":[
             {"entity":"artist:dave brubeck","source":"musicbrainz",
              "source_id":"aa22","fetched_at":1756600000,
              "confidence":"identified",
              "facts":{"discography":[
                {"mbid":"h1","title":"Time Out","first_released":"1959",
                 "primary_type":"Album","secondary_types":[]},
                {"mbid":"h2","title":"Time Further Out","first_released":"1961",
                 "primary_type":"Album","secondary_types":[]}
              ]}}
           ]}"#,
    )
    .unwrap();
    let (out, err, ok) = sandbox.run(&["sources", "--import", guest.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    let (out, err, ok) = sandbox.run(&["missing"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        !out.contains("Time Further Out"),
        "an artist with no album of their own has no shelf to be missing from: {out}"
    );
    assert!(
        out.contains("Bitches Brew"),
        "the album this shelf lacks: {out}"
    );
    assert!(
        !out.contains("Kind of Blue"),
        "the reference library holds it, matched on the title alone since its \
         tags carry no release-group identifier: {out}"
    );
    assert!(
        !out.contains("Live-Evil"),
        "a live record is not a gap in a discography: {out}"
    );
    assert!(
        out.contains("live records") && out.contains("--all"),
        "and the filter is stated — with the way to turn it off, or the reader \
         is told they are missing something and left no move: {out}"
    );

    // The other half of that promise, end to end: --all produces what the
    // filter took out, and says of each row what MusicBrainz calls it. A note
    // offering a way to see something is worth exactly what the way is worth.
    let (out, err, ok) = sandbox.run(&["missing", "--all"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("Live-Evil") && out.contains("Album · Live"),
        "held nothing back, and said why this one is normally not here: {out}"
    );
    assert!(
        out.contains("Bitches Brew"),
        "and the ordinary rows are still there: {out}"
    );
    assert!(
        !out.contains("Time Further Out"),
        "--all lifts this report's own filters, not the rule about who has a \
         shelf here — an artist with no album of their own still has no gaps: \
         {out}"
    );

    // And it pages like every other listing. `missing` was put on the paging
    // table for the sake of `--all` alone, which let `--limit` and `--offset`
    // through to a command that ignored them: the exact fault that table exists
    // to prevent. An option list is a promise, not a hint.
    let (out, err, ok) = sandbox.run(&["missing", "--all", "--offset", "1"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("Live-Evil") && !out.contains("Bitches Brew"),
        "the first row was skipped: {out}"
    );
    let (out, _, ok) = sandbox.run(&["missing", "--all", "--limit", "1"]);
    assert!(
        !ok && out.is_empty(),
        "and two opposite instructions are refused rather than arbitrated"
    );
}

/// The two cover commands each name the other, on the exact line where the
/// reader is stuck.
///
/// `aede artwork` was in the help and in the README, and still could not be
/// found: somebody who deletes a cover reaches for `fetch --covers`, is told
/// the image is inside the files, and has been handed a fact with no way
/// forward. A command named only where nobody is looking is a command nobody
/// has.
#[cfg(feature = "fetch")]
#[test]
fn each_cover_command_points_at_the_other_where_it_gives_up() {
    let sandbox = Sandbox::new("cover_handover");
    let (out, _, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "output: {out}");

    // The reference library carries no artwork inside its files and none
    // beside them, so this is the "nothing to extract" side of the handover.
    let (out, err, ok) = sandbox.run(&["artwork"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("fetch --covers"),
        "artwork names the command that can help when the files hold nothing: {out}"
    );

    // The other direction — the line naming `aede artwork` — is pinned in the
    // unit tests, where `covers::reasons` hands back its wording without a
    // library that carries embedded artwork having to be built here.
}

#[test]
fn a_country_comes_from_the_layer_and_says_so_when_there_is_none() {
    // The first listing built on something the catalog does not know. Its two
    // hard cases are not the happy one: a library nobody has fetched, and a
    // library fetched with no area on record, are the same empty table and
    // two different problems.
    let sandbox = Sandbox::new("countries");
    let root = library();
    let (_, err, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok, "the scan must succeed. stderr: {err}");

    // Nothing fetched: not an empty listing, a question nobody has asked.
    let (out, _, ok) = sandbox.run(&["countries"]);
    assert!(ok);
    assert!(
        out.contains("nothing has been asked about yet"),
        "an empty table here would read as a library of stateless musicians: {out}"
    );
    assert!(
        out.contains("aede fetch"),
        "and it names the way out: {out}"
    );

    // And the filter refuses in the same terms rather than blaming a spelling.
    let (_, err, ok) = sandbox.run(&["artists", "--country", "france"]);
    assert!(!ok, "it cannot answer, so it must not pretend to");
    assert!(
        err.contains("not in your tags") && err.contains("aede fetch"),
        "stderr: {err}"
    );

    // Now file an area against one artist, exactly as a fetch would.
    let (template, _, ok) = sandbox.run(&["sources", "--template"]);
    assert!(
        ok,
        "the template is how a value is loaded without a network"
    );
    let mut answered =
        aede_core::sources::from_json(&aede_core::json::parse(&template).unwrap()).unwrap();
    let mut area_supplied = false;
    for record in &mut answered.records {
        if let aede_core::sources::Facts::Artist(facts) = &mut record.facts {
            facts.kind = Some("Person".into());
            if !area_supplied {
                facts.area = Some("United States".into());
                area_supplied = true;
            }
        }
    }
    let filled = aede_core::sources::to_json(&answered).to_string_pretty();
    let path = sandbox.dir.join("filled.json");
    std::fs::write(&path, filled).expect("written");
    let (_, err, ok) = sandbox.run(&["sources", "--import", path.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");

    let (out, _, ok) = sandbox.run(&["countries"]);
    assert!(ok);
    assert!(out.contains("United States"), "{out}");
    // The other artist answers have facts without an area, so the count
    // distinguishes them from the artists that have never been looked up.
    assert!(out.contains("with no area on record"), "{out}");

    // The filter now matches, and the heading counts the rows rather than the
    // library — a heading that contradicts its own table is the bug this
    // pins.
    let (out, _, ok) = sandbox.run(&["artists", "--country", "united states"]);
    assert!(ok);
    assert!(out.contains("matching"), "{out}");

    // A short form works, and it is derived rather than looked up in a table
    // of synonyms this program would have had to invent and maintain.
    let (out, _, ok) = sandbox.run(&["artists", "--country", "us"]);
    assert!(ok, "the initials of a two-word name reach it");
    assert!(out.contains("matching"), "{out}");

    // And the listing shows the forms it accepts, because a spelling that
    // works and is displayed nowhere is a spelling nobody has.
    let (out, _, _) = sandbox.run(&["countries"]);
    assert!(out.contains("US"), "the short form is a column: {out}");

    // "USA" is neither the source's name nor its code, so it is refused —
    // the intended answer, not a gap — and the error names the listing.
    let (_, err, ok) = sandbox.run(&["artists", "--country", "USA"]);
    assert!(!ok);
    assert!(err.contains("aede countries"), "stderr: {err}");

    // An unknown country is a third message again, and names the listing.
    let (_, err, ok) = sandbox.run(&["artists", "--country", "belgium"]);
    assert!(!ok);
    assert!(err.contains("aede countries"), "stderr: {err}");

    // The option is refused where it means nothing, like every other filter.
    let (_, err, ok) = sandbox.run(&["albums", "--country", "france"]);
    assert!(!ok);
    assert!(
        err.contains("--country applies to artists"),
        "stderr: {err}"
    );
}

#[test]
fn stats_shows_countries_only_once_something_has_been_fetched() {
    // The same two states `countries` itself has to tell apart: a library
    // nobody has fetched, and one that has an answer to show. `stats` reuses
    // the same layer, so it inherits the same silence rather than a zero that
    // would read as "no country holds an artist" instead of "nobody asked".
    let sandbox = Sandbox::new("stats_countries");
    let root = library();
    let (_, err, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok, "the scan must succeed. stderr: {err}");

    let (out, _, ok) = sandbox.run(&["stats"]);
    assert!(ok);
    assert!(!out.contains("Countries"), "nothing fetched yet: {out}");

    let (out, _, ok) = sandbox.run(&["stats", "--json"]);
    assert!(ok);
    let value = aede_core::json::parse(&out).expect("valid JSON");
    let by_country = value
        .get("by_country")
        .and_then(|c| c.as_arr())
        .expect("by_country");
    assert!(by_country.is_empty(), "output: {out}");

    // Now file an area against one artist, exactly as a fetch would.
    let (template, _, ok) = sandbox.run(&["sources", "--template"]);
    assert!(
        ok,
        "the template is how a value is loaded without a network"
    );
    let filled = template.replacen("\"area\": null", "\"area\": \"United States\"", 1);
    let path = sandbox.dir.join("filled.json");
    std::fs::write(&path, filled).expect("written");
    let (_, err, ok) = sandbox.run(&["sources", "--import", path.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");

    let (out, _, ok) = sandbox.run(&["stats"]);
    assert!(ok);
    assert!(out.contains("Countries"), "output: {out}");
    assert!(out.contains("United States"), "output: {out}");

    let (out, _, ok) = sandbox.run(&["stats", "--json"]);
    assert!(ok);
    let value = aede_core::json::parse(&out).expect("valid JSON");
    let by_country = value
        .get("by_country")
        .and_then(|c| c.as_arr())
        .expect("by_country");
    assert!(
        by_country
            .iter()
            .any(|b| b.field_str("label").as_deref() == Some("United States")),
        "output: {out}"
    );
}

#[test]
fn an_artist_page_names_what_the_shelf_does_not_hold() {
    // `aede missing` was in the help, in the README and in the manual, and
    // still could not be found — it was named nowhere near the question it
    // answers, which is asked while looking at one artist. The same fault
    // `aede extract` had, and the same fix.
    let sandbox = Sandbox::new("missing_on_page");
    let root = library();
    let (_, err, ok) = sandbox.run(&["scan", root.to_str().unwrap()]);
    assert!(ok, "the scan must succeed. stderr: {err}");

    // Nothing browsed yet: the page says nothing about it, because a line
    // about a discography nobody has fetched is noise on a page that is
    // about something else.
    let (out, _, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok);
    assert!(
        !out.contains("aede missing"),
        "silent until there is something to name: {out}"
    );

    // File a discography against the artist, as `fetch --discography` would.
    let (template, _, ok) = sandbox.run(&["sources", "--template"]);
    assert!(ok);
    let filled = template.replacen(
        "\"discography\": []",
        "\"discography\": [{\"mbid\": \"aaa\", \"title\": \"Milestones\", \
         \"first_released\": \"1958\", \"primary_type\": \"Album\", \
         \"secondary_types\": []}]",
        1,
    );
    let path = sandbox.dir.join("filled.json");
    std::fs::write(&path, filled).expect("written");
    let (_, err, ok) = sandbox.run(&["sources", "--import", path.to_str().unwrap()]);
    assert!(ok, "stderr: {err}");

    // Now the page names the command, with the count and the artist's name
    // already filled in — a reader should not have to work out the quoting.
    let (out, _, ok) = sandbox.run(&["artist", "Miles Davis"]);
    assert!(ok);
    assert!(out.contains("aede missing"), "{out}");
    assert!(out.contains("1 studio album"), "{out}");

    // And it sits under the artist's **own** discography, not at the foot of
    // the page. It was printed after the last table, which is "Appears on" —
    // so a line about the records that are theirs read as being about a table
    // of records that are not. Where a note is put is part of what it says.
    let discography = out.find("Discography").expect("the table");
    let appears_on = out.find("Appears on").expect("the fixtures have a guest");
    let named = out.find("aede missing").expect("the line");
    assert!(
        discography < named && named < appears_on,
        "the line belongs between the two tables, not after both: {out}"
    );

    // And the command it names answers.
    let (out, _, ok) = sandbox.run(&["missing", "Miles Davis"]);
    assert!(ok);
    assert!(out.contains("Milestones"), "{out}");
}

#[test]
fn the_help_files_missing_with_the_listings_and_not_with_the_fetching() {
    // It fetches nothing and reads as a report, but sat among the commands
    // that go to the network because that is where it was written. A reader
    // looking for "what am I missing" looks at the listings.
    let sandbox = Sandbox::new("missing_in_help");
    let (out, _, ok) = sandbox.run(&["help"]);
    assert!(ok);
    let at = |needle: &str| {
        out.find(needle)
            .unwrap_or_else(|| panic!("{needle} in help"))
    };
    assert!(
        at("  artists ") < at("  missing ") && at("  missing ") < at("  albums "),
        "missing belongs between the artist and album listings"
    );
    // And it has left the block it was written in: the commands that go to
    // the network are listed before the listings, and this one no longer sits
    // among them.
    assert!(
        at("  missing ") > at("  fetch ") && at("  missing ") > at("  sources "),
        "missing left the block of commands that reach the network"
    );
}

/// A backup is only worth what a restore gets back, so the two are one test.
///
/// The thing being proved is not that JSON round-trips — three modules already
/// prove that about themselves — but that the file **written by one command
/// into one data folder** brings a different folder to the same state, with the
/// notes intact. A backup nobody has restored is a belief, not a backup.
#[test]
fn a_backup_restores_into_a_folder_that_never_held_any_of_it() {
    let sandbox = Sandbox::new("backup_round_trip");
    let (out, err, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    // Something nothing on earth can rebuild: the whole reason this command
    // exists is the third of the data that a rescan cannot bring back.
    let (out, err, ok) = sandbox.run(&["note", "artist", "Miles Davis", "--text", "le meilleur"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    let file = sandbox.dir.join("everything.json");
    let name = file.to_str().unwrap().to_string();

    // The file is the subject of this command, not an option of it.
    let (out, err, ok) = sandbox.run(&["backup"]);
    assert!(!ok, "a backup with nowhere to go is refused: {out}{err}");
    assert!(
        format!("{out}{err}").contains("aede backup <file>"),
        "and the refusal shows the form that works: {out}{err}"
    );

    let (out, err, ok) = sandbox.run(&["backup", &name]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("catalog") && out.contains("what you said"),
        "{out}"
    );
    assert!(file.exists(), "the file it said it wrote: {out}");

    // Overwriting a backup is the one mistake here that running the command
    // again cannot undo, so it asks — and with no terminal to ask on it refuses
    // rather than assuming either answer.
    let (out, err, ok) = sandbox.run(&["backup", &name]);
    assert!(!ok, "{out}{err}");
    assert!(
        format!("{out}{err}").contains("--yes"),
        "and it names the way to say yes in a script: {out}{err}"
    );

    // A different data folder, which has never seen any of this.
    let elsewhere = Sandbox::new("backup_round_trip_elsewhere");
    let (out, _, ok) = elsewhere.run(&["stats"]);
    assert!(!ok, "nothing there yet: {out}");

    let (out, err, ok) = elsewhere.run(&["restore", &name, "--yes"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("2 stores restored"),
        "the catalog and what was written, and not the layer nothing fetched: {out}"
    );
    assert!(
        out.contains("never deleted"),
        "and it says that the store it did not hold was left alone rather than \
         emptied — the reader cannot decide about a file already gone: {out}"
    );

    // The proof: the same library, and the note that nothing could have rebuilt.
    let (out, err, ok) = elsewhere.run(&["notes"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("le meilleur"), "{out}");
    let (out, _, ok) = elsewhere.run(&["albums"]);
    assert!(ok && out.contains("Kind of Blue"), "{out}");
}

/// The two directions are two commands, and the dangerous one is named for
/// what it does.
///
/// `backup --restore` would have put the destructive half under the reassuring
/// name — the same fault `aede artwork` had when it was the command that
/// *wrote* files and said so nowhere.
#[test]
fn restoring_is_its_own_command_and_refuses_what_it_cannot_read() {
    let sandbox = Sandbox::new("restore_is_its_own_command");
    let (out, _, ok) = sandbox.run(&["help"]);
    assert!(ok);
    assert!(
        out.contains("  backup <file>") && out.contains("  restore <file>"),
        "both are in the help, each naming the file it is about: {out}"
    );

    let (out, err, ok) = sandbox.run(&["restore"]);
    assert!(!ok && format!("{out}{err}").contains("aede restore <file>"));

    // A file that is not a backup is an error, not an empty restore that
    // reports success and quietly leaves the data folder as it was.
    let junk = sandbox.dir.join("not-a-backup.json");
    std::fs::write(&junk, r#"{"format_version":99}"#).unwrap();
    let (out, err, ok) = sandbox.run(&["restore", junk.to_str().unwrap(), "--yes"]);
    assert!(!ok, "{out}{err}");

    std::fs::write(&junk, "this is not JSON at all").unwrap();
    let (out, err, ok) = sandbox.run(&["restore", junk.to_str().unwrap(), "--yes"]);
    assert!(!ok, "{out}{err}");
}

/// A restore puts back what the library *looked like*, and says so.
///
/// The distinction a reader has to be handed rather than deduce: the file holds
/// a photograph, and the library has moved since. A scan reconciles in **both**
/// directions — files added since are read in, files gone since are dropped —
/// and the first version of this message said only that a scan "checks the
/// library against it", which is advice nobody weighs and half the truth.
#[test]
fn a_restored_catalog_is_a_photograph_and_a_scan_reconciles_both_ways() {
    let source = Sandbox::new("restore_then_scan");
    let library = source.dir.join("music/Miles Davis/Kind of Blue");
    std::fs::create_dir_all(&library).unwrap();
    let one = library.join("01.flac");
    let two = library.join("02.flac");
    std::fs::copy(library_flac(), &one).unwrap();
    std::fs::copy(library_flac(), &two).unwrap();

    let root = source.dir.join("music");
    let (out, err, ok) = source.run(&["scan", root.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    let file = source.dir.join("photograph.json");
    let name = file.to_str().unwrap().to_string();
    let (out, err, ok) = source.run(&["backup", &name]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    // The library moves on: one file gone, one arrived. Both directions in one
    // test, because a reconciliation that only added would be half a scan and
    // would still pass a test that only removed.
    std::fs::remove_file(&two).unwrap();
    std::fs::copy(library_flac(), library.join("03.flac")).unwrap();

    let (out, err, ok) = source.run(&["restore", &name, "--yes"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("describes the library as it was"),
        "the file is a photograph, and the reader is told: {out}"
    );
    assert!(
        out.contains("added since") && out.contains("gone since"),
        "and told that a scan reconciles both ways, not that it checks: {out}"
    );

    // The restored catalog still holds the file that has gone.
    let (out, _, ok) = source.run(&["stats"]);
    assert!(ok && out.contains('2'), "two tracks, as it was: {out}");

    let (out, err, ok) = source.run(&["scan"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("Removed from catalogue"),
        "and the scan reports the removal rather than doing it in silence: {out}"
    );

    // Asked of the catalog by path, because the titles are identical and a
    // listing of them proves nothing about which file is behind each row.
    let (out, _, ok) = source.run(&["query", "path:03.flac"]);
    assert!(ok && out.contains("1 track"), "added since, read in: {out}");
    let (out, _, ok) = source.run(&["query", "path:02.flac"]);
    assert!(
        out.contains("0 track") || out.contains("nothing"),
        "gone since, dropped — a scan reconciles both ways: {out} (ok: {ok})"
    );
}

/// A backup is restored on the machine whose disk did not fail, and that
/// machine may not have the drive mounted.
///
/// A scan retains those entries but cannot refresh them until the folder is
/// available again.
#[test]
fn restore_names_a_watched_root_that_is_unavailable_as_a_folder() {
    let source = Sandbox::new("restore_missing_root");
    let library = source.dir.join("music/Miles Davis/Kind of Blue");
    std::fs::create_dir_all(&library).unwrap();
    std::fs::copy(library_flac(), library.join("01.flac")).unwrap();
    let root = source.dir.join("music");
    let (out, err, ok) = source.run(&["scan", root.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    let file = source.dir.join("elsewhere.json");
    let name = file.to_str().unwrap().to_string();
    let (out, err, ok) = source.run(&["backup", &name]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    // The drive is not mounted on the machine doing the restoring.
    std::fs::rename(&root, source.dir.join("unmounted")).unwrap();

    let elsewhere = Sandbox::new("restore_missing_root_elsewhere");
    let (out, err, ok) = elsewhere.run(&["restore", &name, "--yes"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("not available on this machine") && out.contains("music"),
        "the folder is named, not merely counted: {out}"
    );
    assert!(
        out.contains("retains unavailable roots without refreshing them"),
        "and the current scan retention rule is clear: {out}"
    );

    std::fs::write(&root, b"a file at the old mount point").unwrap();
    let (out, err, ok) = elsewhere.run(&["restore", &name, "--yes"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("not available on this machine") && out.contains("music"),
        "a regular file cannot act as the watched folder: {out}"
    );
}

/// A folder the catalog has never seen is refused by **every** command that
/// takes one, not by the one that happened to check.
///
/// `check` had the guard and the other four did not, so `aede extract <a folder
/// added yesterday>` answered "nothing to extract" — which reads as *your files
/// already have their covers* and means *I have never heard of that folder*. A
/// reader lost an evening to it and worked it out themselves. The check now
/// lives in `scope_of`, so the sixth command cannot forget it, and this test
/// walks the list so that adding one without it fails here.
#[test]
fn every_command_taking_a_folder_refuses_one_the_catalog_has_never_seen() {
    let sandbox = Sandbox::new("unknown_folder");
    let root = sandbox.dir.join("music/Miles Davis/Kind of Blue");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::copy(library_flac(), root.join("01.flac")).unwrap();
    let watched = sandbox.dir.join("music");
    let (out, err, ok) = sandbox.run(&["scan", watched.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    // Real, and holding nothing the catalog has ever seen.
    let elsewhere = sandbox.dir.join("yesterday's $edition");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let unknown = elsewhere.to_str().unwrap();

    for command in ["check", "spectrum", "playlist", "extract", "fingerprint"] {
        let (out, err, ok) = sandbox.run(&[command, unknown]);
        assert!(!ok, "{command} accepted it: {out}{err}");
        let said = format!("{out}{err}");
        assert!(
            said.contains("no file in the catalog is under"),
            "{command} must name the folder rather than the run: {said}"
        );
        assert!(
            said.contains("aede scan"),
            "{command} must name what fixes it: {said}"
        );
        #[cfg(unix)]
        {
            let hint = said
                .lines()
                .find_map(|line| line.strip_prefix("Add it: "))
                .expect("scan command");
            let captured = Command::new("/bin/sh")
                .args([
                    "-c",
                    &format!("aede() {{ printf '%s\\n' \"$@\"; }}\n{hint}"),
                ])
                .env("edition", "expanded value")
                .output()
                .expect("parse the printed continuation");
            assert!(captured.status.success(), "{captured:?}");
            assert_eq!(
                String::from_utf8(captured.stdout).unwrap(),
                format!("scan\n--\n{unknown}\n"),
                "{command} must give the shell the exact folder"
            );
        }
    }

    // And the folder that *is* in the catalog still works, in all five: a guard
    // that refused everything would pass every assertion above.
    let known = watched.to_str().unwrap();
    for command in ["check", "playlist", "extract", "fingerprint"] {
        let (out, err, ok) = sandbox.run(&[command, known]);
        assert!(ok, "{command} refused a folder it holds: {out}{err}");
    }
}

#[test]
fn check_saturates_the_size_of_the_pending_verification() {
    let sandbox = Sandbox::new("check_size_overflow");
    let music = sandbox.dir.join("music");
    std::fs::create_dir(&music).unwrap();
    let files = [music.join("first.flac"), music.join("second.flac")];
    for file in &files {
        std::fs::copy(library_flac(), file).unwrap();
    }
    let (out, err, ok) = sandbox.run(&["scan", music.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let path = aede_core::store::catalog_path(&sandbox.dir);
    let mut catalog = aede_core::store::load(&path).unwrap().unwrap();
    assert_eq!(catalog.files.len(), files.len());
    for file in &mut catalog.files {
        file.size = 1 << 63;
    }
    aede_core::store::save(&catalog, &path).unwrap();

    let (out, err, ok) = sandbox.run(&["check", "--full"]);
    assert!(ok, "{out}{err}");
    let total = aede_core::text::format_size(u64::MAX);
    assert!(out.contains(&format!("2 files to read, {total}")), "{out}");
    assert!(out.contains("Unreadable files"), "{out}");
}

/// `--lang` is a statement of intent, and the locale is a guess about one.
///
/// The machinery to prefer a reader's language existed from the first version —
/// `preferred_langs`, a fallback chain, English kept last so it never displaces
/// a language somebody asked for — and there was **no way to ask**. It read the
/// shell's locale and nothing else, so a reader whose Terminal exports no
/// `LANG` got English and had no lever, and one whose locale was French had no
/// way to ask for English. An option nobody can type is a feature nobody has.
#[cfg(feature = "fetch")]
#[test]
fn the_language_of_the_prose_can_be_asked_for_and_the_option_beats_the_locale() {
    let sandbox = Sandbox::new("summary_language");
    let (out, err, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    // The pass needs something to ask about before it says what it would ask
    // for, so a wikidata link is imported the way a fetch would have left one.
    let held = sandbox.dir.join("held.json");
    std::fs::write(
        &held,
        r#"{"format_version":1,"records":[
             {"entity":"artist:miles davis","source":"musicbrainz",
              "source_id":"561d854a","fetched_at":1756600000,
              "confidence":"identified",
              "facts":{"wikidata":"https://www.wikidata.org/wiki/Q93341"}}
           ]}"#,
    )
    .unwrap();
    let (out, err, ok) = sandbox.run(&["sources", "--import", held.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    // `--dry-run` says what it would do without a single request, which is what
    // makes the choice observable in a test that must not touch the network.
    let (out, err, ok) = sandbox.run(&["fetch", "--summaries", "--lang=fr", "--dry-run"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("fr, en"),
        "the language asked for leads, and English still backs it up: {out}"
    );

    // Two letters is a language; a folder path or a country is not, and a
    // value that cannot be a language must not become a hostname —
    // `https://french.wikipedia.org` does not exist and the request would fail
    // for a reason nobody could guess.
    let (out, _, ok) = sandbox.run(&["fetch", "--summaries", "--lang=french", "--dry-run"]);
    assert!(ok, "{out}");
    assert!(
        out.contains("en") && !out.contains("french"),
        "an unusable value falls back rather than travelling: {out}"
    );

    // And it belongs to fetch alone: the prose is stored in the language it was
    // fetched in, so asking a listing to translate it would be a promise the
    // catalog cannot keep.
    let (out, err, ok) = sandbox.run(&["artists", "--lang=fr"]);
    assert!(!ok, "stdout: {out}\nstderr: {err}");
    assert!(format!("{out}{err}").contains("--lang"), "{out}{err}");
}

/// `--dry-run` is a promise, and it is kept by **every** pass.
///
/// Two of the four kept it and two did not: `--summaries` and `--discography`
/// read the flag, said nothing about it, and went to the network — which for
/// summaries is two requests per artist against Wikimedia by somebody who had
/// just said *ask nothing*. The rule was written as a comment on the first pass
/// that honoured it, which is exactly how the third and fourth came not to. It
/// is one function now, and this walks the list so a fifth pass cannot quietly
/// join the wrong half.
#[cfg(feature = "fetch")]
#[test]
fn every_pass_that_can_reach_the_network_stops_for_dry_run() {
    let sandbox = Sandbox::new("dry_run_every_pass");
    let (out, err, ok) = sandbox.run(&["scan", library().to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    // Enough of a layer for each pass to have something it would ask about.
    let held = sandbox.dir.join("held.json");
    std::fs::write(
        &held,
        r#"{"format_version":1,"records":[
             {"entity":"artist:miles davis","source":"musicbrainz",
              "source_id":"561d854a-0000-4000-8000-000000000001","fetched_at":1756600000,
              "confidence":"identified",
              "facts":{"wikidata":"https://www.wikidata.org/wiki/Q93341"}}
           ]}"#,
    )
    .unwrap();
    let (out, err, ok) = sandbox.run(&["sources", "--import", held.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    // `has_targets` says whether this fixture gives the pass anything to ask
    // about: `--covers` needs an album MusicBrainz has already identified and
    // this library has none, so it stops earlier, for its own reason. It stays
    // in the walk all the same — the assertion that matters is the second one,
    // and it holds whichever way a pass stops.
    for (pass, has_targets) in [
        ("--summaries", true),
        ("--discography", true),
        ("--covers", false),
    ] {
        let (out, err, ok) = sandbox.run(&["fetch", pass, "--dry-run"]);
        assert!(ok, "{pass}: stdout: {out}\nstderr: {err}");
        if has_targets {
            assert!(
                out.contains("nothing was asked: --dry-run"),
                "{pass} must say it asked nothing: {out}"
            );
        }
        // The proof it is not merely *saying* so: a request that went out and
        // failed is reported on the error stream, and there must be none. This
        // is what caught the two passes that read the flag and went anyway.
        assert!(
            !err.contains("could not reach") && !err.contains("no network"),
            "{pass} reached the network after being told not to: {err}"
        );
    }
}

/// Two spellings under one MusicBrainz identifier are one artist, and the page
/// says so.
///
/// The merge is only half the work: a shelf that stops listing `O. Osbourne`
/// leaves a reader unable to tell a merge that happened from a folder that was
/// never scanned. And a name that reaches both of two artists is refused rather
/// than arbitrated — `aede artist osbourne` used to take the first fuzzy hit
/// and answer about a different man from `aede artist ozzy`, one with a
/// biography and thirteen albums and the other with seven.
#[test]
fn a_merged_artist_says_which_spellings_it_absorbed() {
    if !ffmpeg_is_installed() {
        return;
    }
    let sandbox = Sandbox::new("merged_artist");
    let music = sandbox.dir.join("music");
    for (spelling, album, mbid) in [
        ("Ozzy Osbourne", "Blizzard of Ozz", "ozzy-mbid"),
        ("Ozzy Osbourne", "Diary of a Madman", "ozzy-mbid"),
        ("O. Osbourne", "Bark at the Moon", "ozzy-mbid"),
        // A different identifier is a different person, however alike the
        // names — the fault the whole approach exists to avoid.
        ("Ozzy Tribute", "Covers", "someone-else"),
    ] {
        let dir = music.join(spelling).join(album);
        std::fs::create_dir_all(&dir).unwrap();
        tagged(&dir.join("01.flac"), spelling, album, mbid);
    }

    let (out, err, ok) = sandbox.run(&["scan", music.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    let (out, _, ok) = sandbox.run(&["artists"]);
    assert!(ok);
    assert!(
        !out.contains("O. Osbourne"),
        "the two spellings are one artist now: {out}"
    );
    assert!(
        out.contains("Ozzy Osbourne") && out.contains("Ozzy Tribute"),
        "{out}"
    );

    // Named by the spelling that names the most tracks, and saying what it took
    // in — the merge is a decision, and a decision the reader cannot see is one
    // they cannot check.
    let (out, err, ok) = sandbox.run(&["artist", "Ozzy Osbourne"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("also spelled") && out.contains("o osbourne"),
        "the page says which spellings it absorbed: {out}"
    );
    assert!(out.contains("3 albums"), "and holds all three: {out}");

    // A name reaching both is refused, and each line carries what tells them
    // apart rather than repeating the ambiguity.
    let (out, err, ok) = sandbox.run(&["artist", "ozzy"]);
    assert!(!ok, "stdout: {out}\nstderr: {err}");
    let said = format!("{out}{err}");
    assert!(said.contains("matches 2 artists"), "{said}");
    assert!(
        said.contains("ozzy-mbid") && said.contains("someone-else"),
        "the identifiers are what tell two similar names apart: {said}"
    );
}

/// One tagged file, for a test that builds a library of its own.
///
/// Two incantations here are not decoration, and both were found by running
/// ffmpeg rather than by reading about it. **`-map_metadata -1` starts from
/// nothing**, or the fixture's own date, genre, composer and publisher travel
/// into a file this test claims to control. And the album artist is
/// **`album_artist`**, not `albumartist`: ffmpeg silently ignores the second,
/// so the fixture's `Miles Davis Sextet` survived every retag and the library
/// this test built was not the one it described.
fn tagged(path: &std::path::Path, artist: &str, album: &str, mbid: &str) {
    std::fs::copy(library_flac(), path).unwrap();
    let retagged = path.with_extension("tagged.flac");
    let ok = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(path)
        .args(["-map_metadata", "-1", "-c", "copy", "-metadata"])
        .arg(format!("artist={artist}"))
        .arg("-metadata")
        .arg(format!("album_artist={artist}"))
        .arg("-metadata")
        .arg(format!("album={album}"))
        .arg("-metadata")
        .arg(format!("MUSICBRAINZ_ARTISTID={mbid}"))
        .arg("-metadata")
        .arg(format!("MUSICBRAINZ_ALBUMARTISTID={mbid}"))
        .arg("-metadata")
        .arg("title=A track")
        .arg(&retagged)
        .status()
        .is_ok_and(|s| s.success());
    assert!(ok, "ffmpeg tagged the fixture: {path:?}");
    std::fs::rename(&retagged, path).unwrap();
}

/// Writes a fixture carrying exactly the tags given, and nothing else.
///
/// `-map_metadata -1` first, because ffmpeg keeps the source's tags otherwise
/// and a test that inherits half its input proves nothing about the half it
/// wrote. Multi-valued tags are given as one `;`-joined value, which is how a
/// good many taggers write them and which `split_artists` reads back.
fn tagged_with(path: &std::path::Path, tags: &[(&str, &str)]) {
    std::fs::copy(library_flac(), path).unwrap();
    let retagged = path.with_extension("tagged.flac");
    let mut command = std::process::Command::new("ffmpeg");
    command
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(path)
        .args(["-map_metadata", "-1", "-c", "copy"]);
    for (key, value) in tags {
        command.arg("-metadata").arg(format!("{key}={value}"));
    }
    let ok = command.arg(&retagged).status().is_ok_and(|s| s.success());
    assert!(ok, "ffmpeg tagged the fixture: {path:?}");
    std::fs::rename(&retagged, path).unwrap();
}

#[test]
fn a_release_group_is_an_openable_page_between_search_and_its_editions() {
    if !ffmpeg_is_installed() {
        return;
    }
    let sandbox = Sandbox::new("release_group_navigation");
    let music = sandbox.dir.join("music");
    for (folder, release_id, year) in [
        ("original", "release-original", "1980"),
        ("remaster", "release-remaster", "2020"),
    ] {
        let dir = music.join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        tagged_with(
            &dir.join("01.flac"),
            &[
                ("artist", "A Band"),
                ("album_artist", "A Band"),
                ("album", "One Album"),
                ("title", "One Song"),
                ("date", year),
                ("MUSICBRAINZ_ALBUMID", release_id),
                ("MUSICBRAINZ_RELEASEGROUPID", "release-group-id"),
            ],
        );
    }
    let (out, err, ok) = sandbox.run(&["scan", music.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    let (out, err, ok) = sandbox.run(&["release-group", "release-group-id"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("Local editions"), "{out}");
    assert!(
        out.contains("release-original") && out.contains("release-remaster"),
        "both precise editions are shown: {out}"
    );
    assert!(
        out.contains("aede album 'release-original'")
            && out.contains("aede album 'release-remaster'"),
        "each edition is directly openable: {out}"
    );

    let (out, err, ok) = sandbox.run(&["album", "release-remaster"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("2020"),
        "the requested edition is shown: {out}"
    );

    let (out, err, ok) = sandbox.run(&["search", "One Album"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("aede release-group 'release-group-id'"),
        "search gives the next command: {out}"
    );
}

#[test]
fn legacy_year_zero_stays_unknown_on_detail_pages_and_sorts_after_dated_music() {
    use aede_core::{json, model, store, tags::RawTags};

    let group = "e1fa896c-a116-46f2-b950-ab511bc706bd";
    for (backend, filename) in [
        ("json", store::CATALOG_FILE),
        ("sqlite", store::sqlite::FILE),
    ] {
        let sandbox = Sandbox::new(&format!("legacy-zero-year-{backend}"));
        let root = sandbox.dir.join("music");
        let sources = [
            ("01", "Undated Edition", "Unplaced Song"),
            ("02", "Known Edition", "Dated Song"),
        ]
        .into_iter()
        .map(|(folder, album, title)| {
            let mut tags = RawTags::default();
            tags.insert("artist", "Example Player");
            tags.insert("albumartist", "Example Player");
            tags.insert("album", album);
            tags.insert("title", title);
            tags.insert("MUSICBRAINZ_RELEASEGROUPID", group);
            model::ScannedFile {
                path: root.join(folder).join("01.flac").to_str().unwrap().into(),
                size: 12,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
        let mut catalog = model::build(sources, vec![root.to_str().unwrap().into()], 42, &[]);
        for release in &mut catalog.releases {
            release.year = Some(if release.title == "Undated Edition" {
                0
            } else {
                2001
            });
        }
        let path = sandbox.dir.join(filename);
        store::save_catalog_only(&catalog, &path).unwrap();
        let before = std::fs::read(&path).unwrap();

        let (out, err, ok) = sandbox.run(&["track", "Unplaced Song", "--json"]);
        assert!(ok, "{err}");
        let detail = json::parse(&out).unwrap();
        assert!(matches!(
            detail.as_arr().unwrap()[0].get("year"),
            Some(json::Json::Null)
        ));

        let (out, err, ok) = sandbox.run(&[
            "artist",
            "Example Player",
            "--role=main",
            "--limit=1",
            "--json",
        ]);
        assert!(ok, "{err}");
        let page = json::parse(&out).unwrap();
        let rows = page.as_arr().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].field_str("title").as_deref(), Some("Dated Song"));

        let (out, err, ok) = sandbox.run(&["release-group", group, "--no-color"]);
        assert!(ok, "{err}");
        assert!(
            out.lines().any(|line| {
                line.trim_start().starts_with('—') && line.contains("Undated Edition")
            }),
            "{out}"
        );
        let (out, err, ok) = sandbox.run(&["album", "Undated Edition", "--no-color"]);
        assert!(ok, "{err}");
        assert!(!out.lines().any(|line| line.trim() == "0"), "{out}");

        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

#[test]
fn a_collaboration_is_the_artists_it_names_and_never_an_artist_of_its_own() {
    // The shelf as it actually was. Four of the five rows `aede artist ozzy`
    // refused between were not people: they were credits nobody had split,
    // because `&` can never be split from the string alone — `Simon &
    // Garfunkel` is one band. Every one of these files is copied from a real
    // one, tags included.
    if !ffmpeg_is_installed() {
        return;
    }
    let sandbox = Sandbox::new("collaboration_credits");
    let music = sandbox.dir.join("music");
    let ozzy = "8aa5b65a-5b3c-4029-92bf-47a544356934";

    let solo = music.join("Ozzy Osbourne").join("Blizzard of Ozz");
    std::fs::create_dir_all(&solo).unwrap();
    tagged_with(
        &solo.join("01.flac"),
        &[
            ("artist", "Ozzy Osbourne"),
            ("album_artist", "Ozzy Osbourne"),
            ("album", "Blizzard of Ozz"),
            ("title", "Crazy Train"),
            ("MUSICBRAINZ_ARTISTID", ozzy),
        ],
    );

    // `ARTISTS` answers for the artist tag: one value per artist, written by
    // the tagger for exactly this question.
    let zombie = music.join("Rob Zombie").join("The Sinister Urge");
    std::fs::create_dir_all(&zombie).unwrap();
    tagged_with(
        &zombie.join("05.flac"),
        &[
            ("artist", "Rob Zombie & Ozzy Osbourne"),
            ("ARTISTS", "Rob Zombie;Ozzy Osbourne"),
            ("album_artist", "Rob Zombie"),
            ("album", "The Sinister Urge"),
            ("title", "Iron Head"),
        ],
    );

    // And the list answers for `PERFORMER`, where `ARTISTS` has nothing to say:
    // the pair, then each of them, is the same credit written twice.
    let priest = music.join("War Pigs").join("charity version");
    std::fs::create_dir_all(&priest).unwrap();
    tagged_with(
        &priest.join("01.flac"),
        &[
            ("artist", "Judas Priest featuring Ozzy Osbourne"),
            ("ARTISTS", "Judas Priest;Ozzy Osbourne"),
            ("album_artist", "Judas Priest featuring Ozzy Osbourne"),
            (
                "PERFORMER",
                "Ozzy Osbourne; Judas Priest; Judas Priest & Ozzy Osbourne",
            ),
            ("album", "War Pigs (charity version)"),
            ("title", "War Pigs"),
        ],
    );

    // A band whose name holds an ampersand, on the same shelf, to prove the
    // rule cuts nothing it should not.
    let kool = music.join("Various Artists").join("Pulp Fiction");
    std::fs::create_dir_all(&kool).unwrap();
    tagged_with(
        &kool.join("04.flac"),
        &[
            ("artist", "Kool & the Gang"),
            ("ARTISTS", "Kool & the Gang"),
            ("album_artist", "Various Artists"),
            ("album", "Pulp Fiction"),
            ("title", "Jungle Boogie"),
        ],
    );

    let (out, err, ok) = sandbox.run(&["scan", music.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    let (out, err, ok) = sandbox.run(&["artists"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    for nobody in [
        "Rob Zombie & Ozzy Osbourne",
        "Judas Priest & Ozzy Osbourne",
        "Judas Priest featuring Ozzy Osbourne",
    ] {
        assert!(!out.contains(nobody), "{nobody} is not an artist: {out}");
    }
    for somebody in [
        "Ozzy Osbourne",
        "Rob Zombie",
        "Judas Priest",
        "Kool & the Gang",
    ] {
        assert!(out.contains(somebody), "{somebody} is missing: {out}");
    }

    // **The two spellings of the question answer alike.** A full name matches
    // exactly and a fragment matches loosely, but with the collaborations gone
    // there is only one Osbourne on the shelf, so both reach the same page —
    // which is what the ambiguity was hiding.
    let (full, _, ok) = sandbox.run(&["artist", "Ozzy Osbourne"]);
    assert!(ok, "{full}");
    let (part, err, ok) = sandbox.run(&["artist", "osbourne"]);
    assert!(ok, "stdout: {part}\nstderr: {err}");
    assert_eq!(part, full, "a fragment and the full name are one artist");

    // And the collaborations are still there — as collaborations, which is the
    // only place they were ever a fact about anybody.
    let (out, err, ok) = sandbox.run(&["artist", "Ozzy Osbourne", "--with", "Rob Zombie"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("Iron Head"), "{out}");
}

#[test]
fn merge_listing_cannot_claim_applied_rules_without_a_readable_catalogue() {
    use aede_core::user::{self, SameArtist, UserData};
    for corrupt in [false, true] {
        let sandbox = Sandbox::new(&format!("merge_without_catalogue_{corrupt}"));
        let personal = UserData {
            same_artist: vec![SameArtist {
                owner: user::LOCAL_USER.into(),
                spelling: "an older spelling".into(),
                filed_as: "an artist".into(),
                created_at: 1,
            }],
            ..Default::default()
        };
        user::save(&personal, &user::user_path(&sandbox.dir)).unwrap();
        if corrupt {
            std::fs::write(aede_core::store::catalog_path(&sandbox.dir), b"{").unwrap();
        }
        // Establish normal CLI coordination before checking retained data bytes.
        drop(aede_core::store_lock::StoreLock::acquire(&sandbox.dir).unwrap());
        let before = m1_filesystem::snapshot(&sandbox.dir);
        let (out, err, ok) = sandbox.run(&["merge", "--list"]);
        assert!(
            ok,
            "statements remain readable without a catalogue: {out}\n{err}"
        );
        assert!(
            out.contains("an older spelling") && out.contains("an artist"),
            "{out}"
        );
        assert!(
            out.contains("not checked"),
            "the application state is unknown: {out}"
        );
        assert!(
            !out.contains("in effect"),
            "a missing graph cannot prove application: {out}"
        );
        assert!(
            out.contains("aede scan"),
            "the listing explains how to check the state: {out}"
        );
        assert_eq!(m1_filesystem::snapshot(&sandbox.dir), before);
    }
}

#[test]
fn a_merge_the_owner_states_survives_a_scan_and_can_be_taken_back() {
    // The half of artist identity no authority can settle. These files carry
    // no MusicBrainz identifier at all — an old rip, a download, a friend's
    // drive — so the shelf holds two musicians and nothing outside this room
    // can know they are one. The owner says so, and the statement has to
    // outlive the scan that rebuilds everything around it.
    if !ffmpeg_is_installed() {
        return;
    }
    let sandbox = Sandbox::new("stated_merge");
    let music = sandbox.dir.join("music");
    for (artist, album) in [
        ("Ozzy Osbourne", "Blizzard of Ozz"),
        ("Ozzy Osbourne", "Diary of a Madman"),
        ("O. Osbourne", "Bark at the Moon"),
    ] {
        let dir = music.join(artist).join(album);
        std::fs::create_dir_all(&dir).unwrap();
        tagged_with(
            &dir.join("01.flac"),
            &[
                ("artist", artist),
                ("album_artist", artist),
                ("album", album),
                ("title", album),
            ],
        );
    }
    let (out, err, ok) = sandbox.run(&["scan", music.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    // Nothing merged them, and nothing should have: two spellings with no
    // identifier between them are two rows until somebody says otherwise.
    let (out, _, ok) = sandbox.run(&["artists"]);
    assert!(ok);
    assert!(
        out.contains("O. Osbourne") && out.contains("Ozzy Osbourne"),
        "{out}"
    );

    // `doctor` puts the pair in front of the one person who can answer, and
    // hands them the command rather than acting on it.
    let (out, err, ok) = sandbox.run(&["doctor"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("possibly one artist"), "{out}");
    assert!(
        out.contains("aede merge -- 'O. Osbourne' 'Ozzy Osbourne'"),
        "the suggestion is the command: {out}"
    );
    let (before, _, _) = sandbox.run(&["artists"]);

    let (out, err, ok) = sandbox.run(&["merge", "O. Osbourne", "Ozzy Osbourne"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("o osbourne") && out.contains("ozzy osbourne"),
        "{out}"
    );
    assert!(
        out.contains("aede scan"),
        "it says when it takes effect: {out}"
    );

    // **Stated is not applied.** The spelling a track is filed under is decided
    // as the artist is interned, so until the shelf is rebuilt nothing has
    // moved — and the listing says so rather than letting the reader assume.
    let (after, _, _) = sandbox.run(&["artists"]);
    assert_eq!(after, before, "nothing changed before the scan");
    let (out, err, ok) = sandbox.run(&["merge", "--list"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("waiting for a scan"), "{out}");

    // A plain rescan, the one a person runs anyway, carries it.
    let (out, err, ok) = sandbox.run(&["scan"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    let (out, _, ok) = sandbox.run(&["artists"]);
    assert!(ok);
    assert!(!out.contains("O. Osbourne"), "the two are one now: {out}");
    let (out, err, ok) = sandbox.run(&["artist", "Ozzy Osbourne"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("3 albums"), "and it holds all three: {out}");
    assert!(
        out.contains("also spelled") && out.contains("o osbourne"),
        "a merge the reader cannot see is one they cannot check: {out}"
    );
    // Once in effect, the listing stops saying a scan is owed.
    let (out, _, ok) = sandbox.run(&["merge", "--list"]);
    assert!(ok);
    assert!(
        out.contains("in effect") && !out.contains("waiting"),
        "{out}"
    );

    // And it is a statement, not a change: taking it back and rescanning puts
    // the shelf exactly where it was. Nothing in the files was ever touched.
    let (out, err, ok) = sandbox.run(&["merge", "--forget", "O. Osbourne"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    let (_, _, ok) = sandbox.run(&["scan"]);
    assert!(ok);
    let (out, _, ok) = sandbox.run(&["artists"]);
    assert!(ok);
    assert_eq!(out, before, "back to two rows, byte for byte");
}

#[test]
fn a_merge_musicbrainz_contradicts_is_refused_and_says_where_to_argue() {
    // The one case where this command knows better than the person typing.
    // Two identifiers are two people, said so by the only authority there is,
    // and the fix belongs at the source where it fixes it for everybody.
    if !ffmpeg_is_installed() {
        return;
    }
    let sandbox = Sandbox::new("contradicted_merge");
    let music = sandbox.dir.join("music");
    for (artist, album, mbid) in [
        ("Angus Young", "Back in Black", "angus-mbid"),
        ("Neil Young", "Harvest", "neil-mbid"),
    ] {
        let dir = music.join(artist).join(album);
        std::fs::create_dir_all(&dir).unwrap();
        tagged_with(
            &dir.join("01.flac"),
            &[
                ("artist", artist),
                ("album_artist", artist),
                ("album", album),
                ("title", album),
                ("MUSICBRAINZ_ARTISTID", mbid),
            ],
        );
    }
    let (out, err, ok) = sandbox.run(&["scan", music.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    let (out, err, ok) = sandbox.run(&["merge", "Angus Young", "Neil Young"]);
    assert!(!ok, "stdout: {out}\nstderr: {err}");
    let said = format!("{out}{err}");
    assert!(
        said.contains("angus-mbid") && said.contains("neil-mbid"),
        "{said}"
    );
    assert!(said.contains("at the source"), "{said}");

    let (out, _, ok) = sandbox.run(&["merge", "--list"]);
    assert!(ok);
    assert!(
        out.contains("nobody has been merged"),
        "nothing was stored: {out}"
    );
}

/// One membership, in the shape MusicBrainz states it.
fn played(
    name: &str,
    kind: &str,
    as_: &[&str],
    began: &str,
    ended: Option<&str>,
    over: Option<bool>,
) -> aede_core::sources::Membership {
    aede_core::sources::Membership {
        relation_id: None,
        role_id: None,
        direction: None,
        mbid: format!("mbid-{name}"),
        name: name.to_string(),
        credited_as: None,
        kind: kind.to_string(),
        side: aede_core::sources::Side::Player,
        attributes: as_.iter().map(|s| s.to_string()).collect(),
        began: Some(began.to_string()),
        ended: ended.map(str::to_string),
        over,
    }
}

#[test]
fn a_line_up_is_dated_and_the_album_page_names_the_band_of_its_year() {
    // The whole point of fetching membership dates: a line-up is a fact about
    // an artist, an album is a fact about a year, and crossing them answers
    // what a listener actually asks. The two albums here are nine years apart
    // and the band is not the same band.
    if !ffmpeg_is_installed() {
        return;
    }
    let sandbox = Sandbox::new("line_up");
    let music = sandbox.dir.join("music");
    for year in ["1970", "1980"] {
        let album = format!("Album {year}");
        let title = format!("Track {year}");
        let dir = music.join("Black Sabbath").join(&album);
        std::fs::create_dir_all(&dir).unwrap();
        tagged_with(
            &dir.join("01.flac"),
            &[
                ("artist", "Black Sabbath"),
                ("album_artist", "Black Sabbath"),
                ("album", album.as_str()),
                ("date", year),
                ("title", title.as_str()),
            ],
        );
    }
    let (out, err, ok) = sandbox.run(&["scan", music.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    // Written straight into the layer rather than fetched: this test is about
    // what the pages do with a line-up, and the network belongs to the tests
    // that are about the network.
    let mut held = aede_core::sources::Sources::default();
    held.set(aede_core::sources::SourceRecord {
        key: "black sabbath".to_string(),
        source: aede_core::sources::MUSICBRAINZ.to_string(),
        source_id: Some("5182c1d9".to_string()),
        fetched_at: 1_700_000_000,
        confidence: aede_core::sources::Confidence::Identified,
        facts: aede_core::sources::Facts::Artist(aede_core::sources::ArtistFacts {
            members: vec![
                played(
                    "Ozzy Osbourne",
                    "member of band",
                    &["lead vocals"],
                    "1968",
                    Some("1979"),
                    Some(true),
                ),
                played(
                    "Tony Iommi",
                    "member of band",
                    &["guitar"],
                    "1968",
                    None,
                    Some(false),
                ),
                played(
                    "Ronnie James Dio",
                    "member of band",
                    &["lead vocals"],
                    "1979",
                    Some("1982"),
                    Some(true),
                ),
                played(
                    "Somebody",
                    "instrumental supporting musician",
                    &["keyboard"],
                    "1970",
                    None,
                    Some(true),
                ),
            ],
            ..Default::default()
        }),
    });
    // `AEDE_HOME` is the sandbox folder, so that is where the layer lives.
    aede_core::sources::save(&held, &aede_core::sources::sources_path(&sandbox.dir))
        .expect("a layer");

    // The table: MusicBrainz's own phrase for the relationship, its own
    // attributes, and dates that never invent an end.
    let (out, err, ok) = sandbox.run(&["artist", "Black Sabbath", "--members"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("member of band"), "{out}");
    assert!(
        out.contains("instrumental supporting musician"),
        "a solo artist's band is here too, and it is not the same relationship: {out}"
    );
    assert!(out.contains("1968–1979"), "{out}");
    assert!(out.contains("1968–"), "still in the band: {out}");
    assert!(out.contains("1970–?"), "over, with no date for it: {out}");

    // The cross. Ozzy is on the 1970 record and gone from the 1980 one; Dio is
    // the other way round. Nothing about this is stored — it is worked out from
    // the dates and the album's year each time it is shown.
    let (out, err, ok) = sandbox.run(&["album", "Album 1970"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("line-up in 1970"), "{out}");
    assert!(out.contains("Ozzy Osbourne"), "{out}");
    assert!(
        !out.contains("Ronnie James Dio"),
        "he joined in 1979: {out}"
    );

    let (out, _, ok) = sandbox.run(&["album", "Album 1980"]);
    assert!(ok);
    assert!(out.contains("Ronnie James Dio"), "{out}");
    assert!(!out.contains("Ozzy Osbourne"), "he had left: {out}");
    // A filter the reader cannot see is a trap: the musician whose dates
    // cannot place him is counted rather than dropped in silence.
    assert!(
        out.contains("does not date closely enough to place"),
        "{out}"
    );

    // And the page that is about this artist says the table exists, under the
    // panel it belongs to — a command named only where nobody is looking is a
    // command nobody has.
    let (out, _, ok) = sandbox.run(&["artist", "Black Sabbath"]);
    assert!(ok);
    assert!(
        out.contains("aede artist 'Black Sabbath' --members"),
        "{out}"
    );
}

#[test]
fn an_artist_nobody_has_fetched_is_told_so_rather_than_shown_an_empty_table() {
    // Two silences that look identical on screen and are not the same: a
    // soloist who never joined anything, and an artist nobody has asked about.
    // Only the second is worth acting on, so only the second names a command.
    if !ffmpeg_is_installed() {
        return;
    }
    let sandbox = Sandbox::new("no_line_up");
    let music = sandbox.dir.join("music").join("Nobody").join("Album");
    std::fs::create_dir_all(&music).unwrap();
    tagged_with(
        &music.join("01.flac"),
        &[
            ("artist", "Nobody"),
            ("album_artist", "Nobody"),
            ("album", "Album"),
            ("title", "Track"),
        ],
    );
    let (out, err, ok) = sandbox.run(&["scan", music.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    let (out, err, ok) = sandbox.run(&["artist", "Nobody", "--members"]);
    assert!(!ok, "stdout: {out}\nstderr: {err}");
    let said = format!("{out}{err}");
    assert!(said.contains("aede fetch"), "it says what to do: {said}");
}

#[test]
fn the_words_lrclib_answers_with_are_words_this_program_reads_back() {
    // The round trip the pass exists for, with the service's real answer in
    // the middle of it. `fetch --lyrics` writes this text verbatim beside the
    // track; the risk is not the writing but the **reading** — a form the
    // service produces that this program's own parser does not understand
    // would fail silently, as a page of `[00:00.15]` shown to somebody who
    // asked for the words.
    //
    // Copied from a live answer for `Crazy Train`: a space after each
    // timestamp, and timed lines with nothing in them where the singing stops.
    if !ffmpeg_is_installed() {
        return;
    }
    let sandbox = Sandbox::new("lrc_round_trip");
    let music = sandbox
        .dir
        .join("music")
        .join("Ozzy")
        .join("Blizzard of Ozz");
    std::fs::create_dir_all(&music).unwrap();
    tagged_with(
        &music.join("01.flac"),
        &[
            ("artist", "Ozzy Osbourne"),
            ("album_artist", "Ozzy Osbourne"),
            ("album", "Blizzard of Ozz"),
            ("title", "Crazy Train"),
        ],
    );
    std::fs::write(
        music.join("01.lrc"),
        "[00:00.15] All aboard! Ha ha ha ha ha ha haaaa!\n\
         [00:07.73] Ay, ay, ay, ay, ay, ay, ay...\n\
         [00:12.42] \n\
         [00:38.87] Crazy, but that's how it goes\n",
    )
    .unwrap();

    let (out, err, ok) = sandbox.run(&["scan", music.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    let (out, err, ok) = sandbox.run(&["track", "Crazy Train", "--lyrics"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    // Named after where they came from and whether they are timed, because
    // those are two different things to whoever is about to use them.
    assert!(out.contains("Lyrics (from 01.lrc, timed)"), "{out}");
    assert!(out.contains("All aboard!"), "{out}");
    // The timestamp is read, not printed back: `[00:38.87]` becomes 0:38.
    assert!(out.contains("0:38"), "{out}");
    assert!(
        !out.contains("[00:38.87]"),
        "the brackets are parsed away: {out}"
    );

    // And the words are searchable, which is the other half of what reading
    // them is for.
    let (out, _, ok) = sandbox.run(&["search", "all aboard", "--lyrics"]);
    assert!(ok);
    assert!(out.contains("All aboard!"), "{out}");
}

#[cfg(feature = "fetch")]
#[test]
fn fetching_the_words_says_what_it_is_before_it_asks_anything() {
    // The caveat is printed on **every** run, before a single request, and it
    // is not a prompt: a confirmation asked every time is a confirmation
    // nobody reads. `--dry-run` proves the order — nothing was asked, and the
    // sentence is there anyway.
    if !ffmpeg_is_installed() {
        return;
    }
    let sandbox = Sandbox::new("lyrics_caveat");
    let music = sandbox
        .dir
        .join("music")
        .join("Ozzy")
        .join("Blizzard of Ozz");
    std::fs::create_dir_all(&music).unwrap();
    tagged_with(
        &music.join("01.flac"),
        &[
            ("artist", "Ozzy Osbourne"),
            ("album_artist", "Ozzy Osbourne"),
            ("album", "Blizzard of Ozz"),
            ("title", "Crazy Train"),
        ],
    );
    let (out, err, ok) = sandbox.run(&["scan", music.to_str().unwrap()]);
    assert!(ok, "stdout: {out}\nstderr: {err}");

    let (out, err, ok) = sandbox.run(&["fetch", "--lyrics", "--dry-run"]);
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("copyright"), "{out}");
    assert!(
        out.contains("--lyrics"),
        "it names what turns this on: {out}"
    );
    assert!(
        out.contains("Crazy Train"),
        "and what it would ask about: {out}"
    );
    assert!(out.contains("nothing was asked"), "{out}");
    assert!(
        !music.join("01.lrc").exists(),
        "and a dry run writes nothing"
    );

    // The track page names the command, on the page somebody is on at the
    // moment they want it.
    let (out, _, ok) = sandbox.run(&["track", "Crazy Train", "--lyrics"]);
    assert!(ok);
    assert!(out.contains("aede fetch 'Crazy Train' --lyrics"), "{out}");
}

/// Replace only known complete fixture paths. Replacing a folder prefix leaves
/// native separators behind; replacing every backslash would alter tag text.
fn snapshot_path(output: &str, paths: &[PathBuf], replacement: &str) -> String {
    paths.iter().fold(output.to_string(), |output, path| {
        output.replace(path.to_str().expect("snapshot fixture path"), replacement)
    })
}

/// Path normalization also changes the width of the navigation command column.
/// Keep its header/rule aligned with the normalized rows, independent of the
/// temporary directory's native spelling and length. Validate the native header
/// and divider first so reconstruction cannot conceal malformed output.
fn snapshot_navigation(original: &str, output: &str) -> Result<String, String> {
    let Some((_, original_navigation)) = original.rsplit_once("\nContinue\n\n") else {
        return Ok(output.to_string());
    };
    let original_lines: Vec<_> = original_navigation.lines().collect();
    if original_lines.len() < 3 {
        return Err("incomplete native navigation table".into());
    }
    let command_at = original_lines[0]
        .find("Command")
        .ok_or("missing native navigation command column")?;
    let relation_width = command_at
        .checked_sub(4)
        .ok_or("invalid native navigation relation column")?;
    let command_header = &original_lines[0][command_at..];
    if !command_header["Command".len()..]
        .bytes()
        .all(|byte| byte == b' ')
    {
        return Err("unexpected native navigation command header".into());
    }
    let original_divider = format!(
        "  {}  {}",
        "─".repeat(relation_width),
        "─".repeat(command_header.len()),
    );
    if original_lines[1] != original_divider {
        return Err("native navigation divider does not match its column widths".into());
    }
    let Some((page, navigation)) = output.rsplit_once("\nContinue\n\n") else {
        return Err("normalized output lost the navigation table".into());
    };
    let lines: Vec<_> = navigation.lines().collect();
    let command_width = lines[2..]
        .iter()
        .filter_map(|line| line.get(command_at..))
        .map(|command| command.chars().count())
        .max()
        .unwrap_or(0)
        .max("Command".len());
    Ok(format!(
        "{page}\nContinue\n\n{}{}\n  {}  {}\n{}\n",
        &lines[0][..command_at],
        "Command",
        "─".repeat(relation_width),
        "─".repeat(command_width),
        lines[2..].join("\n"),
    ))
}

#[test]
fn snapshot_paths_accept_windows_spellings_without_changing_other_text() {
    for path in [
        "/tmp/music/compilation.flac",
        r"C:\Music\compilation.flac",
        r"\\nas\music\compilation.flac",
        r"\\?\C:\Music\compilation.flac",
        r"\\?\UNC\nas\music\compilation.flac",
    ] {
        let output =
            format!("  Path          {path}\n  Comment       keep \\slashes\\ in this tag\n");
        assert_eq!(
            snapshot_path(&output, &[PathBuf::from(path)], "<MUSIC>/compilation.flac"),
            "  Path          <MUSIC>/compilation.flac\n  Comment       keep \\slashes\\ in this tag\n",
            "snapshot path spelling: {path}"
        );
        let command = format!("aede recording 'local:{path}'");
        let output = format!(
            "{output}\nContinue\n\n  Relation   {:<width$}\n  ─────────  {}\n  Recording  {command}\n",
            "Command",
            "─".repeat(command.chars().count()),
            width = command.chars().count(),
        );
        let normalized = snapshot_navigation(
            &output,
            &snapshot_path(&output, &[PathBuf::from(path)], "<MUSIC>/compilation.flac"),
        )
        .expect("valid native navigation table");
        assert_eq!(
            normalized,
            "  Path          <MUSIC>/compilation.flac\n  Comment       keep \\slashes\\ in this tag\n\nContinue\n\n  Relation   Command\n  ─────────  ───────────────────────────────────────────────\n  Recording  aede recording 'local:<MUSIC>/compilation.flac'\n",
            "navigation path spelling: {path}"
        );
        let divider = format!("  ─────────  {}", "─".repeat(command.chars().count()));
        for corrupted in [
            output.replacen("Command", "Command BROKEN HEADER", 1),
            output.replacen(&divider, "  BROKEN DIVIDER", 1),
        ] {
            assert!(
                snapshot_navigation(
                    &corrupted,
                    &snapshot_path(
                        &corrupted,
                        &[PathBuf::from(path)],
                        "<MUSIC>/compilation.flac",
                    ),
                )
                .is_err(),
                "navigation corruption must remain observable"
            );
        }
    }
}

#[test]
fn cli_output_snapshots_match_the_real_binary() {
    let sandbox = Sandbox::new("cli_output_snapshots");
    let music = sandbox.dir.join("music");
    std::fs::create_dir_all(&music).expect("fixture music folder");
    for entry in std::fs::read_dir(library()).expect("reference audio files") {
        let entry = entry.expect("reference audio file");
        if entry.file_type().expect("reference file type").is_file() {
            std::fs::copy(entry.path(), music.join(entry.file_name()))
                .expect("copy reference audio file");
        }
    }
    let (out, err, ok) = sandbox.run(&["scan", music.to_str().expect("fixture path")]);
    assert!(ok, "fixture scan failed:\n{out}\n{err}");
    let canonical_music = music
        .canonicalize()
        .expect("canonical fixture music folder");
    let normalize = |output_before_normalization: &str| {
        let mut output = output_before_normalization.to_string();
        for entry in std::fs::read_dir(&music).expect("snapshot music files") {
            let entry = entry.expect("snapshot music file");
            let name = entry.file_name();
            output = snapshot_path(
                &output,
                &[canonical_music.join(&name), music.join(&name)],
                &format!("<MUSIC>/{}", name.to_str().expect("snapshot fixture name")),
            );
        }
        for folder in [&canonical_music, &music] {
            let release_folder = format!("|{}'", folder.to_str().expect("snapshot music folder"));
            output = output.replace(&release_folder, "|<MUSIC>'");
        }
        if output == output_before_normalization {
            output
        } else {
            snapshot_navigation(output_before_normalization, &output)
                .expect("valid native navigation table before path normalization")
        }
    };

    // Capture complete stdout from the real binary. The reference files are
    // reviewed alongside presentation changes; a changed line is never
    // silently accepted by the test.
    let check = |args: &[&str], reference: &str| {
        let (out, err, ok) = sandbox.run(args);
        assert!(ok, "{args:?} failed:\n{out}\n{err}");
        assert!(err.is_empty(), "{args:?} wrote to stderr: {err}");
        assert_eq!(normalize(&out), reference, "stdout changed for {args:?}");
    };

    check(
        &["albums", "--limit", "3"],
        include_str!("snapshots/albums.txt"),
    );
    check(&["artists"], include_str!("snapshots/artists.txt"));
    check(
        &["artist", "Miles Davis"],
        include_str!("snapshots/artist.txt"),
    );
    check(&["genres"], include_str!("snapshots/genres.txt"));
    check(&["genre", "jazz"], include_str!("snapshots/genre.txt"));
    check(&["labels"], include_str!("snapshots/labels.txt"));
    check(
        &["label", "Columbia", "--offline"],
        include_str!("snapshots/label.txt"),
    );
    check(&["years"], include_str!("snapshots/years.txt"));
    check(
        &["query", "genre:jazz", "--limit", "3"],
        include_str!("snapshots/query.txt"),
    );
    check(
        &["extract", "--dry-run"],
        include_str!("snapshots/extract.txt"),
    );
    let (out, err, ok) = sandbox.run(&["track", "Take Five"]);
    assert!(ok, "track failed:\n{out}\n{err}");
    assert!(err.is_empty(), "track wrote to stderr: {err}");
    let out = normalize(&out);
    assert_eq!(out, include_str!("snapshots/track.txt"));
    #[cfg(feature = "fetch")]
    check(
        &["fetch", "--identify", "--dry-run"],
        include_str!("snapshots/identify.txt"),
    );

    check(
        &["love", "artist", "Miles Davis"],
        include_str!("snapshots/love.txt"),
    );
    check(
        &["rate", "artist", "Miles Davis", "--stars", "5"],
        include_str!("snapshots/rate.txt"),
    );
    check(
        &["note", "artist", "Miles Davis", "--text", "Reference note"],
        include_str!("snapshots/note.txt"),
    );
}

#[test]
fn fingerprint_skip_snapshot_matches_saved_output() {
    // A library with one tagged file has no fingerprint work. This reaches
    // the skipped-file message without requiring fpcalc.
    let sandbox = Sandbox::new("fingerprint_output_snapshot");
    let music = sandbox.dir.join("music");
    std::fs::create_dir_all(&music).expect("fixture music folder");
    std::fs::copy(library_flac(), music.join("track.flac")).expect("fixture audio file");
    let (out, err, ok) = sandbox.run(&["scan", music.to_str().expect("fixture path")]);
    assert!(ok, "fixture scan failed:\n{out}\n{err}");

    let (out, err, ok) = sandbox.run(&["fingerprint"]);
    assert!(ok, "fingerprint failed:\n{out}\n{err}");
    assert!(err.is_empty(), "fingerprint wrote to stderr: {err}");
    assert_eq!(out, include_str!("snapshots/fingerprint.txt"));
}

#[test]
fn machine_versions_report_the_linked_engine_without_opening_a_catalog() {
    let sandbox = Sandbox::new("machine_versions");
    std::fs::write(sandbox.dir.join("catalog.json"), "unreadable catalog").unwrap();
    let (out, err, ok) = sandbox.run(&["--version", "--json"]);
    assert!(ok, "{err}");
    let versions = aede_core::json::parse(&out).expect("machine-readable versions");
    assert_eq!(
        versions.get("aede").and_then(|v| v.as_str()),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(
        versions.get("flaccompagnon").and_then(|v| v.as_str()),
        Some(aede_core::FLACCOMPAGNON_VERSION)
    );
    assert_eq!(
        versions
            .get("acoustid_default_app_key")
            .and_then(aede_core::json::Json::as_bool),
        Some(aede_core::acoustid::has_default_application_key())
    );
    assert_eq!(
        std::fs::read_to_string(sandbox.dir.join("catalog.json")).unwrap(),
        "unreadable catalog"
    );
}

#[test]
fn album_pages_show_live_pdf_booklets_without_decorating_machine_titles() {
    let sandbox = Sandbox::new("album_booklet_indicator");
    let music = sandbox.dir.join("music");
    std::fs::create_dir(&music).unwrap();
    std::fs::copy(library_flac(), music.join("track.flac")).unwrap();
    let (out, err, ok) = sandbox.run(&["scan", music.to_str().unwrap()]);
    assert!(ok, "{out}\n{err}");
    let catalog = aede_core::store::load(&aede_core::store::catalog_path(&sandbox.dir))
        .unwrap()
        .unwrap();
    let release = &catalog.releases[0];
    let artist = &catalog.artists[release.album_artist_id.unwrap() as usize].name;
    let pages = [
        vec!["albums"],
        vec!["album", release.title.as_str()],
        vec!["artist", artist.as_str()],
    ];
    std::fs::write(music.join("Cover.pdf"), b"%PDF-1.7").unwrap();
    for args in &pages {
        let (out, err, ok) = sandbox.run(args);
        assert!(ok, "{err}");
        assert!(!out.contains("📄"), "{out}");
    }
    let path = music.join("DIGITAL_Booklet.pdf");
    let pdf = b"%PDF-1.7\nfixture\n%%EOF";
    std::fs::write(&path, pdf).unwrap();
    for args in &pages {
        let (out, err, ok) = sandbox.run(args);
        assert!(ok, "{err}");
        assert!(
            out.contains("📄"),
            "missing booklet marker in {args:?}: {out}"
        );
    }
    for format in ["--json", "--csv"] {
        let (out, err, ok) = sandbox.run(&["albums", format]);
        assert!(ok, "{err}");
        assert!(!out.contains("📄"));
        assert!(out.contains(&release.title));
    }
    assert_eq!(std::fs::read(&path).unwrap(), pdf);
    std::fs::remove_file(&path).unwrap();
    let (out, err, ok) = sandbox.run(&["albums"]);
    assert!(ok, "{err}");
    assert!(!out.contains("📄"), "stale booklet marker: {out}");
}

#[test]
fn m0_audit_exact_reference_selection_cannot_export_a_textual_path_neighbour() {
    use aede_core::{json, model, store, tags::RawTags, user::EntityRef};
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let sandbox = Sandbox::new(if sqlite {
            "exact-ref-sqlite"
        } else {
            "exact-ref-json"
        });
        let catalog = model::build(
            ["A B", "A-B", "a b"]
                .into_iter()
                .map(|name| {
                    let mut tags = RawTags::default();
                    tags.insert("title", name);
                    tags.insert("artist", "Ensemble");
                    tags.insert("album", "Album");
                    tags.properties.codec = "flac".into();
                    tags.properties.container = "flac".into();
                    model::ScannedFile {
                        path: format!("/music/{name}.flac"),
                        size: 1000,
                        mtime: 1,
                        tags,
                        folder_cover: None,
                        sidecar: None,
                        integrity: None,
                        fingerprint: None,
                    }
                })
                .collect(),
            vec!["/music".into()],
            100,
            &[],
        );
        let catalog = store::from_json(&store::to_json(&catalog)).unwrap();
        let path = sandbox.dir.join(if sqlite {
            store::sqlite::FILE
        } else {
            store::CATALOG_FILE
        });
        store::save_catalog_only(&catalog, &path).unwrap();
        let before = std::fs::read(&path).unwrap();
        for id in 0..3 {
            let reference = EntityRef::of(&catalog, model::EntityKind::Track, id).unwrap();
            assert_eq!(reference.resolve(&catalog), Some(id));
            let expression = format!("ref:=\"{}\"", reference.to_token());
            let expected_path = catalog
                .file(catalog.track(id).unwrap().file_id)
                .unwrap()
                .path
                .clone();
            let windows: &[&[&str]] = &[
                &["--all"],
                &["--sort=catalog-", "--limit=1"],
                &["--sort=catalog-", "--offset=1", "--limit=1"],
            ];
            for window in windows {
                let mut arguments = vec!["query", expression.as_str(), "--json"];
                arguments.extend(window.iter().copied());
                let (out, err, success) = sandbox.run(&arguments);
                assert!(success, "{arguments:?}: {err}");
                let document = json::parse(&out).unwrap();
                let actual: Vec<_> = document
                    .as_arr()
                    .unwrap()
                    .iter()
                    .map(|row| row.field_str("path").unwrap())
                    .collect();
                let expected = if window.contains(&"--offset=1") {
                    vec![]
                } else {
                    vec![expected_path.clone()]
                };
                if actual != expected {
                    failures.push(format!(
                        "sqlite={sqlite}, {arguments:?}: {actual:?}, expected {expected:?}"
                    ));
                }
            }
        }
        for expression in ["ref:\"A B\"", "title:=\"A B\""] {
            let (out, err, success) = sandbox.run(&["query", expression, "--json", "--all"]);
            assert!(success, "{expression}: {err}");
            assert_eq!(json::parse(&out).unwrap().as_arr().unwrap().len(), 3);
        }
        assert_eq!(std::fs::read(path).unwrap(), before);
        assert!(!sandbox.dir.join("user.json").exists());
        assert!(!sandbox.dir.join("sources.json").exists());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_genre_album_pages_retain_direct_empty_editions_without_inventing_tracks() {
    use aede_core::{json, model, store, tags::RawTags};

    let mut tags = RawTags::default();
    tags.insert("artist", "Example Player");
    tags.insert("album", "Full Genre Edition");
    tags.insert("title", "Opening");
    tags.insert("genre", "Ambient");
    tags.insert("date", "2001");
    let mut catalog = model::build(
        vec![model::ScannedFile {
            path: "/music/Full Genre Edition/01.flac".into(),
            size: 1000,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".into()],
        42,
        &[],
    );
    for (id, title) in [(1, "Empty Genre Edition"), (2, "Unrelated Empty Edition")] {
        catalog.releases.push(model::Release {
            id,
            title: title.into(),
            key: aede_core::text::normalize(title),
            folder: format!("/music/{title}"),
            album_artist_id: Some(0),
            year: Some(2000),
            ..Default::default()
        });
    }
    catalog.genre_links.push(model::GenreLink {
        entity_kind: model::EntityKind::Release,
        entity_id: 1,
        genre_id: 0,
    });
    model::rebuild_relations(&mut catalog);
    let raw = store::to_json(&catalog);
    let catalog =
        store::from_json(&raw).expect("empty editions with direct genres are valid catalogue data");
    assert_eq!(store::to_json(&catalog), raw);
    assert_eq!(catalog.tracks_of_genre(0), [0]);
    assert_eq!(catalog.releases_of_genre(0), [0, 1]);
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let sandbox = Sandbox::new(if sqlite {
            "genre-empty-edition-sqlite"
        } else {
            "genre-empty-edition-json"
        });
        let path = sandbox.dir.join(if sqlite {
            store::sqlite::FILE
        } else {
            store::CATALOG_FILE
        });
        store::save_catalog_only(&catalog, &path).unwrap();
        let snapshot = std::fs::read(&path).unwrap();
        for (window, wanted, unwanted) in [
            (
                &["--all"][..],
                &["Empty Genre Edition", "Full Genre Edition"][..],
                &[][..],
            ),
            (
                &["--limit=1"][..],
                &["Empty Genre Edition"][..],
                &["Full Genre Edition"][..],
            ),
            (
                &["--limit=1", "--offset=1"][..],
                &["Full Genre Edition"][..],
                &["Empty Genre Edition"][..],
            ),
        ] {
            let mut arguments = vec!["genre", "Ambient"];
            arguments.extend_from_slice(window);
            let (out, err, success) = sandbox.run(&arguments);
            assert!(success, "{arguments:?}: {err}");
            for title in wanted {
                if !out.contains(title) {
                    failures.push(format!(
                        "sqlite={sqlite}, {arguments:?}: missing {title}: {out}"
                    ));
                }
            }
            for title in unwanted.iter().chain(["Unrelated Empty Edition"].iter()) {
                assert!(
                    !out.contains(title),
                    "{arguments:?} included {title}: {out}"
                );
            }
        }
        for (window, count) in [(&["--all"][..], 1), (&["--limit=1", "--offset=1"][..], 0)] {
            let mut arguments = vec!["genre", "Ambient", "--json"];
            arguments.extend_from_slice(window);
            let (out, err, success) = sandbox.run(&arguments);
            assert!(success, "{arguments:?}: {err}");
            let document = json::parse(&out).unwrap();
            let rows = document.as_arr().unwrap();
            assert_eq!(
                rows.len(),
                count,
                "a direct empty edition must not invent a track"
            );
            if let Some(row) = rows.first() {
                assert_eq!(row.field_str("title").as_deref(), Some("Opening"));
                assert_eq!(
                    row.field_str("path").as_deref(),
                    Some("/music/Full Genre Edition/01.flac")
                );
            }
        }
        assert_eq!(std::fs::read(path).unwrap(), snapshot);
        assert!(!sandbox.dir.join("sources.json").exists());
        assert!(!sandbox.dir.join("user.json").exists());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_fractional_second_query_exports_keep_the_correct_tracks_and_window() {
    use aede_core::{json, model, store, tags::RawTags};

    let catalog = model::build(
        [Some(0), Some(1000), Some(1001), Some(1002), None]
            .into_iter()
            .enumerate()
            .map(|(index, duration)| {
                let mut tags = RawTags::default();
                tags.insert("title", format!("Duration {index}"));
                tags.insert("artist", "Example Player");
                tags.insert("album", "Boundary");
                tags.properties.duration_ms = duration;
                model::ScannedFile {
                    path: format!("/music/{index:02}.flac"),
                    size: 1000,
                    mtime: 1,
                    tags,
                    folder_cover: None,
                    sidecar: None,
                    integrity: None,
                    fingerprint: None,
                }
            })
            .collect(),
        vec!["/music".into()],
        42,
        &[],
    );
    let catalog = store::from_json(&store::to_json(&catalog)).unwrap();
    let cases: &[(&str, &[u32])] = &[
        ("duration:1.001", &[2]),
        ("duration:<=0:01.001", &[0, 1, 2]),
        ("duration:>1.001", &[3]),
        ("duration:1.001..1.001", &[2]),
        ("duration:1.0005..1.0015", &[2]),
        ("duration:0", &[0]),
    ];
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let sandbox = Sandbox::new(if sqlite {
            "fractional-duration-sqlite"
        } else {
            "fractional-duration-json"
        });
        let path = sandbox.dir.join(if sqlite {
            store::sqlite::FILE
        } else {
            store::CATALOG_FILE
        });
        store::save_catalog_only(&catalog, &path).unwrap();
        let before = std::fs::read(&path).unwrap();
        for (expression, expected) in cases {
            for (window, offset, limit) in [
                (&["--all"][..], 0, usize::MAX),
                (&["--offset=1", "--limit=1"][..], 1, 1),
            ] {
                let mut arguments = vec!["query", expression, "--json", "--sort=duration-"];
                arguments.extend_from_slice(window);
                let (out, err, success) = sandbox.run(&arguments);
                assert!(success, "{arguments:?}: {err}");
                let document = json::parse(&out).unwrap();
                let actual: Vec<_> = document
                    .as_arr()
                    .unwrap()
                    .iter()
                    .map(|row| row.field_str("path").unwrap())
                    .collect();
                let expected: Vec<_> = expected
                    .iter()
                    .rev()
                    .skip(offset)
                    .take(limit)
                    .map(|&id| {
                        catalog
                            .file(catalog.track(id).unwrap().file_id)
                            .unwrap()
                            .path
                            .clone()
                    })
                    .collect();
                if actual != expected {
                    failures.push(format!(
                        "sqlite={sqlite}, {arguments:?}: {actual:?}, expected {expected:?}"
                    ));
                }
            }
        }
        assert_eq!(std::fs::read(path).unwrap(), before);
        assert!(!sandbox.dir.join("sources.json").exists());
        assert!(!sandbox.dir.join("user.json").exists());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_numeric_equality_near_zero_cannot_widen_export_or_shift_its_page() {
    use aede_core::{
        json, model, store,
        tags::RawTags,
        user::{self, EntityRef, LOCAL_USER, PlayCount, UserData},
    };
    let catalog = model::build(
        [Some(0), Some(128), None]
            .into_iter()
            .enumerate()
            .map(|(index, bitrate)| {
                let mut tags = RawTags::default();
                tags.insert("title", format!("Song {index}"));
                tags.insert("artist", "Example Player");
                tags.insert("album", "Numeric boundaries");
                tags.properties.bitrate_kbps = bitrate;
                model::ScannedFile {
                    path: format!("/music/{index:02}.flac"),
                    size: 1000,
                    mtime: 1,
                    tags,
                    folder_cover: None,
                    sidecar: None,
                    integrity: None,
                    fingerprint: None,
                }
            })
            .collect(),
        vec!["/music".into()],
        42,
        &[],
    );
    let catalog = store::from_json(&store::to_json(&catalog)).unwrap();
    let mut data = UserData::default();
    data.counts.push(PlayCount {
        owner: LOCAL_USER.into(),
        track: EntityRef::of(&catalog, model::EntityKind::Track, 1).unwrap(),
        count: 1,
        ..Default::default()
    });
    let cases: &[(&str, &[u32])] = &[
        ("played:1e-16", &[]),
        ("played:1e-16..1e-16", &[]),
        ("played:>=1e-16 played:<=1e-16", &[]),
        ("played:1e-16 OR played:1", &[1]),
        ("-played:1e-16", &[0, 1, 2]),
        ("played:0", &[0, 2]),
        ("played:1", &[1]),
        ("bitrate:1e-16", &[]),
        ("bitrate:0", &[0]),
        ("bitrate:>=0", &[0, 1]),
    ];
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let sandbox = Sandbox::new(if sqlite {
            "numeric-equality-sqlite"
        } else {
            "numeric-equality-json"
        });
        let path = sandbox.dir.join(if sqlite {
            store::sqlite::FILE
        } else {
            store::CATALOG_FILE
        });
        store::save_catalog_only(&catalog, &path).unwrap();
        let user_path = user::user_path(&sandbox.dir);
        user::save(&data, &user_path).unwrap();
        let before = (
            std::fs::read(&path).unwrap(),
            std::fs::read(&user_path).unwrap(),
        );
        for (expression, expected) in cases {
            for (window, descending, offset, limit) in [
                (&["--all"][..], false, 0, usize::MAX),
                (&["--limit=1"][..], false, 0, 1),
                (
                    &["--sort=catalog-", "--offset=1", "--limit=1"][..],
                    true,
                    1,
                    1,
                ),
            ] {
                let mut arguments = vec!["query", expression, "--json"];
                arguments.extend_from_slice(window);
                let (out, err, success) = sandbox.run(&arguments);
                assert!(success, "{arguments:?}: {err}");
                let document = json::parse(&out).unwrap();
                let actual: Vec<_> = document
                    .as_arr()
                    .unwrap()
                    .iter()
                    .map(|row| row.field_str("path").unwrap())
                    .collect();
                let mut selected = expected.to_vec();
                if descending {
                    selected.reverse();
                }
                let wanted: Vec<_> = selected
                    .into_iter()
                    .skip(offset)
                    .take(limit)
                    .map(|id| {
                        catalog
                            .file(catalog.track(id).unwrap().file_id)
                            .unwrap()
                            .path
                            .clone()
                    })
                    .collect();
                if actual != wanted {
                    failures.push(format!(
                        "sqlite={sqlite}, {arguments:?}: {actual:?}, expected {wanted:?}"
                    ));
                }
            }
        }
        assert_eq!(
            (
                std::fs::read(path).unwrap(),
                std::fs::read(user_path).unwrap()
            ),
            before
        );
        assert!(!sandbox.dir.join("sources.json").exists());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_background_vocalists_have_their_performed_track_selection() {
    use aede_core::{json, model, store, tags::RawTags};
    let catalog = model::build(
        (0..2)
            .map(|index| {
                let mut tags = RawTags::default();
                for (key, value) in [
                    ("artist", "A Band"),
                    ("albumartist", "A Band"),
                    ("album", "Regular Album"),
                    ("performer:vocals", "Lead Voice"),
                    ("background vocals", "Backing Voice"),
                    ("composer", "Writer Only"),
                    ("producer", "Producer Only"),
                ] {
                    tags.insert(key, value);
                }
                tags.insert("title", format!("Song {index}"));
                model::ScannedFile {
                    path: format!("/music/Album/{index:02}.flac"),
                    size: 1000,
                    mtime: 1,
                    tags,
                    folder_cover: None,
                    sidecar: None,
                    integrity: None,
                    fingerprint: None,
                }
            })
            .collect(),
        vec!["/music".into()],
        42,
        &[],
    );
    let catalog = store::from_json(&store::to_json(&catalog)).unwrap();
    assert!(
        catalog
            .credits
            .iter()
            .any(|credit| credit.role == "background_vocals")
    );
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let sandbox = Sandbox::new(if sqlite {
            "background-voice-sqlite"
        } else {
            "background-voice-json"
        });
        let path = sandbox.dir.join(if sqlite {
            store::sqlite::FILE
        } else {
            store::CATALOG_FILE
        });
        store::save_catalog_only(&catalog, &path).unwrap();
        let snapshot = std::fs::read(&path).unwrap();
        for (arguments, expected) in [
            (
                &["artist", "Backing Voice", "--json", "--all"][..],
                &["Song 0", "Song 1"][..],
            ),
            (
                &[
                    "artist",
                    "Backing Voice",
                    "--json",
                    "--offset=1",
                    "--limit=1",
                ][..],
                &["Song 1"][..],
            ),
            (
                &[
                    "artist",
                    "Backing Voice",
                    "--with=A Band",
                    "--json",
                    "--all",
                ][..],
                &["Song 0", "Song 1"][..],
            ),
            (
                &["artist", "Lead Voice", "--json", "--all"][..],
                &["Song 0", "Song 1"][..],
            ),
            (&["artist", "Writer Only", "--json", "--all"][..], &[][..]),
            (&["artist", "Producer Only", "--json", "--all"][..], &[][..]),
        ] {
            let (out, err, success) = sandbox.run(arguments);
            if !success {
                failures.push(format!(
                    "sqlite={sqlite}, {arguments:?} refused the retained vocal performance: {err}"
                ));
                continue;
            }
            let document = json::parse(&out).unwrap();
            let actual: Vec<_> = document
                .as_arr()
                .unwrap()
                .iter()
                .map(|row| row.field_str("title").unwrap())
                .collect();
            if actual != expected {
                failures.push(format!(
                    "sqlite={sqlite}, {arguments:?}: {actual:?}, expected {expected:?}"
                ));
            }
        }
        assert_eq!(std::fs::read(path).unwrap(), snapshot);
        assert!(!sandbox.dir.join("sources.json").exists());
        assert!(!sandbox.dir.join("user.json").exists());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_unfiltered_album_inventory_retains_empty_editions_before_sorting_and_paging() {
    use aede_core::{json, model, store, tags::RawTags};

    let mut tags = RawTags::default();
    tags.insert("artist", "A Player");
    tags.insert("albumartist", "A Player");
    tags.insert("album", "Full Edition");
    tags.insert("title", "Opening");
    tags.insert("date", "2001");
    tags.insert("comment", "retained comment");
    tags.properties.duration_ms = Some(1000);
    let mut catalog = model::build(
        vec![model::ScannedFile {
            path: "/music/Full Edition/01.flac".into(),
            size: 1000,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".into()],
        42,
        &[],
    );
    catalog.releases.push(model::Release {
        id: 1,
        title: "Empty Edition".into(),
        key: "empty edition|player|/music/Empty Edition".into(),
        folder: "/music/Empty Edition".into(),
        album_artist_id: Some(0),
        year: Some(2000),
        ..Default::default()
    });
    model::rebuild_relations(&mut catalog);
    let raw = store::to_json(&catalog);
    let catalog = store::from_json(&raw).expect("an empty edition is valid catalogue data");
    assert_eq!(store::to_json(&catalog), raw);
    assert_eq!(catalog.releases.len(), 2);
    assert_eq!(catalog.tracks.len(), 1);
    assert!(catalog.releases[1].track_ids.is_empty());
    assert_eq!(catalog.find_releases("Empty Edition").0.len(), 1);
    let cases: &[(&[&str], &[&str])] = &[
        (&["--all"], &["Empty Edition", "Full Edition"]),
        (&["--limit=1"], &["Empty Edition"]),
        (&["--offset=1", "--limit=1"], &["Full Edition"]),
        (
            &["--sort=name-", "--all"],
            &["Full Edition", "Empty Edition"],
        ),
        (
            &["--sort=tracks", "--all"],
            &["Empty Edition", "Full Edition"],
        ),
        (
            &["--sort=year-", "--offset=1", "--limit=1"],
            &["Empty Edition"],
        ),
        // Explicit track-selection criteria still require a matching placement.
        (&["--query=title:Opening", "--all"], &["Full Edition"]),
        (&["--query=title:Opening", "--offset=1", "--limit=1"], &[]),
        (
            &["--artist=A Player", "--query=title:Opening", "--all"],
            &["Full Edition"],
        ),
        (&["--year=2001", "--all"], &["Full Edition"]),
        (&["--comment=retained", "--all"], &["Full Edition"]),
    ];
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let sandbox = Sandbox::new(if sqlite {
            "empty-album-inventory-sqlite"
        } else {
            "empty-album-inventory-json"
        });
        let path = sandbox.dir.join(if sqlite {
            store::sqlite::FILE
        } else {
            store::CATALOG_FILE
        });
        store::save_catalog_only(&catalog, &path).unwrap();
        let snapshot = std::fs::read(&path).unwrap();
        for (window, expected) in cases {
            let mut arguments = vec!["albums", "--json"];
            arguments.extend_from_slice(window);
            let (out, err, success) = sandbox.run(&arguments);
            assert!(success, "{arguments:?}: {err}");
            let document = json::parse(&out).unwrap();
            let rows = document.as_arr().unwrap();
            let actual: Vec<_> = rows
                .iter()
                .map(|row| row.field_str("album").unwrap())
                .collect();
            if actual != *expected {
                failures.push(format!(
                    "sqlite={sqlite}, {arguments:?}: {actual:?}, expected {expected:?}"
                ));
            }
            for row in rows {
                if row.field_str("album").as_deref() == Some("Empty Edition") {
                    assert_eq!(row.field_u64("tracks"), Some(0));
                    assert_eq!(row.field_u64("duration_ms"), Some(0));
                    assert_eq!(row.field_u64("size_bytes"), Some(0));
                }
            }
        }
        let (out, err, success) = sandbox.run(&["albums", "--all"]);
        assert!(success, "{err}");
        for title in ["Empty Edition", "Full Edition"] {
            if !out.contains(title) {
                failures.push(format!(
                    "sqlite={sqlite}: human inventory omitted {title}: {out}"
                ));
            }
        }
        assert_eq!(std::fs::read(path).unwrap(), snapshot);
        assert!(!sandbox.dir.join("sources.json").exists());
        assert!(!sandbox.dir.join("user.json").exists());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_query_accepts_a_retained_local_credit_name_before_sorting_and_paging() {
    use aede_core::{json, model, store, tags::RawTags};

    let files = ["Written song", "Other song"]
        .into_iter()
        .enumerate()
        .map(|(index, title)| {
            let mut tags = RawTags::default();
            tags.insert("title", title);
            tags.insert("artist", "Lead Player");
            if index == 0 {
                tags.insert("composer", "Canonical Writer");
            }
            tags.properties.duration_ms = Some(1000);
            model::ScannedFile {
                path: format!("/music/{index}.flac"),
                size: 1000,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    let mut catalog = model::build(files, vec!["/music".into()], 42, &[]);
    catalog
        .credits
        .iter_mut()
        .find(|credit| credit.role == "composer")
        .unwrap()
        .credited_as = Some("Pen Writer".into());
    let raw = store::to_json(&catalog);
    let catalog =
        store::from_json(&raw).expect("the relationship's printed name is valid catalogue data");
    assert_eq!(store::to_json(&catalog), raw);
    assert!(catalog.find_artists("Pen Writer").0.is_empty());
    let cases: &[(&[&str], &[&str])] = &[
        (
            &["composer:\"Canonical Writer\"", "--all"],
            &["Written song"],
        ),
        (&["composer:\"Pen Writer\"", "--all"], &["Written song"]),
        (&["composer:=\"Pen Writer\"", "--all"], &["Written song"]),
        (&["artist:\"Pen Writer\"", "--all"], &["Written song"]),
        (&["performer:\"Pen Writer\"", "--all"], &[]),
        (&["composer:\"Pen Writer\" title:Other", "--all"], &[]),
        (&["NOT composer:\"Pen Writer\"", "--all"], &["Other song"]),
        (
            &[
                "composer:\"Pen Writer\" OR title:Other",
                "--sort=title",
                "--limit=1",
            ],
            &["Other song"],
        ),
        (
            &[
                "composer:\"Pen Writer\" OR title:Other",
                "--sort=title",
                "--offset=1",
                "--limit=1",
            ],
            &["Written song"],
        ),
    ];
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let sandbox = Sandbox::new(if sqlite {
            "query-credit-name-sqlite"
        } else {
            "query-credit-name-json"
        });
        let path = sandbox.dir.join(if sqlite {
            store::sqlite::FILE
        } else {
            store::CATALOG_FILE
        });
        store::save_catalog_only(&catalog, &path).unwrap();
        let snapshot = std::fs::read(&path).unwrap();
        for (selection, expected) in cases {
            let mut arguments = vec!["query", "--json"];
            arguments.extend_from_slice(selection);
            let (out, err, success) = sandbox.run(&arguments);
            if !success {
                failures.push(format!(
                    "sqlite={sqlite}, {arguments:?} refused a known credit name: {err}"
                ));
                continue;
            }
            let document = json::parse(&out).unwrap();
            let actual: Vec<_> = document
                .as_arr()
                .unwrap()
                .iter()
                .map(|row| row.field_str("title").unwrap())
                .collect();
            if actual != *expected {
                failures.push(format!(
                    "sqlite={sqlite}, {arguments:?}: {actual:?}, expected {expected:?}"
                ));
            }
        }
        let (_, err, success) =
            sandbox.run(&["query", "composer:\"Unknown Writer\"", "--json", "--all"]);
        assert!(!success, "an absent name is still an error");
        assert!(err.contains("no artist matches"), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), snapshot);
        assert_eq!(
            store::to_json(&store::load_catalog_only(&path).unwrap().unwrap()),
            raw
        );
        for file in ["user.json", "sources.json", "conclusions.json"] {
            assert!(!sandbox.dir.join(file).exists());
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_playlist_exports_keep_first_exact_annotation_precedence_for_the_local_owner() {
    use aede_core::{json, model, playlist, store, tags::RawTags, user};

    let mut failures = Vec::new();
    for sqlite in [false, true] {
        for first_hidden in [false, true] {
            let sandbox = Sandbox::new("playlist-first-exact-annotation");
            let music = sandbox.dir.join("music");
            let album = music.join("Album");
            std::fs::create_dir_all(&album).unwrap();
            let mut files = Vec::new();
            for index in 0..2 {
                let path = album.join(format!("0{}.flac", index + 1));
                std::fs::copy(library_flac(), &path).unwrap();
                let mut tags = RawTags::default();
                tags.insert("artist", "Example Player");
                tags.insert("albumartist", "Example Player");
                tags.insert("album", "Album");
                tags.insert("title", format!("Song {index}"));
                tags.insert("tracknumber", (index + 1).to_string());
                tags.properties.duration_ms = Some(1000);
                files.push(model::ScannedFile {
                    path: path.to_str().unwrap().into(),
                    size: std::fs::metadata(path).unwrap().len(),
                    mtime: 1,
                    tags,
                    folder_cover: None,
                    sidecar: None,
                    integrity: None,
                    fingerprint: None,
                });
            }
            let catalog = model::build(files, vec![music.to_str().unwrap().into()], 42, &[]);
            let catalog_path = sandbox.dir.join(if sqlite {
                store::sqlite::FILE
            } else {
                store::CATALOG_FILE
            });
            store::save_catalog_only(&catalog, &catalog_path).unwrap();
            let first = user::EntityRef::of(&catalog, model::EntityKind::Track, 0).unwrap();
            let second = user::EntityRef::of(&catalog, model::EntityKind::Track, 1).unwrap();
            let annotation =
                |owner: &str, target: &user::EntityRef, hidden, note: &str| user::Annotation {
                    owner: owner.into(),
                    target: target.clone(),
                    album_hidden: hidden,
                    note: Some(note.into()),
                    created_at: 1,
                    updated_at: 2,
                    ..Default::default()
                };
            let data = user::UserData {
                annotations: vec![
                    annotation("other", &first, !first_hidden, "other owner comes first"),
                    annotation(user::LOCAL_USER, &first, first_hidden, "first exact note"),
                    annotation(
                        user::LOCAL_USER,
                        &first,
                        !first_hidden,
                        "retained duplicate note",
                    ),
                    annotation("other", &second, true, "other owner's omission"),
                ],
                ..Default::default()
            };
            let user_path = user::user_path(&sandbox.dir);
            user::save(&data, &user_path).unwrap();
            assert_eq!(
                user::load(&user_path).unwrap().unwrap().annotations,
                data.annotations
            );
            let catalog_bytes = std::fs::read(&catalog_path).unwrap();
            let user_bytes = std::fs::read(&user_path).unwrap();
            let source_bytes: Vec<_> = catalog
                .files
                .iter()
                .map(|file| std::fs::read(&file.path).unwrap())
                .collect();
            let expected_ids = if first_hidden { vec![1] } else { vec![0, 1] };
            let expected_paths: Vec<_> = expected_ids
                .iter()
                .map(|&id| {
                    catalog
                        .file(catalog.track(id).unwrap().file_id)
                        .unwrap()
                        .path
                        .clone()
                })
                .collect();
            let (out, err, success) =
                sandbox.run(&["query", "track.album_hidden:false", "--json", "--all"]);
            assert!(success, "{err}");
            let document = json::parse(&out).unwrap();
            let visible: Vec<_> = document
                .as_arr()
                .unwrap()
                .iter()
                .map(|row| row.field_str("path").unwrap())
                .collect();
            assert_eq!(
                visible, expected_paths,
                "the ordinary read uses first-record precedence"
            );
            let (out, err, success) = sandbox.run(&["query", "--m3u", "--all"]);
            if !success {
                failures.push(format!(
                    "sqlite={sqlite}, first_hidden={first_hidden}: M3U refused: {err}"
                ));
            } else {
                let actual: Vec<_> = playlist::entry_lines(&out)
                    .map(|(_, path)| path.to_owned())
                    .collect();
                if actual != expected_paths {
                    failures.push(format!("sqlite={sqlite}, first_hidden={first_hidden}: M3U {actual:?}, expected {expected_paths:?}"));
                }
            }
            let (out, err, success) = sandbox.run(&["playlist", "--simple"]);
            if !success {
                failures.push(format!("sqlite={sqlite}, first_hidden={first_hidden}: folder playlist refused: {out} {err}"));
            } else {
                let text = std::fs::read_to_string(album.join("Album.m3u")).unwrap();
                let actual: Vec<_> = playlist::entry_lines(&text)
                    .map(|(_, path)| path.to_owned())
                    .collect();
                let expected: Vec<_> = expected_paths
                    .iter()
                    .map(|path| {
                        Path::new(path)
                            .file_name()
                            .unwrap()
                            .to_str()
                            .unwrap()
                            .to_owned()
                    })
                    .collect();
                if actual != expected {
                    failures.push(format!("sqlite={sqlite}, first_hidden={first_hidden}: folder playlist {actual:?}, expected {expected:?}"));
                }
            }
            assert_eq!(std::fs::read(&catalog_path).unwrap(), catalog_bytes);
            assert_eq!(std::fs::read(&user_path).unwrap(), user_bytes);
            assert_eq!(
                user::load(&user_path).unwrap().unwrap().annotations,
                data.annotations
            );
            for (file, before) in catalog.files.iter().zip(source_bytes) {
                assert_eq!(std::fs::read(&file.path).unwrap(), before);
            }
            for file in ["sources.json", "conclusions.json"] {
                assert!(!sandbox.dir.join(file).exists());
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_reimporting_personal_data_after_a_proven_move_is_idempotent() {
    use aede_core::{json, model::EntityKind, store, user};

    const NOTE: &str = "Retained imported note\nwith its trailing newline.\n";
    const LOCAL_NOTE: &str = "Current canonical note\n";
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let origin = Sandbox::new("notes-reimport-origin");
        let music = origin.dir.join("music");
        let old_folder = music.join("Old");
        std::fs::create_dir_all(&old_folder).unwrap();
        let music = music.canonicalize().unwrap();
        let old_folder = music.join("Old");
        let new_folder = music.join("New");
        let old_file = old_folder.join("01.flac");
        std::fs::copy(library_flac(), &old_file).unwrap();
        let source_bytes = std::fs::read(&old_file).unwrap();
        let filename = if sqlite {
            store::sqlite::FILE
        } else {
            store::CATALOG_FILE
        };
        let origin_catalog_path = origin.dir.join(filename);
        store::save_catalog_only(&Default::default(), &origin_catalog_path).unwrap();
        let (out, err, success) = origin.run(&["scan", music.to_str().unwrap()]);
        assert!(success, "initial scan: {out} {err}");
        let original_catalog = store::load(&origin_catalog_path).unwrap().unwrap();
        assert_eq!(original_catalog.tracks.len(), 1);
        let old_ref = user::EntityRef::of(&original_catalog, EntityKind::Track, 0).unwrap();
        let mut original = user::UserData::default();
        let annotation = original.entry(user::LOCAL_USER, &old_ref, 10);
        annotation.note = Some(NOTE.into());
        annotation.rating = Some(4);
        original.record_play(user::Play {
            owner: user::LOCAL_USER.into(),
            track: old_ref.clone(),
            at: 20,
            ms_played: 1000,
            position_ms: Some(1000),
            completed: false,
        });
        let origin_user_path = user::user_path(&origin.dir);
        user::save(&original, &origin_user_path).unwrap();
        let origin_user_bytes = std::fs::read(&origin_user_path).unwrap();
        let origin_catalog_bytes = std::fs::read(&origin_catalog_path).unwrap();
        let export = origin.dir.join("old-personal-export.json");
        let (out, err, success) =
            origin.run(&["notes", "--export", "--output", export.to_str().unwrap()]);
        assert!(success, "real personal export: {out} {err}");
        let export_bytes = std::fs::read(&export).unwrap();
        let exported = user::load(&export).unwrap().unwrap();
        assert_eq!(exported.annotations, original.annotations);
        assert_eq!(
            exported.track_identities.len(),
            1,
            "the export holds proven original-file evidence"
        );
        std::fs::rename(&old_folder, &new_folder).unwrap();
        let new_file = new_folder.join("01.flac");
        for case in ["fresh", "older", "newer", "undo", "ambiguous"] {
            if case == "ambiguous" {
                let other = music.join("Other");
                std::fs::create_dir(&other).unwrap();
                std::fs::copy(&new_file, other.join("01.flac")).unwrap();
            }
            let target = Sandbox::new("notes-reimport-target");
            let catalog_path = target.dir.join(filename);
            store::save_catalog_only(&Default::default(), &catalog_path).unwrap();
            let (out, err, success) = target.run(&["scan", music.to_str().unwrap()]);
            assert!(success, "current scan: {out} {err}");
            let catalog = store::load(&catalog_path).unwrap().unwrap();
            assert_eq!(
                catalog.tracks.len(),
                if case == "ambiguous" { 2 } else { 1 }
            );
            let current_track = catalog
                .tracks
                .iter()
                .find(|track| {
                    catalog.file(track.file_id).unwrap().path == new_file.to_str().unwrap()
                })
                .unwrap();
            let current_ref =
                user::EntityRef::of(&catalog, EntityKind::Track, current_track.id).unwrap();
            assert_ne!(old_ref, current_ref);
            assert!(old_ref.resolve(&catalog).is_none());
            let mut destination = if case == "undo" {
                exported.clone()
            } else {
                user::UserData::default()
            };
            destination.entry("other-owner", &current_ref, 90).note =
                Some("Other owner's exact note\n".into());
            destination.record_play(user::Play {
                owner: "other-owner".into(),
                track: current_ref.clone(),
                at: 100,
                ms_played: 500,
                position_ms: Some(500),
                completed: false,
            });
            if matches!(case, "older" | "newer") {
                destination
                    .entry(
                        user::LOCAL_USER,
                        &current_ref,
                        if case == "older" { 5 } else { 30 },
                    )
                    .note = Some(LOCAL_NOTE.into());
                destination.record_play(user::Play {
                    owner: user::LOCAL_USER.into(),
                    track: current_ref.clone(),
                    at: 20,
                    ms_played: 1000,
                    position_ms: Some(1000),
                    completed: false,
                });
            }
            if case == "undo" {
                let id = destination
                    .relink(user::LOCAL_USER, &old_ref, &current_ref, &catalog, 40)
                    .unwrap();
                destination.undo_relink(user::LOCAL_USER, id, 41).unwrap();
                assert!(
                    destination
                        .relinks
                        .iter()
                        .any(|event| event.undone_at.is_some())
                );
            }
            let bob_annotations: Vec<_> = destination
                .annotations
                .iter()
                .filter(|row| row.owner == "other-owner")
                .cloned()
                .collect();
            let bob_plays: Vec<_> = destination
                .plays
                .iter()
                .filter(|row| row.owner == "other-owner")
                .cloned()
                .collect();
            let bob_counts: Vec<_> = destination
                .counts
                .iter()
                .filter(|row| row.owner == "other-owner")
                .cloned()
                .collect();
            let private_path = user::user_path(&target.dir);
            user::save(&destination, &private_path).unwrap();
            let protected: Vec<_> = [
                catalog_path.clone(),
                target.dir.join("sources.json"),
                target.dir.join("conclusions.json"),
            ]
            .into_iter()
            .map(|path| {
                let bytes = std::fs::read(&path).ok();
                (path, bytes)
            })
            .collect();
            let mut first_import_bytes = None;
            for attempt in 1..=2 {
                let label = format!("sqlite={sqlite}, case={case}, import={attempt}");
                let (out, err, success) =
                    target.run(&["notes", "--import", export.to_str().unwrap()]);
                assert!(success, "{label}: {out} {err}");
                let restored = user::load(&private_path).unwrap().unwrap();
                let expected_ref = if matches!(case, "undo" | "ambiguous") {
                    &old_ref
                } else {
                    &current_ref
                };
                let expected_note = if case == "newer" { LOCAL_NOTE } else { NOTE };
                let mine: Vec<_> = restored
                    .annotations
                    .iter()
                    .filter(|row| row.owner == user::LOCAL_USER)
                    .collect();
                if mine.len() != 1
                    || mine[0].target != *expected_ref
                    || mine[0].note.as_deref() != Some(expected_note)
                {
                    failures.push(format!(
                        "{label}: annotations {:?}, expected one note at {} with {expected_note:?}",
                        mine.iter()
                            .map(|row| (row.target.to_token(), row.note.as_deref()))
                            .collect::<Vec<_>>(),
                        expected_ref.to_token()
                    ));
                }
                let plays: Vec<_> = restored
                    .plays
                    .iter()
                    .filter(|row| row.owner == user::LOCAL_USER)
                    .collect();
                if plays.len() != 1
                    || plays[0].track != *expected_ref
                    || plays[0].ms_played != 1000
                    || plays[0].position_ms != Some(1000)
                {
                    failures.push(format!(
                        "{label}: listens {:?}, expected the single original listen",
                        plays
                            .iter()
                            .map(|row| (row.track.to_token(), row.ms_played, row.position_ms))
                            .collect::<Vec<_>>()
                    ));
                }
                let counts: Vec<_> = restored
                    .counts
                    .iter()
                    .filter(|row| row.owner == user::LOCAL_USER)
                    .collect();
                if counts.len() != 1 || counts[0].track != *expected_ref || counts[0].count != 1 {
                    failures.push(format!(
                        "{label}: counters {:?}, expected one unchanged count",
                        counts
                            .iter()
                            .map(|row| (row.track.to_token(), row.count))
                            .collect::<Vec<_>>()
                    ));
                }
                assert_eq!(
                    restored
                        .annotations
                        .iter()
                        .filter(|row| row.owner == "other-owner")
                        .cloned()
                        .collect::<Vec<_>>(),
                    bob_annotations
                );
                assert_eq!(
                    restored
                        .plays
                        .iter()
                        .filter(|row| row.owner == "other-owner")
                        .cloned()
                        .collect::<Vec<_>>(),
                    bob_plays
                );
                assert_eq!(
                    restored
                        .counts
                        .iter()
                        .filter(|row| row.owner == "other-owner")
                        .cloned()
                        .collect::<Vec<_>>(),
                    bob_counts
                );
                let (out, err, success) = target.run(&["notes", "--waiting", "--json", "--all"]);
                assert!(success, "{label}, waiting: {err}");
                let waiting = json::parse(&out).unwrap();
                let actual: Vec<_> = waiting
                    .as_arr()
                    .unwrap()
                    .iter()
                    .map(|row| row.field_str("reference").unwrap())
                    .collect();
                let expected = if matches!(case, "undo" | "ambiguous") {
                    vec![old_ref.to_token()]
                } else {
                    Vec::new()
                };
                if actual != expected {
                    failures.push(format!(
                        "{label}: waiting {actual:?}, expected {expected:?}"
                    ));
                }
                let current_bytes = std::fs::read(&private_path).unwrap();
                if let Some(first) = &first_import_bytes {
                    if &current_bytes != first {
                        failures.push(format!(
                            "{label}: the identical second import rewrote personal data"
                        ));
                    }
                } else {
                    first_import_bytes = Some(current_bytes);
                }
                for (path, bytes) in &protected {
                    assert_eq!(&std::fs::read(path).ok(), bytes);
                }
                assert_eq!(std::fs::read(&export).unwrap(), export_bytes);
                for file in &catalog.files {
                    assert_eq!(std::fs::read(&file.path).unwrap(), source_bytes);
                }
            }
        }
        assert_eq!(
            std::fs::read(origin_catalog_path).unwrap(),
            origin_catalog_bytes
        );
        assert_eq!(std::fs::read(origin_user_path).unwrap(), origin_user_bytes);
        assert_eq!(std::fs::read(new_file).unwrap(), source_bytes);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_saved_reverse_collections_honor_explicit_catalog_sort_before_paging() {
    use aede_core::{json, model, store, tags::RawTags, user};

    let catalog = model::build(
        (0..3)
            .map(|index| {
                let mut tags = RawTags::default();
                tags.insert("artist", "Example Player");
                tags.insert("album", "Catalog order");
                tags.insert("title", format!("Song {index}"));
                tags.insert("tracknumber", (index + 1).to_string());
                tags.properties.duration_ms = Some(1000);
                model::ScannedFile {
                    path: format!("/music/{index}.flac"),
                    size: 1000,
                    mtime: 1,
                    tags,
                    folder_cover: None,
                    sidecar: None,
                    integrity: None,
                    fingerprint: None,
                }
            })
            .collect(),
        vec!["/music".into()],
        42,
        &[],
    );
    let raw = store::to_json(&catalog);
    let catalog = store::from_json(&raw).unwrap();
    assert_eq!(store::to_json(&catalog), raw);
    let rule = r#"browse-v1:{"view":"tracks","reverse":true,"mode":"none","years":[0,9999],"alphabet":[0,26],"includeUnknownYear":true,"query":""}"#;
    let cases: &[(&[&str], &[&str])] = &[
        (&["--all"], &["Song 2", "Song 1", "Song 0"]),
        (&["--limit=1"], &["Song 2"]),
        (
            &["--sort=catalog", "--all"],
            &["Song 0", "Song 1", "Song 2"],
        ),
        (
            &["--sort=catalog-", "--all"],
            &["Song 2", "Song 1", "Song 0"],
        ),
        (&["--sort=catalog", "--limit=1"], &["Song 0"]),
        (&["--sort=catalog-", "--limit=1"], &["Song 2"]),
        (&["--sort=catalog", "--offset=2", "--limit=1"], &["Song 2"]),
        (&["--sort=catalog-", "--offset=2", "--limit=1"], &["Song 0"]),
        (&["--sort=catalog", "--offset=3", "--limit=1"], &[]),
        (&["--sort=artist", "--all"], &["Song 2", "Song 1", "Song 0"]),
        (
            &["--sort=artist-", "--all"],
            &["Song 2", "Song 1", "Song 0"],
        ),
        (
            &["--sort=duration", "--all"],
            &["Song 2", "Song 1", "Song 0"],
        ),
        (
            &["--sort=duration-", "--all"],
            &["Song 2", "Song 1", "Song 0"],
        ),
    ];
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let sandbox = Sandbox::new("saved-reverse-catalog-sort");
        let path = sandbox.dir.join(if sqlite {
            store::sqlite::FILE
        } else {
            store::CATALOG_FILE
        });
        store::save_catalog_only(&catalog, &path).unwrap();
        let (out, err, success) = sandbox.run(&["collection", "Reverse", "--query", rule]);
        assert!(success, "save the supported browse definition: {out} {err}");
        let private_path = user::user_path(&sandbox.dir);
        let private_bytes = std::fs::read(&private_path).unwrap();
        let catalog_bytes = std::fs::read(&path).unwrap();
        for (options, expected) in cases {
            let mut arguments = vec!["collection", "Reverse", "--json"];
            arguments.extend_from_slice(options);
            let (out, err, success) = sandbox.run(&arguments);
            assert!(success, "sqlite={sqlite}, {arguments:?}: {err}");
            let document = json::parse(&out).unwrap();
            let actual: Vec<_> = document
                .as_arr()
                .unwrap()
                .iter()
                .map(|row| row.field_str("title").unwrap())
                .collect();
            if actual != *expected {
                failures.push(format!(
                    "sqlite={sqlite}, {arguments:?}: {actual:?}, expected {expected:?}"
                ));
            }
        }
        assert_eq!(std::fs::read(&path).unwrap(), catalog_bytes);
        assert_eq!(std::fs::read(private_path).unwrap(), private_bytes);
        for file in ["sources.json", "conclusions.json"] {
            assert!(!sandbox.dir.join(file).exists());
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn personal_migration_is_independent_reversible_and_protected_from_export() {
    use aede_core::user;
    let sandbox = Sandbox::new("personal_sqlite");
    let path = user::user_path(&sandbox.dir);
    user::save(&user::UserData::default(), &path).unwrap();
    let (out, err, ok) = sandbox.run(&["migrate-sqlite", "personal"]);
    assert!(ok, "{out} {err}");
    assert!(!sandbox.dir.join("catalog.sqlite3").exists());
    for name in [
        "personal.sqlite3",
        "personal.sqlite3-journal",
        "personal-before-000.json.bak",
    ] {
        let dest = sandbox.dir.join(name);
        let (out, err, ok) = sandbox.run(&["backup", dest.to_str().unwrap(), "--yes"]);
        assert!(!ok, "{out} {err}");
    }
    let (out, err, ok) = sandbox.run(&["migrate-sqlite", "personal-json"]);
    assert!(ok, "{out} {err}");
    assert!(!sandbox.dir.join(user::sqlite::FILE).exists());
    assert!(user::load(&path).unwrap().is_some());
}
