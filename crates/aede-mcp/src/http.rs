//! Compatibility profile: account-scoped catalogue reads over local HTTP.
use aede_mcp_http::Account;
use aede_mcp_runtime::reply;
use rmcp::{
    ErrorData, ServerHandler, ServiceExt, handler::server::wrapper::Parameters,
    model::CallToolResult, schemars, tool, tool_handler, tool_router,
};
use serde::Deserialize;
use serde_json::Value;
use std::error::Error;

type ToolReply = Result<CallToolResult, ErrorData>;

#[derive(Clone)]
struct Aede {
    account: Account,
}

impl Aede {
    fn configure() -> Result<Self, Box<dyn Error>> {
        Ok(Self {
            account: Account::configured("Aède", "AEDE_MCP_URL", "AEDE_MCP_TOKEN_FILE")?,
        })
    }

    async fn read(&self, path: &str, query: &[(&str, &str)]) -> Result<Value, String> {
        // Individual catalogue routes also support legacy local authentication.
        self.account.session().await?.get(path, query).await
    }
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
