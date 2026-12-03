//! Parent-owned desktop bootstrap with bounded stdin credentials and an EOF lifetime lease.
use aede_core::{accounts, clock, json, model, store, store_lock::StoreLock};
use std::io::{BufRead, Read};
use std::path::Path;
use std::sync::Arc;

fn bootstrap(
    data: &Path,
    input: &str,
    control: Option<&aede_server::DesktopControl>,
) -> Result<(Option<aede_server::DesktopTls>, bool), String> {
    let request = json::parse(input).map_err(|_| "invalid desktop bootstrap")?;
    let json::Json::Obj(fields) = &request else {
        return Err("invalid desktop bootstrap".into());
    };
    let interactive = request.get("interactive").is_some();
    let credentials = request.get("username").is_some() || request.get("password").is_some();
    let expected = usize::from(interactive)
        + usize::from(request.get("tls").is_some())
        + if credentials { 2 } else { 0 };
    if fields.len() != expected
        || (!interactive && !credentials)
        || (interactive && request.get("interactive").and_then(json::Json::as_bool) != Some(true))
    {
        return Err("invalid desktop bootstrap".into());
    }
    let tls = request
        .get("tls")
        .map(|value| {
            let json::Json::Obj(fields) = value else {
                return Err("invalid desktop TLS identity".into());
            };
            if fields.len() != 2 {
                return Err("invalid desktop TLS identity".into());
            }
            aede_server::DesktopTls::from_pem(
                value
                    .get("certificate")
                    .and_then(json::Json::as_str)
                    .ok_or("missing desktop TLS certificate")?,
                value
                    .get("private_key")
                    .and_then(json::Json::as_str)
                    .ok_or("missing desktop TLS private key")?,
            )
        })
        .transpose()?;
    if interactive && tls.is_none() {
        return Err("interactive desktop hosting requires TLS".into());
    }
    let credentials = if credentials {
        Some((
            request
                .get("username")
                .and_then(json::Json::as_str)
                .ok_or("missing desktop username")?,
            request
                .get("password")
                .and_then(json::Json::as_str)
                .ok_or("missing desktop password")?,
        ))
    } else {
        None
    };
    let guard = match control {
        Some(control) => StoreLock::acquire_while(data, || !control.is_shutdown_requested()),
        None => StoreLock::acquire(data).map(Some),
    }
    .map_err(|_| "desktop data is busy")?;
    let Some(_guard) = guard else {
        return Ok((tls, false));
    };
    let account_path = accounts::accounts_path(data);
    let current =
        accounts::load(&account_path).map_err(|_| "desktop credentials are unreadable")?;
    let mut initialized = current.as_ref().is_some_and(|data| {
        !data.all().iter().any(|account| {
            account.id == accounts::LOCAL_OWNER
                && account.username == "phemios-local"
                && account.enabled
                && account.role == accounts::Role::Administrator
        })
    });
    // Hosting an already initialized store grants no session or credential reset.
    if !(interactive && initialized) {
        let (username, password) =
            credentials.ok_or("desktop administrator credentials are required")?;
        if current.as_ref().is_some_and(|data| {
            !data
                .authenticate(username, password)
                .is_some_and(|account| account.role == accounts::Role::Administrator)
        }) {
            return Err("desktop credentials do not match the retained administrator".into());
        }
    }
    let path = store::catalog_path(data);
    let missing = store::load(&path)
        .map_err(|_| "desktop catalog is unreadable")?
        .is_none();
    if control.is_some_and(aede_server::DesktopControl::is_shutdown_requested) {
        return Ok((tls, initialized));
    }
    // Once publication starts, finish the bootstrap stores under this writer lock.
    if missing {
        aede_core::conclusions::load(&aede_core::conclusions::conclusions_path(data))
            .map_err(|_| "desktop conclusions are unreadable")?;
        store::save_catalog_only(
            &model::build(Vec::new(), Vec::new(), clock::now_seconds(), &[]),
            &path,
        )
        .map_err(|_| "desktop catalog could not be created")?;
    }
    if current.is_none() {
        let (username, password) =
            credentials.ok_or("desktop administrator credentials are required")?;
        let current = accounts::Accounts::bootstrap(username, password, clock::now_seconds())?;
        initialized = current
            .find(username)
            .is_some_and(|account| account.username != "phemios-local");
        accounts::save(&current, &account_path)
            .map_err(|_| "desktop credentials could not be saved")?;
    }
    Ok((tls, initialized))
}

pub(super) fn prepare(
    data: &Path,
) -> Result<
    (
        Arc<aede_server::DesktopControl>,
        Option<aede_server::DesktopTls>,
        bool,
    ),
    String,
> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .take(32769)
        .read_until(b'\n', &mut bytes)
        .map_err(|_| "desktop bootstrap input failed")?;
    if bytes.len() > 32768 || bytes.last() != Some(&b'\n') {
        return Err("desktop bootstrap input is oversized or incomplete".into());
    }
    let input = std::str::from_utf8(&bytes).map_err(|_| "desktop bootstrap is not UTF-8")?;
    let control = Arc::new(aede_server::DesktopControl::default());
    let monitor = control.clone();
    std::thread::spawn(move || {
        if let Err(error) = read_control(std::io::stdin().lock(), |force| {
            if force {
                monitor.force_stop();
            } else {
                monitor.shutdown();
            }
        }) {
            eprintln!("Aède desktop control failed: {error}");
            monitor.shutdown();
        }
    });
    let (tls, initialized) = bootstrap(data, input, Some(&control))?;
    Ok((control, tls, initialized))
}

fn read_control(mut input: impl BufRead, mut apply: impl FnMut(bool)) -> Result<(), String> {
    loop {
        let mut line = Vec::new();
        input
            .by_ref()
            .take(129)
            .read_until(b'\n', &mut line)
            .map_err(|_| "desktop control input failed")?;
        if line.is_empty() {
            apply(false);
            return Ok(());
        }
        match line.as_slice() {
            b"{\"desktopCommand\":\"shutdown\"}\n" => apply(false),
            b"{\"desktopCommand\":\"force-stop\"}\n" => apply(true),
            _ => return Err("invalid or oversized desktop control command".into()),
        }
    }
}

#[cfg(test)]
#[path = "desktop_tests.rs"]
mod tests;
