//! Platform master keys stay in Keychain, user-scoped DPAPI or the desktop Secret Service.
use crate::secret_storage::{self, KeyStore};
use std::{path::PathBuf, sync::Mutex};
#[cfg(any(target_os = "macos", target_os = "linux"))]
const SERVICE: &str = "fr.craftandcode.aede.console.secrets";
pub(crate) struct NativeKeys {
    root: PathBuf,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    namespace: String,
    cached: Mutex<Option<[u8; 32]>>,
}
fn unavailable() -> String {
    "Le coffre de secrets du système est indisponible. Aucun secret ne sera enregistré en clair."
        .into()
}
impl NativeKeys {
    pub(crate) fn new(root: PathBuf) -> Self {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let namespace = secret_storage::namespace(root.as_os_str().as_encoded_bytes());
        Self {
            root,
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            namespace,
            cached: Mutex::new(None),
        }
    }
}
impl KeyStore for NativeKeys {
    fn key(&self, create: bool) -> Result<[u8; 32], String> {
        retained_key(
            &self.root,
            &self.cached,
            create,
            || self.read(),
            |key| self.save(key),
        )
    }
}
// Pure creation/recovery policy is checked with fictional vaults; OS operations stay in adapters.
fn retained_key(
    root: &std::path::Path,
    cached: &Mutex<Option<[u8; 32]>>,
    create: bool,
    read: impl Fn() -> Result<Option<[u8; 32]>, String>,
    save: impl Fn(&[u8; 32]) -> Result<(), String>,
) -> Result<[u8; 32], String> {
    let mut cached = cached.lock().map_err(|_| unavailable())?;
    if let Some(key) = *cached {
        return Ok(key);
    }
    let key = if let Some(key) = read()? {
        key
    } else {
        if !create {
            return Err(unavailable());
        }
        std::fs::create_dir_all(root).map_err(|_| unavailable())?;
        let initialized = root.join("secret-key.initialized");
        if std::fs::symlink_metadata(&initialized).is_ok() {
            return Err(unavailable());
        }
        let path = root.join("secret-key.pending");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let _file = options.open(&path).map_err(|_| unavailable())?;
        // Every application instance repeats the lookup while holding this creation gate.
        let result = (|| {
            if let Some(key) = read()? {
                return Ok(key);
            }
            let key = secret_storage::generate_key()?;
            save(&key)?;
            if read()? != Some(key) {
                return Err(unavailable());
            }
            Ok(key)
        })();
        drop(_file);
        match result {
            Ok(key) => {
                // Once initialized, an unavailable/locked/deleted OS entry never authorizes a new key.
                std::fs::rename(path, initialized).map_err(|_| unavailable())?;
                key
            }
            Err(error) => {
                // Keep the creation gate: the OS publication may have succeeded ambiguously.
                return Err(error);
            }
        }
    };
    *cached = Some(key);
    Ok(key)
}
#[cfg(target_os = "macos")]
impl NativeKeys {
    fn read(&self) -> Result<Option<[u8; 32]>, String> {
        use security_framework::passwords::get_generic_password;
        match get_generic_password(SERVICE, &self.namespace) {
            Ok(bytes) => bytes.try_into().map(Some).map_err(|_| unavailable()),
            Err(error) if error.code() == -25300 => Ok(None),
            Err(_) => Err(unavailable()),
        }
    }
    fn save(&self, key: &[u8; 32]) -> Result<(), String> {
        security_framework::passwords::set_generic_password(SERVICE, &self.namespace, key)
            .map_err(|_| unavailable())
    }
}
#[cfg(any(target_os = "windows", target_os = "linux"))]
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
#[cfg(any(target_os = "windows", target_os = "linux"))]
fn unhex(text: &[u8]) -> Result<Vec<u8>, String> {
    let text = std::str::from_utf8(text).map_err(|_| unavailable())?.trim();
    if text.len() > 16384
        || !text.len().is_multiple_of(2)
        || !text.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(unavailable());
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| unavailable()))
        .collect()
}
#[cfg(any(target_os = "windows", target_os = "linux"))]
fn helper(
    mut command: std::process::Command,
    input: &[u8],
) -> Result<(bool, Vec<u8>, bool), String> {
    use std::{
        io::{Read, Write},
        process::Stdio,
        time::{Duration, Instant},
    };
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|_| unavailable())?;
    let result = (|| {
        child
            .stdin
            .take()
            .ok_or_else(unavailable)?
            .write_all(input)
            .map_err(|_| unavailable())?;
        let deadline = Instant::now() + Duration::from_secs(60);
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|_| unavailable())? {
                break status;
            }
            if Instant::now() >= deadline {
                return Err(unavailable());
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let mut bytes = vec![];
        child
            .stdout
            .take()
            .ok_or_else(unavailable)?
            .take(16385)
            .read_to_end(&mut bytes)
            .map_err(|_| unavailable())?;
        if bytes.len() > 16384 {
            return Err(unavailable());
        }
        let mut diagnostic = vec![];
        child
            .stderr
            .take()
            .ok_or_else(unavailable)?
            .take(16385)
            .read_to_end(&mut diagnostic)
            .map_err(|_| unavailable())?;
        if diagnostic.len() > 16384 {
            return Err(unavailable());
        }
        Ok((status.success(), bytes, !diagnostic.is_empty()))
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
#[cfg(any(target_os = "linux", test))]
fn missing_lookup(success: bool, output: &[u8], complained: bool) -> bool {
    !success && output.is_empty() && !complained
}
#[cfg(target_os = "linux")]
impl NativeKeys {
    fn read(&self) -> Result<Option<[u8; 32]>, String> {
        let mut command = std::process::Command::new("/usr/bin/secret-tool");
        command.args([
            "lookup",
            "application",
            SERVICE,
            "namespace",
            &self.namespace,
        ]);
        let (success, output, complained) = helper(command, &[])?;
        // A service/permission failure must not latch a first-key creation gate as if no key existed.
        if missing_lookup(success, &output, complained) {
            return Ok(None);
        }
        if !success {
            return Err(unavailable());
        }
        unhex(&output)?
            .try_into()
            .map(Some)
            .map_err(|_| unavailable())
    }
    fn save(&self, key: &[u8; 32]) -> Result<(), String> {
        let mut command = std::process::Command::new("/usr/bin/secret-tool");
        command.args([
            "store",
            "--label=Aède console encryption key",
            "application",
            SERVICE,
            "namespace",
            &self.namespace,
        ]);
        if !helper(command, hex(key).as_bytes())?.0 {
            return Err(unavailable());
        }
        Ok(())
    }
}
#[cfg(target_os = "windows")]
impl NativeKeys {
    fn dpapi(&self, input: &[u8], protect: bool) -> Result<Vec<u8>, String> {
        use std::os::windows::process::CommandExt;
        let system = std::env::var_os("SystemRoot").ok_or_else(unavailable)?;
        let mut command = std::process::Command::new(
            PathBuf::from(system).join("System32/WindowsPowerShell/v1.0/powershell.exe"),
        );
        // Static code only: secret bytes use stdin, never command arguments or interpolation.
        let operation = if protect { "Protect" } else { "Unprotect" };
        let script = format!(
            "$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.Security; $s=[Console]::In.ReadToEnd().Trim(); $b=New-Object byte[] ($s.Length/2); for($i=0;$i -lt $b.Length;$i++){{$b[$i]=[Convert]::ToByte($s.Substring(2*$i,2),16)}}; $r=[Security.Cryptography.ProtectedData]::{operation}($b,$null,[Security.Cryptography.DataProtectionScope]::CurrentUser); [Console]::Write([BitConverter]::ToString($r).Replace('-',''))"
        );
        command
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &script,
            ])
            .creation_flags(0x08000000);
        let (success, output, _) = helper(command, hex(input).as_bytes())?;
        if !success {
            return Err(unavailable());
        }
        unhex(&output)
    }
    fn read(&self) -> Result<Option<[u8; 32]>, String> {
        use std::io::Read;
        let path = self.root.join("secret-key.dpapi");
        let metadata = match std::fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(unavailable()),
        };
        if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 16384 {
            return Err(unavailable());
        }
        let mut bytes = vec![];
        std::fs::File::open(path)
            .map_err(|_| unavailable())?
            .take(16385)
            .read_to_end(&mut bytes)
            .map_err(|_| unavailable())?;
        if bytes.len() > 16384 {
            return Err(unavailable());
        }
        self.dpapi(&bytes, false)?
            .try_into()
            .map(Some)
            .map_err(|_| unavailable())
    }
    fn save(&self, key: &[u8; 32]) -> Result<(), String> {
        use std::io::Write;
        let bytes = self.dpapi(key, true)?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(self.root.join("secret-key.dpapi"))
            .map_err(|_| unavailable())?;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| unavailable())
    }
}
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
impl NativeKeys {
    fn read(&self) -> Result<Option<[u8; 32]>, String> {
        Err(unavailable())
    }
    fn save(&self, _: &[u8; 32]) -> Result<(), String> {
        Err(unavailable())
    }
}

#[cfg(test)]
#[path = "native_secrets_tests.rs"]
mod tests;
