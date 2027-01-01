use crate::jobs::Jobs;
use rmcp::{
    ErrorData, ServerHandler, ServiceExt,
    model::{CallToolResult, ContentBlock},
};
use serde_json::Value;
use std::{
    error::Error,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// Launcher configuration is supplied by the host, never by a tool call.
#[derive(Clone, Copy)]
pub struct Profile {
    pub name: &'static str,
    pub binary: &'static str,
    pub home_env: &'static str,
    pub data_env: &'static str,
    pub cli_env: &'static str,
}

/// Every clone belongs to one stdio connection. Only that connection can
/// address its children, including after the leader has closed its pipes.
#[derive(Clone)]
pub struct Local {
    data: PathBuf,
    jobs: Arc<Mutex<Jobs>>,
}

type ToolReply = Result<CallToolResult, ErrorData>;

/// CLI exit failures are reported inside successful job snapshots. A tool
/// error means the request itself could not be carried out.
pub fn reply(value: Result<Value, String>) -> ToolReply {
    Ok(match value {
        Ok(value) => CallToolResult::success(vec![ContentBlock::text(value.to_string())]),
        Err(message) => CallToolResult::error(vec![ContentBlock::text(message)]),
    })
}

impl Local {
    /// Resolve a fixed data directory and an explicit or sibling executable.
    pub fn configured(profile: Profile) -> Result<Self, Box<dyn Error>> {
        let data = PathBuf::from(
            std::env::var_os(profile.data_env)
                .ok_or_else(|| format!("Set {}", profile.data_env))?,
        );
        let launcher = std::env::current_exe()?;
        let executable = match std::env::var_os(profile.cli_env) {
            Some(path) => PathBuf::from(path),
            None => launcher.with_file_name(format!(
                "{}{}",
                profile.binary,
                std::env::consts::EXE_SUFFIX
            )),
        };
        if same_program(&launcher, &executable)? {
            return Err(format!(
                "{} must point to the CLI, not this MCP server",
                profile.cli_env
            )
            .into());
        }
        let jobs = Jobs::new(profile, executable, data.clone())?;
        Ok(Self {
            data,
            jobs: Arc::new(Mutex::new(jobs)),
        })
    }

    pub fn data(&self) -> &Path {
        &self.data
    }

    async fn access(
        &self,
        work: impl FnOnce(&mut Jobs) -> Result<Value, String> + Send + 'static,
    ) -> ToolReply {
        let jobs = self.jobs.clone();
        reply(
            tokio::task::spawn_blocking(move || {
                let mut jobs = jobs.lock().map_err(|_| "CLI jobs are unavailable")?;
                work(&mut jobs)
            })
            .await
            .map_err(|_| ErrorData::internal_error("CLI worker failed", None))?,
        )
    }

    pub async fn start(&self, arguments: Vec<String>, input: Option<String>) -> ToolReply {
        self.access(move |jobs| jobs.start(arguments, input)).await
    }

    pub async fn status(&self, job: u64) -> ToolReply {
        self.access(move |jobs| jobs.status(job, false)).await
    }

    pub async fn stop(&self, job: u64) -> ToolReply {
        self.access(move |jobs| jobs.status(job, true)).await
    }

    /// Retire the registry on all exit paths, including a broken output pipe.
    pub async fn serve(self, handler: impl ServerHandler + 'static) -> Result<(), Box<dyn Error>> {
        let result = serve_stdio(handler).await;
        self.jobs
            .lock()
            .map_err(|_| "CLI jobs are unavailable")?
            .close();
        result
    }
}

fn same_program(launcher: &Path, executable: &Path) -> std::io::Result<bool> {
    if !executable.is_absolute() || !executable.is_file() {
        return Ok(false); // Jobs::new reports the configuration error.
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let a = launcher.metadata()?;
        let b = executable.metadata()?;
        Ok((a.dev(), a.ino()) == (b.dev(), b.ino()))
    }
    #[cfg(not(unix))]
    {
        Ok(launcher.canonicalize()? == executable.canonicalize()?)
    }
}

async fn serve_stdio(handler: impl ServerHandler + 'static) -> Result<(), Box<dyn Error>> {
    let service = handler.serve(crate::transport()).await?;
    let cancellation = service.cancellation_token();
    let waiting = service.waiting();
    tokio::pin!(waiting);
    tokio::select! {
        result = &mut waiting => { result?; }
        result = shutdown_signal() => {
            result?;
            cancellation.cancel();
            waiting.await?;
        }
    }
    Ok(())
}

/// A signalled launcher may keep stdin open. Its blocking reader cannot be
/// cancelled, so do not wait for that thread after owned jobs are closed.
pub fn run(main: impl Future<Output = Result<(), Box<dyn Error>>>) -> Result<(), Box<dyn Error>> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(main);
    runtime.shutdown_background();
    result
}

// Some stdio launchers signal the server before closing stdin. Cancel the SDK
// service so its owned CLI jobs drop instead of surviving an abrupt process exit.
async fn shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut interrupt = signal(SignalKind::interrupt())?;
        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! {
            _ = interrupt.recv() => {},
            _ = terminate.recv() => {},
        }
        Ok(())
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await
}
