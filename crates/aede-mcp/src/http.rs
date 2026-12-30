//! Compatibility profile: account-scoped catalogue reads over local HTTP.
use reqwest::{Client, Url};
use rmcp::{
    ErrorData, ServerHandler, ServiceExt,
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock},
    schemars, tool, tool_handler, tool_router,
};
use serde::Deserialize;
use serde_json::Value;
use std::{error::Error, net::IpAddr, path::PathBuf, time::Duration};

type ToolReply = Result<CallToolResult, ErrorData>;

#[derive(Clone)]
struct Aede {
    client: Client,
    endpoint: Url,
    token_file: PathBuf,
}

fn local_endpoint(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    let host = url
        .host_str()?
        .trim_matches(['[', ']'])
        .parse::<IpAddr>()
        .ok()?;
    (host.is_loopback()
        && url.scheme() == "http"
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

impl Aede {
    fn configure() -> Result<Self, Box<dyn Error>> {
        let endpoint = std::env::var("AEDE_MCP_URL")?;
        let endpoint =
            local_endpoint(&endpoint).ok_or("AEDE_MCP_URL needs a loopback HTTP origin")?;
        let token_file = PathBuf::from(
            std::env::var_os("AEDE_MCP_TOKEN_FILE").ok_or("Set AEDE_MCP_TOKEN_FILE")?,
        );
        if !token_file.is_absolute() {
            return Err("AEDE_MCP_TOKEN_FILE needs an absolute path".into());
        }
        Ok(Self {
            client: Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(15))
                .build()?,
            endpoint,
            token_file,
        })
    }

    fn token(&self) -> Result<String, &'static str> {
        use std::io::Read as _;
        // Opening a FIFO can block before the handle metadata is available.
        let metadata = std::fs::metadata(&self.token_file)
            .map_err(|_| "Cannot check the Aède session file")?;
        if !metadata.is_file() || metadata.len() > 128 {
            return Err("Invalid Aède session file");
        }
        let file = std::fs::File::open(&self.token_file)
            .map_err(|_| "Cannot open the Aède session file")?;
        let metadata = file
            .metadata()
            .map_err(|_| "Cannot check the Aède session file")?;
        if !metadata.is_file() || metadata.len() > 128 {
            return Err("Invalid Aède session file");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            if metadata.permissions().mode() & 0o077 != 0 {
                return Err("Restrict Aède session file permissions to its owner");
            }
        }
        let mut text = String::new();
        file.take(129)
            .read_to_string(&mut text)
            .map_err(|_| "Cannot read the Aède session file")?;
        let token = text.trim();
        if token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("Expected an Aède account session token");
        }
        Ok(token.to_owned())
    }

    async fn get(&self, path: &str, query: &[(&str, &str)], token: &str) -> Result<Value, String> {
        let mut url = self.endpoint.clone();
        url.set_path(path);
        url.query_pairs_mut().extend_pairs(query);
        if query.is_empty() {
            url.set_query(None);
        }
        let mut response = self
            .client
            .get(url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| "Could not reach local Aède".to_owned())?;
        if !response.status().is_success() {
            return Err(format!(
                "Aède refused the request (HTTP {})",
                response.status().as_u16()
            ));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "Incomplete Aède response")?
        {
            if body.len() + chunk.len() > 1024 * 1024 {
                return Err("Aède response is too large; narrow the request".into());
            }
            body.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&body).map_err(|_| "Invalid Aède response".into())
    }

    async fn read(&self, path: &str, query: &[(&str, &str)]) -> Result<Value, String> {
        let token = self.token()?;
        // Individual catalogue routes also support legacy local authentication.
        self.get("/api/auth/v1/session", &[], &token).await?;
        self.get(path, query, &token).await
    }
}

fn reply(value: Result<Value, String>) -> ToolReply {
    Ok(match value {
        Ok(value) => CallToolResult::success(vec![ContentBlock::text(value.to_string())]),
        Err(message) => CallToolResult::error(vec![ContentBlock::text(message)]),
    })
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
enum SearchKind {
    Albums,
    Artists,
    Tracks,
}
impl SearchKind {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Albums => "albums",
            Self::Artists => "artists",
            Self::Tracks => "tracks",
        }
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Search {
    /// Literal search text, such as an artist or album name.
    query: String,
    kind: SearchKind,
    /// Skip this many confirmed results. Omit for the first page.
    offset: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
enum CreditStatus {
    Waiting,
    Unidentified,
    Untrusted,
    Empty,
    Credited,
}
impl CreditStatus {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Unidentified => "unidentified",
            Self::Untrusted => "untrusted",
            Self::Empty => "empty",
            Self::Credited => "credited",
        }
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Credits {
    /// Optional edition or recording coverage status.
    status: Option<CreditStatus>,
    /// Skip this many confirmed editions.
    offset: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Editions {
    /// Exact release reference from Aède.
    reference: String,
    /// Another exact release reference from the same release group.
    edition: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ArtistDiscovery {
    /// Exact artist token returned by search_catalogue.
    reference: String,
}

#[tool_router]
impl Aede {
    #[tool(
        description = "Discover linked and musically similar artists, representative albums and reasons in this account's library",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn artist_discovery(&self, Parameters(input): Parameters<ArtistDiscovery>) -> ToolReply {
        if input
            .reference
            .strip_prefix("artist:")
            .is_none_or(|key| key.trim().is_empty())
            || input.reference.len() > 16384
            || input.reference.chars().any(char::is_control)
        {
            return Err(ErrorData::invalid_params(
                "Expected an artist reference",
                None,
            ));
        }
        reply(
            self.read(
                "/api/me/v1/presentation/artist-discovery",
                &[("ref", &input.reference)],
            )
            .await,
        )
    }

    #[tool(
        description = "Search albums, artists or tracks visible to this Aède account",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn search_catalogue(&self, Parameters(input): Parameters<Search>) -> ToolReply {
        let page = input.offset.unwrap_or(0);
        if input.query.trim().is_empty()
            || input.query.len() > 512
            || input.query.chars().any(char::is_control)
            || page > 1_000_000
        {
            return Err(ErrorData::invalid_params("Invalid query or offset", None));
        }
        reply(
            self.read(
                "/api/me/v1/global-search",
                &[
                    ("q", input.query.trim()),
                    ("kind", input.kind.as_str()),
                    ("offset", &page.to_string()),
                    ("limit", "20"),
                ],
            )
            .await,
        )
    }

    #[tool(
        description = "Summarize retained credit coverage for visible editions and recordings",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn credit_coverage(&self, Parameters(input): Parameters<Credits>) -> ToolReply {
        let offset = input.offset.unwrap_or(0);
        if offset > 1_000_000 {
            return Err(ErrorData::invalid_params("Invalid offset", None));
        }
        let offset = offset.to_string();
        let mut query = vec![("limit", "20"), ("offset", offset.as_str())];
        if let Some(status) = &input.status {
            query.push(("status", status.as_str()));
        }
        reply(self.read("/api/v1/credit-audit", &query).await)
    }

    #[tool(
        description = "Compare two exact local album editions using Aède's track alignment",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn compare_editions(&self, Parameters(input): Parameters<Editions>) -> ToolReply {
        if [&input.reference, &input.edition].iter().any(|value| {
            !value.starts_with("release:")
                || value.len() <= 8
                || value.len() > 16_384
                || value.chars().any(char::is_control)
        }) {
            return Err(ErrorData::invalid_params(
                "Expected two release references",
                None,
            ));
        }
        reply(
            self.read(
                "/api/v1/presentation/edition-comparison",
                &[("ref", &input.reference), ("edition", &input.edition)],
            )
            .await,
        )
    }
}

#[tool_handler(name = "aede-mcp")]
impl ServerHandler for Aede {}

pub(crate) async fn run() -> Result<(), Box<dyn Error>> {
    let service = Aede::configure()?
        .serve(aede_mcp_runtime::transport())
        .await?;
    service.waiting().await?;
    Ok(())
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
