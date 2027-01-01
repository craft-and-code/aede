//! Operator-configured HTTP sessions. No CLI, shell or MCP SDK dependency.
#![forbid(unsafe_code)]
pub use reqwest::Method;
use reqwest::{Client, Url, header};
use serde_json::Value;
use std::{
    fs,
    io::Read,
    net::IpAddr,
    path::{Path, PathBuf},
    time::Duration,
};

const SESSION: &str = "/api/auth/v1/session";
pub const MAX_JSON: usize = 1024 * 1024;

#[derive(Clone)]
pub struct Account {
    product: &'static str,
    client: Client,
    endpoint: Url,
    token_file: PathBuf,
}

/// A call pins one token, including across artifact discovery and download.
pub struct Session<'a> {
    account: &'a Account,
    token: String,
    pub identity: Value,
}

pub struct Response {
    pub bytes: Vec<u8>,
    pub etag: Option<String>,
    pub content_type: Option<String>,
    pub content_range: Option<String>,
    pub status: u16,
}

enum Payload<'a> {
    Body(&'a str, Vec<u8>),
    Range(u64, u64),
    IfMatch(&'a str),
}

fn local_endpoint(raw: &str) -> Option<Url> {
    // Reject paths, credentials and noncanonical numeric spellings *before*
    // the URL parser can fold them into an apparently valid loopback origin.
    let authority = raw.strip_prefix("http://")?;
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    let ip = authority
        .parse::<std::net::SocketAddr>()
        .map(|a| a.ip())
        .ok()
        .or_else(|| {
            let host = authority
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .unwrap_or(authority);
            host.parse::<IpAddr>().ok()
        })?;
    let url = Url::parse(raw).ok()?;
    (ip.is_loopback()
        && url.port_or_known_default()? != 0
        && url.path() == "/"
        && url
            .host_str()?
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .ok()?
            == ip)
        .then_some(url)
}

pub fn valid_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|c| c.is_ascii_hexdigit())
}

// Both hosts return the active AccountView on GET, and embed it under
// "account" on login. A successful response alone is not proof of a session.
fn active_account(account: &Value) -> Result<&str, String> {
    let invalid = "Invalid account session response";
    if account["enabled"] != true
        || !matches!(account["role"].as_str(), Some("admin" | "user" | "auditor"))
        || account["id"].as_str().is_none_or(|id| id.trim().is_empty())
    {
        return Err(invalid.into());
    }
    account["username"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| invalid.into())
}

impl Account {
    pub fn configured(
        product: &'static str,
        origin_env: &str,
        file_env: &str,
    ) -> Result<Self, String> {
        let origin = std::env::var(origin_env).map_err(|_| format!("Set {origin_env}"))?;
        let path = std::env::var_os(file_env).ok_or_else(|| format!("Set {file_env}"))?;
        Self::new(product, &origin, PathBuf::from(path))
    }

    pub fn new(product: &'static str, origin: &str, token_file: PathBuf) -> Result<Self, String> {
        let endpoint = local_endpoint(origin).ok_or("Expected a numeric loopback HTTP origin")?;
        if !token_file.is_absolute() {
            return Err("Expected an absolute session file path".into());
        }
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|_| "Cannot initialize local HTTP client")?;
        Ok(Self {
            product,
            client,
            endpoint,
            token_file,
        })
    }

    pub fn token_file(&self) -> &Path {
        &self.token_file
    }

    fn token(&self) -> Result<String, String> {
        let invalid = || format!("Invalid {} session file", self.product);
        let before = self.token_file.symlink_metadata().map_err(|_| invalid())?;
        if !before.is_file() || before.len() > 128 {
            return Err(invalid());
        }
        // O_NONBLOCK also handles a FIFO substituted between inspection and open.
        let mut options = fs::File::options();
        options.read(true);
        #[cfg(unix)]
        {
            use rustix::fs::OFlags;
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
        }
        let file = options.open(&self.token_file).map_err(|_| invalid())?;
        let meta = file.metadata().map_err(|_| invalid())?;
        if !meta.is_file() || meta.len() > 128 {
            return Err(invalid());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.mode() & 0o077 != 0
                || meta.uid() != rustix::process::geteuid().as_raw()
                || meta.nlink() != 1
                || (before.dev(), before.ino()) != (meta.dev(), meta.ino())
            {
                return Err(format!(
                    "Use a private {} session file owned by the current user",
                    self.product
                ));
            }
        }
        let mut text = String::new();
        file.take(129)
            .read_to_string(&mut text)
            .map_err(|_| invalid())?;
        let token = text.trim();
        if text.len() > 128 || !valid_token(token) {
            return Err(invalid());
        }
        Ok(token.to_owned())
    }

    pub async fn session(&self) -> Result<Session<'_>, String> {
        let token = self.token()?;
        let mut identity = self
            .send(Method::GET, SESSION, &[], Some(&token), None, MAX_JSON)
            .await?
            .json()?;
        active_account(&identity)?;
        // A caller can return this value directly to MCP. Never forward
        // credentials or unexpected fields added by a different server.
        if let Some(fields) = identity.as_object_mut() {
            fields.retain(|key, value| match key.as_str() {
                "id" | "username" | "role" | "enabled" => true,
                "created_at" | "updated_at" => value.is_u64(),
                _ => false,
            });
        }
        Ok(Session {
            account: self,
            token,
            identity,
        })
    }

    /// The caller obtains the password separately from stdio tool arguments.
    pub async fn login(&self, username: &str, password: &str) -> Result<String, String> {
        let body = serde_json::json!({"username":username,"password":password});
        let response = self
            .send(
                Method::POST,
                SESSION,
                &[],
                None,
                Some(Payload::Body(
                    "application/json",
                    body.to_string().into_bytes(),
                )),
                MAX_JSON,
            )
            .await?
            .json()?;
        if response["token_type"] != "Bearer"
            || !active_account(&response["account"])?.eq_ignore_ascii_case(username)
        {
            return Err("Invalid sign-in response".into());
        }
        response["token"]
            .as_str()
            .filter(|s| valid_token(s))
            .map(str::to_owned)
            .ok_or_else(|| "Invalid sign-in response".into())
    }

    pub async fn revoke(&self, token: &str) -> Result<(), String> {
        self.send(Method::DELETE, SESSION, &[], Some(token), None, MAX_JSON)
            .await
            .map(|_| ())
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        token: Option<&str>,
        payload: Option<Payload<'_>>,
        limit: usize,
    ) -> Result<Response, String> {
        let name = self.product;
        let mut url = self.endpoint.clone();
        if !path.starts_with("/api/")
            || path.contains(['?', '#', '\\'])
            || path.chars().any(char::is_control)
        {
            return Err("Invalid API path".into());
        }
        url.set_path(path);
        if url.path() != path {
            return Err("Invalid API path".into());
        }
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        // Only explicit byte ranges may return partial content. In particular
        // never turn an empty GET into a successful session preflight or
        // unlink credentials on an unconfirmed logout.
        let expected = match (&method, &payload) {
            (&Method::GET, Some(Payload::Range(..))) => Some(206),
            (&Method::GET, _) => Some(200),
            (&Method::DELETE, _) if path == SESSION => Some(204),
            (&Method::POST, _) if path == SESSION => Some(200),
            _ => None,
        };
        let mut req = self.client.request(method, url);
        if let Some(token) = token {
            req = req.bearer_auth(token);
        }
        req = match payload {
            None => req,
            Some(Payload::Body(mime, bytes)) => req.header(header::CONTENT_TYPE, mime).body(bytes),
            Some(Payload::Range(start, end)) => {
                req.header(header::RANGE, format!("bytes={start}-{end}"))
            }
            Some(Payload::IfMatch(tag)) => req.header(header::IF_MATCH, format!(r#""{tag}""#)),
        };
        let mut response = req
            .send()
            .await
            .map_err(|_| format!("Could not reach local {name}"))?;
        let status = response.status();
        if !status.is_success() || expected.is_some_and(|code| status.as_u16() != code) {
            // HTTP error documents and reqwest diagnostics may contain sensitive input.
            return Err(format!(
                "{name} refused the request (HTTP {})",
                status.as_u16()
            ));
        }
        let large = || format!("{name} response is too large. Narrow the request.");
        if response.content_length().is_some_and(|n| n > limit as u64) {
            return Err(large());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| format!("Incomplete {name} response"))?
        {
            if chunk.len() > limit - bytes.len() {
                return Err(large());
            }
            bytes.extend_from_slice(&chunk);
        }
        let field = |key| {
            response
                .headers()
                .get(key)
                .and_then(|s| s.to_str().ok())
                .map(str::to_owned)
        };
        Ok(Response {
            bytes,
            etag: field(header::ETAG),
            content_type: field(header::CONTENT_TYPE),
            content_range: field(header::CONTENT_RANGE),
            status: status.as_u16(),
        })
    }
}

impl Response {
    pub fn json(self) -> Result<Value, String> {
        if self.status == 204 {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&self.bytes).map_err(|_| "Invalid JSON response".into())
    }
}

impl Session<'_> {
    pub async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<(&str, Vec<u8>)>,
        limit: usize,
    ) -> Result<Response, String> {
        self.account
            .send(
                method,
                path,
                query,
                Some(&self.token),
                body.map(|(mime, b)| Payload::Body(mime, b)),
                limit,
            )
            .await
    }

    /// Fetch one bounded byte window. The caller checks the returned
    /// Content-Range and the product-specific representation validator.
    pub async fn range(
        &self,
        path: &str,
        query: &[(&str, &str)],
        start: u64,
        len: usize,
    ) -> Result<Response, String> {
        let end = len
            .checked_sub(1)
            .and_then(|n| start.checked_add(n as u64))
            .ok_or("Invalid byte range")?;
        self.account
            .send(
                Method::GET,
                path,
                query,
                Some(&self.token),
                Some(Payload::Range(start, end)),
                len,
            )
            .await
    }

    /// Delete only the version explicitly reviewed by the operator.
    pub async fn delete_matching(&self, path: &str, tag: &str) -> Result<Value, String> {
        if tag.is_empty()
            || tag.len() > 256
            || !tag.bytes().all(|b| b.is_ascii_hexdigit() || b == b':')
        {
            return Err("Invalid revision tag".into());
        }
        self.account
            .send(
                Method::DELETE,
                path,
                &[],
                Some(&self.token),
                Some(Payload::IfMatch(tag)),
                MAX_JSON,
            )
            .await?
            .json()
    }

    pub async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value, String> {
        self.request(Method::GET, path, query, None, MAX_JSON)
            .await?
            .json()
    }

    /// Dedicated terminal command only. Leave a rotated session untouched.
    pub async fn logout_file(self) -> Result<(), String> {
        self.account.revoke(&self.token).await?;
        if self.account.token()? != self.token {
            return Err("Session changed during logout. Retaining the new file".into());
        }
        fs::remove_file(self.account.token_file())
            .map_err(|_| "Session revoked but its file could not be removed".into())
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
