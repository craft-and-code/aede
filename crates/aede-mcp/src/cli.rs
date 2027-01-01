//! Local operator tools forward the entire installed CLI instead of duplicating its parser or rules.
use aede_mcp_runtime::{Local, Profile, reply};
use rmcp::{
    ErrorData, ServerHandler, handler::server::wrapper::Parameters, model::CallToolResult,
    schemars, tool, tool_handler, tool_router,
};
use serde::Deserialize;

#[derive(Clone)]
struct Cli {
    jobs: Local,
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
        self.jobs.start(input.arguments, input.input).await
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
        self.jobs.status(input.job).await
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
        self.jobs.stop(input.job).await
    }
}
#[tool_handler(name = "aede-mcp")]
impl ServerHandler for Cli {}
pub(crate) async fn run() -> Result<(), Box<dyn std::error::Error>> {
    // A delegated CLI worker overrides AEDE_HOME and can emulate a terminal.
    // A local MCP session must never inherit that worker's authority.
    if std::env::var_os("AEDE_DELEGATED_CHILD").is_some() {
        return Err("Remove AEDE_DELEGATED_CHILD before launching local MCP".into());
    }
    let jobs = Local::configured(Profile {
        name: "Aède",
        binary: "aede",
        home_env: "AEDE_HOME",
        data_env: "AEDE_MCP_DATA",
        cli_env: "AEDE_MCP_CLI",
    })?;
    // The Aède CLI reads AEDE_HOME as UTF-8 and otherwise uses its default.
    if jobs.data().to_str().is_none() {
        return Err("AEDE_MCP_DATA must be valid UTF-8".into());
    }
    let player = crate::player::Player::configured(jobs.data().to_owned())?;
    jobs.clone().serve(Cli { jobs, player }).await
}
