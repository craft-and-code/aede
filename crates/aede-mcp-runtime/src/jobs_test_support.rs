use super::super::*;
use std::{io::Read, path::Path};
const PROFILE: Profile = Profile {
    name: "Fixture",
    binary: "fixture",
    home_env: "FIXTURE_HOME",
    data_env: "FIXTURE_MCP_DATA",
    cli_env: "FIXTURE_MCP_CLI",
};
pub(super) struct Folder(pub(super) PathBuf);
impl Folder {
    pub(super) fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "aede-mcp-fixture-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
pub(super) fn arguments() -> Vec<String> {
    ["--exact", "jobs::tests::support::child", "--nocapture"]
        .map(String::from)
        .into()
}
pub(super) fn runner(folder: &Folder) -> Jobs {
    Jobs::new(PROFILE, std::env::current_exe().unwrap(), folder.0.clone()).unwrap()
}
pub(super) fn complete(jobs: &mut Jobs, id: u64) -> Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let value = jobs.status(id, false).unwrap();
        if value["running"] == false
            && value["stdout"]["complete"] == true
            && value["stderr"]["complete"] == true
            && value["input_complete"] == true
        {
            return value;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "CLI fixture did not finish: {value}"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
#[test]
fn child() {
    // Only a deliberately spawned fixture gets this process-local catalogue location.
    let Some(home) = std::env::var_os("FIXTURE_HOME") else {
        return;
    };
    if !Path::new(&home)
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("aede-mcp-fixture-"))
    {
        return;
    }
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    let value: Value = serde_json::from_str(&text).unwrap();
    println!("{}", value["text"].as_str().unwrap_or("fixture-ready"));
    #[expect(
        clippy::zombie_processes,
        reason = "This fixture deliberately exits before its child; the owning job must retire the inherited process group."
    )]
    if value["descendant"] == true {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "jobs::tests::support::descendant", "--nocapture"])
            .stdin(Stdio::null());
        if value["silent"] == true {
            #[cfg(windows)]
            {
                use std::os::windows::io::AsRawHandle;
                use windows::Win32::Foundation::{
                    HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation,
                };

                // Redirecting the child's stdout and stderr does not clear the
                // inheritance flags on this fixture's original pipe handles.
                let stdout = std::io::stdout();
                let stderr = std::io::stderr();
                for pipe in [stdout.as_raw_handle(), stderr.as_raw_handle()] {
                    // SAFETY: These are live standard handles in the dedicated
                    // fixture process. Change only inheritance, without closing them.
                    unsafe {
                        SetHandleInformation(HANDLE(pipe), HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0))
                    }
                    .unwrap();
                }
            }
            command.stdout(Stdio::null()).stderr(Stdio::null());
        }
        command.spawn().unwrap();
        let marker = Path::new(&home).join("descendant-address");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !marker.exists() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    if value["sleep"] == true {
        std::thread::sleep(std::time::Duration::from_secs(20));
    }
    if let Some(size) = value["bytes"].as_u64() {
        let bytes = vec![b'x'; size as usize];
        std::io::stdout().write_all(&bytes).unwrap();
        std::io::stderr().write_all(&bytes).unwrap();
    }
}

#[test]
fn descendant() {
    let Some(home) = std::env::var_os("FIXTURE_HOME") else {
        return;
    };
    if !Path::new(&home)
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("aede-mcp-fixture-"))
    {
        return;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let marker = Path::new(&home).join("descendant-address");
    let pending = marker.with_extension("tmp");
    std::fs::write(&pending, listener.local_addr().unwrap().to_string()).unwrap();
    std::fs::rename(pending, &marker).unwrap();
    // Bound the fixture even if the group cleanup under test failed.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while marker.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
