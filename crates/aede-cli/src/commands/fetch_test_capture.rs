//! Capture a single offline unit-test scenario without changing global stdout or environment.

pub(super) fn current_test(marker: &str, value: &str) -> std::process::Output {
    let thread = std::thread::current();
    let name = thread.name().expect("a named test thread");
    std::process::Command::new(std::env::current_exe().expect("the test executable"))
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(marker, value)
        .env("NO_COLOR", "1")
        .output()
        .expect("run the isolated offline test scenario")
}
