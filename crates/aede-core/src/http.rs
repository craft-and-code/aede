//! Shared HTTP transport for catalogue enrichment.
//!
//! Behind the `fetch` feature, so that a build without it has no way to make a
//! request at all — a property the compiler enforces rather than a promise a
//! README makes.
//!
//! It throttles requests, identifies the application, and returns bounded JSON
//! or image bytes. Endpoint construction and response interpretation live in
//! service modules such as [`crate::musicbrainz`], which have no socket and can
//! be tested without contacting a service.
//!
//! **Waiting its turn is not politeness, it is the contract.** MusicBrainz
//! allows one request per second per address and answers `503` to everything
//! once that is exceeded — not just to the request that went over. A client
//! without a throttle does not run slightly too fast; it stops working, and it
//! does so for every other program on the same address.

use crate::json::Json;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use ureq::unversioned::{
    resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
    transport::{Buffers, ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport},
};

/// How long to wait for one answer before giving up on it.
const TIMEOUT: Duration = Duration::from_secs(25);

/// The largest body this client will read into memory.
///
/// Cover art may be much larger than the JSON metadata. A ceiling turns a wrong
/// address — a redirect gone astray, a service handing back something else
/// entirely — into a refusal rather than a machine filling its memory.
const MAX_BODY: u64 = 32 * 1024 * 1024;

pub use aede_fetch::http::Error;
#[cfg(test)]
use aede_fetch::http::read_limited;
use aede_fetch::http::{self as provider, from_ureq};

/// A client that waits its turn and says who it is.
pub struct Client {
    agent: ureq::Agent,
    user_agent: String,
    interval: Duration,
    last: Option<Instant>,
    timing: Arc<Mutex<RequestTiming>>,
}

#[derive(Debug, Default)]
struct RequestTiming {
    first_request: bool,
    deadline: Option<Instant>,
}

#[derive(Debug)]
struct ThrottledResolver {
    inner: DefaultResolver,
    interval: Duration,
    timing: Arc<Mutex<RequestTiming>>,
}

impl ThrottledResolver {
    fn wait_redirect(&self, budget: Option<Duration>) -> (Duration, bool) {
        let (first, deadline) = {
            let mut timing = self
                .timing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (std::mem::take(&mut timing.first_request), timing.deadline)
        };
        if first {
            return (Duration::ZERO, true);
        }
        let started = Instant::now();
        let global = deadline.map(|deadline| deadline.saturating_duration_since(started));
        let budget = match (budget, global) {
            (Some(local), Some(global)) => Some(local.min(global)),
            (local, global) => local.or(global),
        };
        std::thread::sleep(budget.map_or(self.interval, |remaining| remaining.min(self.interval)));
        (
            started.elapsed(),
            budget.is_none_or(|remaining| remaining >= self.interval),
        )
    }
}

#[derive(Debug)]
struct BudgetConnector {
    inner: DefaultConnector,
    timing: Arc<Mutex<RequestTiming>>,
}

impl BudgetConnector {
    fn new(timing: Arc<Mutex<RequestTiming>>) -> Self {
        Self {
            inner: DefaultConnector::default(),
            timing,
        }
    }
}

fn limit_to_request_budget(
    timing: &Mutex<RequestTiming>,
    mut timeout: NextTimeout,
) -> Result<NextTimeout, ureq::Error> {
    let deadline = timing
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .deadline;
    if let Some(deadline) = deadline {
        let remaining = deadline.saturating_duration_since(Instant::now()).into();
        if remaining < timeout.after {
            timeout.after = remaining;
            timeout.reason = ureq::Timeout::Global;
        }
    }
    // ureq's socket adapter otherwise replaces a zero budget with one second.
    if timeout.after.is_zero() {
        return Err(ureq::Error::Timeout(timeout.reason));
    }
    Ok(timeout)
}

impl Connector<()> for BudgetConnector {
    type Out = BudgetTransport;

    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<()>,
    ) -> Result<Option<Self::Out>, ureq::Error> {
        limit_to_request_budget(&self.timing, details.timeout)?;
        self.inner.connect(details, chained).map(|transport| {
            transport.map(|inner| BudgetTransport {
                inner,
                timing: self.timing.clone(),
            })
        })
    }
}

#[derive(Debug)]
struct BudgetTransport {
    inner: Box<dyn Transport>,
    timing: Arc<Mutex<RequestTiming>>,
}

impl Transport for BudgetTransport {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.inner.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        // A pooled redirect can exhaust Aède's deadline just before ureq's clock does.
        let timeout = limit_to_request_budget(&self.timing, timeout)?;
        self.inner.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        let timeout = limit_to_request_budget(&self.timing, timeout)?;
        self.inner.await_input(timeout)
    }

    fn is_open(&mut self) -> bool {
        self.inner.is_open()
    }
    fn is_tls(&self) -> bool {
        self.inner.is_tls()
    }
}

impl Resolver for ThrottledResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        mut timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let budget = (!timeout.after.is_not_happening()).then_some(*timeout.after);
        let (waited, complete) = self.wait_redirect(budget);
        if !complete {
            return Err(ureq::Error::Timeout(timeout.reason));
        }
        if !timeout.after.is_not_happening() {
            let remaining = timeout.after.saturating_sub(waited);
            if remaining.is_zero() {
                return Err(ureq::Error::Timeout(timeout.reason));
            }
            timeout.after = remaining.into();
        }
        self.inner.resolve(uri, config, timeout)
    }

    fn empty(&self) -> ResolvedSocketAddrs {
        // Proxy targets skip DNS, including requests using a pooled connection.
        // Resolving a new CONNECT proxy can conservatively wait once more.
        self.wait_redirect(None);
        self.inner.empty()
    }
}

impl Client {
    /// A client for one service.
    ///
    /// `user_agent` is not decoration: MusicBrainz **requires** a descriptive
    /// one carrying a way to contact whoever wrote the program, and throttles
    /// anonymous or generic callers as a single shared pool — so a library
    /// that sent `ureq/3.4` would be sharing a rate limit with every other
    /// program that could not be bothered either. Build it with
    /// [`Client::identify`].
    pub fn new(user_agent: impl Into<String>, interval: Duration) -> Client {
        let timing = Arc::new(Mutex::new(RequestTiming::default()));
        Self {
            agent: ureq::Agent::with_parts(
                ureq::Agent::config_builder()
                    .timeout_global(Some(TIMEOUT))
                    .build(),
                BudgetConnector::new(timing.clone()),
                ThrottledResolver {
                    inner: DefaultResolver::default(),
                    interval,
                    timing: timing.clone(),
                },
            ),
            user_agent: user_agent.into(),
            interval,
            last: None,
            timing,
        }
    }

    /// Read a fixed provider without following a redirect to another host.
    pub(crate) fn fixed_provider(user_agent: impl Into<String>, timeout: Duration) -> Client {
        Self {
            agent: provider::fixed_agent(timeout),
            user_agent: user_agent.into(),
            interval: Duration::ZERO,
            last: None,
            timing: Arc::new(Mutex::new(RequestTiming::default())),
        }
    }

    /// The `User-Agent` MusicBrainz asks for: `name/version ( contact )`.
    pub fn identify(name: &str, version: &str, contact: &str) -> String {
        format!("{name}/{version} ( {contact} )")
    }

    /// Fetches a URL and parses the answer as JSON.
    ///
    /// Blocks for as long as the rate requires before sending. That is the
    /// whole point: a caller that could forget to wait is a caller that will.
    /// Bodies over 32 MiB and JSON that is not UTF-8 are refused.
    pub fn get_json(&mut self, url: &str) -> Result<Json, Error> {
        self.get_json_with_auth(url, None)
    }

    /// Send explicit provider credentials in headers, never forwarding them through redirects.
    pub fn post_form_json(
        &mut self,
        url: &str,
        fields: &[(&str, &str)],
        headers: &[(&str, &str)],
    ) -> Result<Json, Error> {
        self.post_form_json_accepting(url, fields, headers, &[])
    }

    /// Submit an AcoustID lookup, including its structured authentication refusals.
    pub fn acoustid_lookup(&mut self, lookup: &crate::acoustid::Lookup<'_>) -> Result<Json, Error> {
        self.post_form_json_accepting(
            crate::acoustid::WEB_SERVICE,
            &lookup.fields(),
            &lookup.headers(),
            &[400, 401, 403],
        )
    }

    /// Decode explicit provider error envelopes on the listed HTTP status codes only.
    /// Never treat a non-success status as a successful JSON answer.
    pub fn post_form_json_accepting(
        &mut self,
        url: &str,
        fields: &[(&str, &str)],
        headers: &[(&str, &str)],
        error_statuses: &[u16],
    ) -> Result<Json, Error> {
        self.wait_turn();
        let mut request = self
            .agent
            .post(url)
            .config()
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .header("User-Agent", &self.user_agent)
            .header("Accept", "application/json");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = request.send_form(fields.iter().copied());
        self.last = Some(Instant::now());
        let mut response = response.map_err(from_ureq)?;
        let status = response.status();
        if status.is_success() {
            return read_json_body(response.body_mut());
        }
        let code = status.as_u16();
        if error_statuses.contains(&code)
            && let Ok(body) = read_json_body(response.body_mut())
            && body.get("status").and_then(Json::as_str) == Some("error")
        {
            return Ok(body);
        }
        Err(from_ureq(ureq::Error::StatusCode(code)))
    }

    /// Use an explicit authorization header with a fixed provider client.
    pub(crate) fn get_json_with_auth(
        &mut self,
        url: &str,
        authorization: Option<&str>,
    ) -> Result<Json, Error> {
        self.wait_turn();
        let request = self
            .agent
            .get(url)
            .header("User-Agent", &self.user_agent)
            .header("Accept", "application/json");
        let request = if let Some(value) = authorization {
            request
                .config()
                .max_redirects(0)
                .build()
                .header("Authorization", value)
        } else {
            request
        };
        let response = request.call();
        self.last = Some(Instant::now());
        let mut response = response.map_err(from_ureq)?;
        read_json_body(response.body_mut())
    }

    /// Fetches a URL and hands back the body as it came.
    ///
    /// The one thing this client downloads that is not an answer to a question:
    /// an image. It waits its turn like everything else.
    ///
    /// At most 32 MiB are accepted. The response reader has an explicit limit
    /// rather than relying on a dependency default; one extra byte detects
    /// oversized bodies even when the server omits their length.
    pub fn get_bytes(&mut self, url: &str) -> Result<Vec<u8>, Error> {
        self.get_bytes_limited(url, MAX_BODY)
    }

    pub(crate) fn get_bytes_limited(&mut self, url: &str, limit: u64) -> Result<Vec<u8>, Error> {
        self.wait_turn();
        let response = self
            .agent
            .get(url)
            .header("User-Agent", &self.user_agent)
            .call();
        self.last = Some(Instant::now());
        let mut response = response.map_err(from_ureq)?;
        provider::body(response.body_mut(), limit)
    }

    /// Sleeps until the next request is allowed.
    fn wait_turn(&mut self) {
        provider::wait_turn(self.last, self.interval);
        self.last = Some(Instant::now());
        let mut timing = self
            .timing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        timing.first_request = true;
        timing.deadline = self
            .agent
            .config()
            .timeouts()
            .global
            .and_then(|timeout| Instant::now().checked_add(timeout));
    }

    /// The minimum delay between the starts of two requests on this client.
    ///
    /// Exposed so a command can tell the user that asking about six hundred
    /// artists will take ten minutes *before* it starts, rather than leaving
    /// them to work it out from a progress line.
    pub fn interval(&self) -> Duration {
        self.interval
    }
}

fn read_json_body(body: &mut ureq::Body) -> Result<Json, Error> {
    // Reading bytes avoids a lossy text conversion changing an external claim.
    let text =
        String::from_utf8(read_bytes_body(body)?).map_err(|e| Error::NotJson(e.to_string()))?;
    crate::json::parse(&text).map_err(|e| Error::NotJson(e.to_string()))
}

fn read_bytes_body(body: &mut ureq::Body) -> Result<Vec<u8>, Error> {
    provider::body(body, MAX_BODY)
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
