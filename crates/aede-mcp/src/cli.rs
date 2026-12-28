//! Local operator tools forward the entire installed CLI instead of duplicating its parser or rules.
use crate::jobs::{Jobs, configured_paths};
use rmcp::{
    ErrorData, ServerHandler, ServiceExt,
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock},
    schemars, tool, tool_handler, tool_router,
};
use serde::Deserialize;
use serde_json::Value;
use std::sync::{Arc, Mutex};
#[derive(Clone)]
struct Cli {
    jobs: Arc<Mutex<Jobs>>,
    player: Option<crate::player::Player>,
}
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Command {
    /// Exact Aède argument vector, without the executable. Start with ["help"] or ["help", "scan"].
    /// For linked and similar artists use ["artist", name, "--discover", "--json"]. Every CLI command/alias/option is available. Do not put shell quoting around arguments.
    arguments: Vec<String>,
    /// Optional finite text stdin, closed after delivery. No terminal is attached.
    input: Option<String>,
}
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Status {
    /// A job identifier returned by aede_command; never an operating-system PID.
    job: u64,
}
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Application {
    /// One typed Phémios operation, performed under the App's selected account.
    command: aede_mcp::application::Command,
}
fn reply(value: Result<Value, String>) -> Result<CallToolResult, ErrorData> {
    Ok(match value {
        Ok(value) => CallToolResult::success(vec![ContentBlock::text(value.to_string())]),
        Err(message) => CallToolResult::error(vec![ContentBlock::text(message)]),
    })
}
impl Cli {
    async fn access(
        &self,
        work: impl FnOnce(&mut Jobs) -> Result<Value, String> + Send + 'static,
    ) -> Result<CallToolResult, ErrorData> {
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
}
#[tool_router]
impl Cli {
    #[tool(
        description = "Control the running Phémios application under its selected account: inspect capabilities; search catalogue artists/albums/tracks/collections/works/recordings/release_groups and reuse exact references; navigate views; change catalogue filters and non-secret preferences; list/append/remove/clear/play queue occurrences; set volume or seek milliseconds; search/play radio, subscribed podcasts and MTV; discover/select/start/stop AirPlay or Chromecast; edit personal annotations; manage moods; open the current artist gallery or album cover and control its image viewer. With the selected administrator, file_tags reads tags and embedded pictures, manages drafts and requests a human review in the App. Only that local review can publish files, with the primary administrator's password for every secondary administrator batch. All actions reuse existing App controllers and parental restrictions. Inspect capabilities and current state first. Television requires explicit receiver recognition; never set replace or recognized without user authorization. Timeout means unknown completion: inspect state before retrying. No arbitrary IPC, HTTP, paths or credentials.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = true
        )
    )]
    async fn phemios_application(
        &self,
        Parameters(input): Parameters<Application>,
    ) -> Result<CallToolResult, ErrorData> {
        let Some(player) = self.player.clone() else {
            return reply(Err("Configure AEDE_MCP_PHEMIOS to control the App".into()));
        };
        reply(
            tokio::task::spawn_blocking(move || player.application(input.command))
                .await
                .map_err(|_| ErrorData::internal_error("Application worker failed", None))?,
        )
    }

    #[tool(
        description = "Run any Aède CLI command as the configured local operator, including scan, metadata, analysis, playback, copying, exports, accounts and server commands. First inspect ['help'] and per-command help. Uses the real CLI, no shell. Returns a job immediately: poll aede_job until running=false and output complete. Existing CLI validation/confirmations remain required; never add a confirmation flag without user authorization. The fixed catalogue cannot be changed with --data. Interactive terminal UI is not rendered; finite stdin is accepted. May write files, contact providers or control playback. In Phémios mode use phemios_control for playback, since CLI audio is independent.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = true
        )
    )]
    async fn aede_command(
        &self,
        Parameters(input): Parameters<Command>,
    ) -> Result<CallToolResult, ErrorData> {
        if let Some(player) = &self.player
            && let Err(error) = player.cli(&input.arguments)
        {
            return reply(Err(error));
        }
        self.access(move |jobs| jobs.start(input.arguments, input.input))
            .await
    }
    #[tool(
        description = "Control Phémios's existing player under its selected local/server account: status, play an exact unqualified release/artist/track/collection reference, pause, resume, next, previous or stop. For play supply reference or a unique literal album query. A collection may include radio stations. Requires AEDE_MCP_PHEMIOS and a matching running Phémios account. UI waveform, queue, history and controls follow the normal player. Never falls back to standalone CLI audio. Inspect status before retrying a timed-out request. Use this for playback with the integrated engine.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = true
        )
    )]
    async fn phemios_control(
        &self,
        Parameters(request): Parameters<crate::player::Request>,
    ) -> Result<CallToolResult, ErrorData> {
        let Some(player) = self.player.clone() else {
            return reply(Err(
                "Configure AEDE_MCP_PHEMIOS to control Phémios; CLI playback is independent".into(),
            ));
        };
        reply(
            tokio::task::spawn_blocking(move || player.call(request))
                .await
                .map_err(|_| ErrorData::internal_error("Player worker failed", None))?,
        )
    }
    #[tool(
        description = "Read status, exit code and bounded stdout/stderr tails of an owned CLI job. Output truncation and pipe/input errors are explicit. Completed jobs are retained until the sixteen-job limit is reached.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn aede_job(
        &self,
        Parameters(input): Parameters<Status>,
    ) -> Result<CallToolResult, ErrorData> {
        self.access(move |jobs| jobs.status(input.job, false)).await
    }
    #[tool(
        description = "Stop an owned CLI job and its process group. Partial changes already made by the CLI are not rolled back. This accepts only the job identifier returned by aede_command.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn aede_stop(
        &self,
        Parameters(input): Parameters<Status>,
    ) -> Result<CallToolResult, ErrorData> {
        self.access(move |jobs| jobs.status(input.job, true)).await
    }
}
#[tool_handler(name = "aede-mcp")]
impl ServerHandler for Cli {}
pub(crate) async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let (executable, data) = configured_paths()?;
    let player = crate::player::Player::configured(data.clone())?;
    let jobs = Arc::new(Mutex::new(Jobs::new(executable, data)?));
    let service = Cli {
        jobs: jobs.clone(),
        player,
    }
    .serve(crate::stdio::transport())
    .await?;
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
    jobs.lock().map_err(|_| "CLI jobs are unavailable")?.close();
    Ok(())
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
