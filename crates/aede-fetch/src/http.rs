//! HTTP primitives for a fixed catalogue service.
use std::time::{Duration, Instant};

/// What can go wrong, kept apart because the answers differ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// HTTP 503: the service is busy or limiting requests. Callers may apply
    /// bounded backoff and must stop if it persists. HTTP 429 stays a separate
    /// [`Error::Status`] so it cannot enter that retry path blindly.
    RateLimited,
    /// The service answered, with something other than success.
    Status(u16),
    /// Nothing came back: no route, no name, a timeout.
    Network(String),
    /// Something came back, and it was not the JSON that was asked for.
    NotJson(String),
    /// The response exceeded the explicit in-memory body limit, in bytes.
    BodyTooLarge(u64),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::RateLimited => write!(
                f,
                "the service is busy or limiting requests; nothing was lost, try later"
            ),
            Error::Status(code) => write!(f, "the service answered {code}"),
            Error::Network(detail) => write!(f, "could not reach the service: {detail}"),
            Error::NotJson(detail) => write!(f, "the answer was not readable: {detail}"),
            Error::BodyTooLarge(limit) => write!(
                f,
                "the answer exceeded the {} MiB download limit, so it was not kept",
                limit / (1024 * 1024)
            ),
        }
    }
}

impl std::error::Error for Error {}

pub fn read_limited(reader: impl std::io::Read, limit: u64) -> Result<Vec<u8>, Error> {
    // ureq's body limit applies before decompression. Bound the decoded bytes
    // too, before allocating them, so a small compressed answer cannot expand
    // past the same memory budget.
    use std::io::Read;
    let mut reader = reader.take(limit.saturating_add(1));
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(|e| match ureq::Error::from(e) {
            ureq::Error::BodyExceedsLimit(_) => Error::BodyTooLarge(limit),
            other => Error::Network(other.to_string()),
        })?;
    if bytes.len() as u64 > limit {
        return Err(Error::BodyTooLarge(limit));
    }
    Ok(bytes)
}

/// Preserves HTTP status meaning while hiding the dependency's error types.
pub fn from_ureq(error: ureq::Error) -> Error {
    match error {
        // 503 is what MusicBrainz answers when the rate is exceeded, and it
        // answers it to everything until the rate drops — so it has to be told
        // apart from an ordinary failure, which a retry could survive.
        ureq::Error::StatusCode(503) => Error::RateLimited,
        ureq::Error::StatusCode(code) => Error::Status(code),
        other => Error::Network(other.to_string()),
    }
}

/// Never redirect a request carrying bibliographic fields to another host.
pub fn fixed_agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .max_redirects(0)
        .build()
        .into()
}

pub fn body(body: &mut ureq::Body, limit: u64) -> Result<Vec<u8>, Error> {
    read_limited(
        body.with_config().limit(limit.saturating_add(1)).reader(),
        limit,
    )
}

pub fn wait_turn(last: Option<Instant>, interval: Duration) {
    if let Some(last) = last {
        let since = last.elapsed();
        if since < interval {
            std::thread::sleep(interval - since);
        }
    }
}

/// One client per provider. Rate limits also apply to failed attempts.
pub struct Client {
    agent: ureq::Agent,
    identification: String,
    interval: Duration,
    last: Option<Instant>,
}

impl Client {
    pub fn new(identification: String, interval: Duration, timeout: Duration) -> Self {
        Self {
            agent: fixed_agent(timeout),
            identification,
            interval,
            last: None,
        }
    }

    pub fn get(&mut self, url: &str, accept: &str, limit: u64) -> Result<Vec<u8>, Error> {
        wait_turn(self.last, self.interval);
        let response = self
            .agent
            .get(url)
            .header("User-Agent", &self.identification)
            .header("Accept", accept)
            .call();
        self.last = Some(Instant::now());
        let mut response = response.map_err(from_ureq)?;
        if response.status().as_u16() != 200 {
            return Err(Error::Status(response.status().as_u16()));
        }
        body(response.body_mut(), limit)
    }
}
