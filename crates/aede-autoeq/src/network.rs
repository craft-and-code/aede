//! Explicit bounded HTTPS to reviewed source paths, without redirect or retry loops.
use crate::{DATA_REVISION, Fetch};
use std::time::Duration;
pub(super) struct Network {
    agent: ureq::Agent,
}
impl Network {
    pub fn new() -> Self {
        Self {
            agent: ureq::Agent::config_builder()
                .https_only(true)
                .max_redirects(0)
                .http_status_as_error(false)
                .timeout_global(Some(Duration::from_secs(25)))
                .build()
                .into(),
        }
    }
    fn read(&self, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        let mut response = self
            .agent
            .get(url)
            .header(
                "User-Agent",
                concat!(
                    "Aede/",
                    env!("CARGO_PKG_VERSION"),
                    " (https://github.com/craft-and-code/aede)"
                ),
            )
            .header("Accept", "text/plain")
            .call()
            .map_err(|e| format!("AutoEq network request failed: {e}"))?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(format!(
                "AutoEq source returned HTTP {status}; cached data was kept. Try again later."
            ));
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(limit as u64 + 1)
            .read_to_vec()
            .map_err(|e| format!("AutoEq response could not be read within its size limit: {e}"))?;
        if bytes.len() > limit {
            return Err("AutoEq download exceeded its size limit.".into());
        }
        Ok(bytes)
    }
}
impl Fetch for Network {
    fn get(&mut self, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        let prefix = format!(
            "https://raw.githubusercontent.com/jaakkopasanen/AutoEq/{DATA_REVISION}/results/"
        );
        if !url.starts_with(&prefix)
            || url.contains(['?', '#'])
            || !(url.ends_with("/INDEX.md") || url.ends_with("%20ParametricEQ.txt"))
        {
            return Err("AutoEq fetch only accepts the reviewed immutable source paths.".into());
        }
        self.read(url, limit)
    }
}
#[cfg(test)]
#[path = "network_tests.rs"]
mod tests;
