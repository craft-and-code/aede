//! PIN pairing and authenticated reconnection, following pyatv 0.18.0's HAP exchange.
//! All server SRP and long-term signature proofs are checked before credentials are published.
use super::{crypto, tlv, wire::Wire};
use std::{
    net::Ipv4Addr,
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};
const HEADERS: &[(&str, &str)] = &[
    ("Content-Type", "application/octet-stream"),
    ("X-Apple-HKP", "3"),
];

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Data {
    version: u8,
    client_id: Vec<u8>,
    seed: [u8; 32],
    server_id: Vec<u8>,
    server_key: [u8; 32],
}
impl Drop for Data {
    fn drop(&mut self) {
        self.seed.fill(0);
    }
}
/// Private pairing material. Debug is intentionally redacted; callers must seal serialized bytes.
#[derive(Clone)]
pub struct Credentials {
    data: Data,
}
impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AirPlayCredentials(<redacted>)")
    }
}
impl Credentials {
    /// Serialize only for an authenticated, encrypted native credential store, never the UI/logs.
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec(&self.data)
            .map_err(|_| "AirPlay credentials cannot be serialized".into())
    }
    /// Read one bounded private credential document; no network operation is performed.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > 4096 {
            return Err("AirPlay credentials exceed the limit".into());
        }
        let data: Data =
            serde_json::from_slice(bytes).map_err(|_| "invalid stored AirPlay credentials")?;
        if data.version != 1
            || data.client_id.is_empty()
            || data.client_id.len() > 128
            || data.server_id.is_empty()
            || data.server_id.len() > 128
            || data.seed.iter().all(|v| *v == 0)
            || data.server_key.iter().all(|v| *v == 0)
        {
            return Err("invalid stored AirPlay identity".into());
        }
        Ok(Self { data })
    }
    /// Verify the exact receiver's stored key without starting media or changing an output.
    pub fn verify(
        &self,
        bind: Ipv4Addr,
        endpoint: &str,
        cancelled: Arc<AtomicBool>,
    ) -> Result<(), String> {
        let mut wire = Wire::connect(bind, endpoint, cancelled)?;
        verify(&mut wire, self).map(|_| ())
    }
}

/// One short-lived PIN exchange on its original control connection.
pub struct Pairing {
    wire: Wire,
    seed: [u8; 32],
    identity: Vec<u8>,
    salt: Vec<u8>,
    server: Vec<u8>,
    began: Instant,
}
impl Pairing {
    /// Show the receiver's PIN and capture its HAP challenge. The caller owns cancellation.
    pub fn begin(
        bind: Ipv4Addr,
        endpoint: &str,
        cancelled: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let mut wire = Wire::connect(bind, endpoint, cancelled)?;
        wire.checked("POST", "/pair-pin-start", HEADERS, &[])?;
        let body = tlv::encode(&[(0, &[0]), (6, &[1])])?;
        let reply = tlv::reply(&wire.checked("POST", "/pair-setup", HEADERS, &body)?, 2)?;
        Ok(Self {
            wire,
            seed: crypto::random()?,
            identity: crypto::identifier()?.into_bytes(),
            salt: tlv::field(&reply, 2, 16, 64)?.to_vec(),
            server: tlv::field(&reply, 3, 1, 384)?.to_vec(),
            began: Instant::now(),
        })
    }
    /// Consume one PIN attempt and return mutually authenticated long-term credentials.
    pub fn finish(mut self, pin: &str) -> Result<Credentials, String> {
        if self.began.elapsed() > Duration::from_secs(120) {
            return Err("AirPlay pairing expired; select the receiver again".into());
        }
        let proof = crypto::SrpProof::new(&self.seed, &self.salt, &self.server, pin)?;
        let body = tlv::encode(&[(6, &[3]), (3, &proof.public), (4, &proof.proof)])?;
        let response = tlv::reply(
            &self.wire.checked("POST", "/pair-setup", HEADERS, &body)?,
            4,
        )?;
        proof.verify(tlv::field(&response, 4, 64, 64)?)?;
        let public = crypto::public(&self.seed)?;
        let sign_key = crypto::derive(
            &proof.key,
            b"Pair-Setup-Controller-Sign-Salt",
            b"Pair-Setup-Controller-Sign-Info",
        )?;
        let signature = crypto::sign(
            &self.seed,
            &[sign_key.as_slice(), &self.identity, &public].concat(),
        )?;
        let plain = tlv::encode(&[(1, &self.identity), (3, &public), (10, &signature)])?;
        let key = crypto::derive(
            &proof.key,
            b"Pair-Setup-Encrypt-Salt",
            b"Pair-Setup-Encrypt-Info",
        )?;
        let encrypted = crypto::seal(&key, b"PS-Msg05", &[], &plain)?;
        let body = tlv::encode(&[(6, &[5]), (5, &encrypted)])?;
        let response = tlv::reply(
            &self.wire.checked("POST", "/pair-setup", HEADERS, &body)?,
            6,
        )?;
        let decrypted = crypto::open(&key, b"PS-Msg06", &[], tlv::field(&response, 5, 16, 4096)?)?;
        let fields = tlv::decode(&decrypted)?;
        let server_id = tlv::field(&fields, 1, 1, 128)?;
        let server_key = tlv::field(&fields, 3, 32, 32)?;
        let signature = tlv::field(&fields, 10, 64, 64)?;
        let sign_key = crypto::derive(
            &proof.key,
            b"Pair-Setup-Accessory-Sign-Salt",
            b"Pair-Setup-Accessory-Sign-Info",
        )?;
        crypto::verify(
            server_key,
            &[sign_key.as_slice(), server_id, server_key].concat(),
            signature,
        )?;
        Ok(Credentials {
            data: Data {
                version: 1,
                client_id: self.identity.clone(),
                seed: self.seed,
                server_id: server_id.to_vec(),
                server_key: server_key
                    .try_into()
                    .map_err(|_| "invalid AirPlay identity key")?,
            },
        })
    }
}
impl Drop for Pairing {
    fn drop(&mut self) {
        self.seed.fill(0);
    }
}

pub(super) fn verify(wire: &mut Wire, credentials: &Credentials) -> Result<Vec<u8>, String> {
    let (private, public) = crypto::exchange()?;
    let body = tlv::encode(&[(6, &[1]), (3, &public)])?;
    let response = tlv::reply(&wire.checked("POST", "/pair-verify", HEADERS, &body)?, 2)?;
    let peer = tlv::field(&response, 3, 32, 32)?;
    let secret = crypto::shared(private, peer)?;
    let key = crypto::derive(
        &secret,
        b"Pair-Verify-Encrypt-Salt",
        b"Pair-Verify-Encrypt-Info",
    )?;
    let decrypted = crypto::open(&key, b"PV-Msg02", &[], tlv::field(&response, 5, 16, 4096)?)?;
    let fields = tlv::decode(&decrypted)?;
    let identity = tlv::field(&fields, 1, 1, 128)?;
    if identity != credentials.data.server_id {
        return Err("AirPlay receiver identity changed; pair it again explicitly".into());
    }
    crypto::verify(
        &credentials.data.server_key,
        &[peer, identity, &public].concat(),
        tlv::field(&fields, 10, 64, 64)?,
    )?;
    let signature = crypto::sign(
        &credentials.data.seed,
        &[public.as_slice(), &credentials.data.client_id, peer].concat(),
    )?;
    let plain = tlv::encode(&[(1, &credentials.data.client_id), (10, &signature)])?;
    let encrypted = crypto::seal(&key, b"PV-Msg03", &[], &plain)?;
    let body = tlv::encode(&[(6, &[3]), (5, &encrypted)])?;
    tlv::reply(&wire.checked("POST", "/pair-verify", HEADERS, &body)?, 4)?;
    wire.encrypt(
        crypto::derive(&secret, b"Control-Salt", b"Control-Write-Encryption-Key")?,
        crypto::derive(&secret, b"Control-Salt", b"Control-Read-Encryption-Key")?,
    )?;
    Ok(secret)
}

#[cfg(test)]
#[path = "pairing_tests.rs"]
mod tests;
