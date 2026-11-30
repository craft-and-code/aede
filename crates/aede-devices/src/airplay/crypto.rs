//! HAP crypto framing and protocol-specific SRP proofs. Primitives come from ring/RustCrypto.
//! Wire sequencing follows pyatv 0.18.0; see ../../third-party/pyatv-LICENSE.md.
use num_bigint::BigUint;
use ring::{
    aead, agreement, hkdf,
    rand::{SecureRandom, SystemRandom},
    signature,
};
use sha2::{Digest, Sha512};
use srp::{client::SrpClient, groups::G_3072};
use subtle::ConstantTimeEq;

pub(super) fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "AirPlay random source unavailable")?;
    if bytes.iter().all(|b| *b == 0) {
        return Err("AirPlay random source unavailable".into());
    }
    Ok(bytes)
}
pub(super) fn identifier() -> Result<String, String> {
    let mut bytes = random::<16>()?;
    bytes[6] = (bytes[6] & 15) | 64;
    bytes[8] = (bytes[8] & 63) | 128;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}
struct KeyLength;
impl hkdf::KeyType for KeyLength {
    fn len(&self) -> usize {
        32
    }
}
pub(super) fn derive(secret: &[u8], salt: &[u8], info: &[u8]) -> Result<[u8; 32], String> {
    let key = hkdf::Salt::new(hkdf::HKDF_SHA512, salt).extract(secret);
    let info = [info];
    let expanded = key
        .expand(&info, KeyLength)
        .map_err(|_| "AirPlay key derivation failed")?;
    let mut bytes = [0; 32];
    expanded
        .fill(&mut bytes)
        .map_err(|_| "AirPlay key derivation failed")?;
    Ok(bytes)
}
pub(super) fn public(seed: &[u8; 32]) -> Result<Vec<u8>, String> {
    use signature::KeyPair;
    Ok(signature::Ed25519KeyPair::from_seed_unchecked(seed)
        .map_err(|_| "invalid AirPlay identity")?
        .public_key()
        .as_ref()
        .to_vec())
}
pub(super) fn sign(seed: &[u8; 32], message: &[u8]) -> Result<Vec<u8>, String> {
    Ok(signature::Ed25519KeyPair::from_seed_unchecked(seed)
        .map_err(|_| "invalid AirPlay identity")?
        .sign(message)
        .as_ref()
        .to_vec())
}
pub(super) fn verify(key: &[u8], message: &[u8], proof: &[u8]) -> Result<(), String> {
    signature::UnparsedPublicKey::new(&signature::ED25519, key)
        .verify(message, proof)
        .map_err(|_| "AirPlay receiver signature verification failed".into())
}
pub(super) fn exchange() -> Result<(agreement::EphemeralPrivateKey, Vec<u8>), String> {
    let key = agreement::EphemeralPrivateKey::generate(&agreement::X25519, &SystemRandom::new())
        .map_err(|_| "AirPlay key generation failed")?;
    let public = key
        .compute_public_key()
        .map_err(|_| "AirPlay key generation failed")?
        .as_ref()
        .to_vec();
    Ok((key, public))
}
pub(super) fn shared(key: agreement::EphemeralPrivateKey, peer: &[u8]) -> Result<Vec<u8>, String> {
    agreement::agree_ephemeral(
        key,
        &agreement::UnparsedPublicKey::new(&agreement::X25519, peer),
        |key| key.to_vec(),
    )
    .map_err(|_| "invalid AirPlay receiver exchange key".into())
}
fn cipher(key: &[u8]) -> Result<aead::LessSafeKey, String> {
    aead::UnboundKey::new(&aead::CHACHA20_POLY1305, key)
        .map(aead::LessSafeKey::new)
        .map_err(|_| "invalid AirPlay encryption key".into())
}
fn nonce(value: &[u8]) -> Result<aead::Nonce, String> {
    if value.len() != 8 {
        return Err("invalid AirPlay nonce".into());
    }
    let mut nonce = [0; 12];
    nonce[4..].copy_from_slice(value);
    Ok(aead::Nonce::assume_unique_for_key(nonce))
}
pub(super) fn seal(
    key: &[u8],
    counter: &[u8],
    aad: &[u8],
    plain: &[u8],
) -> Result<Vec<u8>, String> {
    let mut bytes = plain.to_vec();
    cipher(key)?
        .seal_in_place_append_tag(nonce(counter)?, aead::Aad::from(aad), &mut bytes)
        .map_err(|_| "AirPlay encryption failed")?;
    Ok(bytes)
}
pub(super) fn open(
    key: &[u8],
    counter: &[u8],
    aad: &[u8],
    encrypted: &[u8],
) -> Result<Vec<u8>, String> {
    let mut bytes = encrypted.to_vec();
    let plain = cipher(key)?
        .open_in_place(nonce(counter)?, aead::Aad::from(aad), &mut bytes)
        .map_err(|_| "AirPlay encrypted reply verification failed")?;
    Ok(plain.to_vec())
}
pub(super) struct Channel {
    write: [u8; 32],
    read: [u8; 32],
    sent: u64,
    received: u64,
}
impl Channel {
    pub(super) fn new(write: [u8; 32], read: [u8; 32]) -> Self {
        Self {
            write,
            read,
            sent: 0,
            received: 0,
        }
    }
    pub(super) fn encode(&mut self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        if bytes.len() > 512 * 1024 {
            return Err("AirPlay request is too large".into());
        }
        let mut out = Vec::new();
        for part in bytes.chunks(1024) {
            let next = self
                .sent
                .checked_add(1)
                .ok_or("AirPlay encryption counter exhausted")?;
            let size = (part.len() as u16).to_le_bytes();
            let encrypted = seal(&self.write, &self.sent.to_le_bytes(), &size, part)?;
            self.sent = next;
            out.extend(size);
            out.extend(encrypted);
        }
        Ok(out)
    }
    pub(super) fn decode(&mut self, header: [u8; 2], body: &[u8]) -> Result<Vec<u8>, String> {
        let size = usize::from(u16::from_le_bytes(header));
        if !(1..=1024).contains(&size) || body.len() != size + 16 {
            return Err("invalid AirPlay encrypted frame".into());
        }
        let next = self
            .received
            .checked_add(1)
            .ok_or("AirPlay decryption counter exhausted")?;
        let plain = open(&self.read, &self.received.to_le_bytes(), &header, body)?;
        self.received = next;
        Ok(plain)
    }
}
impl Drop for Channel {
    fn drop(&mut self) {
        self.write.fill(0);
        self.read.fill(0);
    }
}

pub(super) struct SrpProof {
    pub(super) public: Vec<u8>,
    pub(super) proof: Vec<u8>,
    pub(super) key: Vec<u8>,
    expected: Vec<u8>,
}
impl SrpProof {
    pub(super) fn new(
        private: &[u8],
        salt: &[u8],
        server: &[u8],
        pin: &str,
    ) -> Result<Self, String> {
        if private.len() != 32
            || !(16..=64).contains(&salt.len())
            || !(1..=384).contains(&server.len())
            || !(4..=8).contains(&pin.len())
            || !pin.bytes().all(|b| b.is_ascii_digit())
        {
            return Err("invalid AirPlay pairing code or challenge".into());
        }
        let client = SrpClient::<Sha512>::new(&G_3072);
        let private = BigUint::from_bytes_be(private);
        let server = BigUint::from_bytes_be(server);
        if private == BigUint::default() || server == BigUint::default() || server >= G_3072.n {
            return Err("invalid AirPlay SRP public key".into());
        }
        let public = client.compute_a_pub(&private).to_bytes_be();
        let server = server.to_bytes_be();
        let pad = |v: &[u8]| {
            let mut out = vec![0; 384];
            out[384 - v.len()..].copy_from_slice(v);
            out
        };
        let u = srp::utils::compute_u::<Sha512>(&pad(&public), &pad(&server));
        if u == BigUint::default() {
            return Err("invalid AirPlay SRP scrambling parameter".into());
        }
        let k = srp::utils::compute_k::<Sha512>(&G_3072);
        let canonical = pin.trim_start_matches('0');
        let identity = SrpClient::<Sha512>::compute_identity_hash(
            b"Pair-Setup",
            if canonical.is_empty() {
                b"0"
            } else {
                canonical.as_bytes()
            },
        );
        let x = SrpClient::<Sha512>::compute_x(&identity, salt);
        let secret =
            client.compute_premaster_secret(&BigUint::from_bytes_be(&server), &k, &x, &private, &u);
        let key = Sha512::digest(secret.to_bytes_be()).to_vec();
        // HAP uses RFC 5054's full identity-bound proof, unlike srp 0.6's abbreviated M1.
        let n = Sha512::digest(G_3072.n.to_bytes_be());
        let g = Sha512::digest(G_3072.g.to_bytes_be());
        let xor: Vec<u8> = n.iter().zip(g).map(|(a, b)| a ^ b).collect();
        let proof = Sha512::digest(
            [
                xor,
                Sha512::digest(b"Pair-Setup").to_vec(),
                salt.to_vec(),
                public.clone(),
                server,
                key.clone(),
            ]
            .concat(),
        )
        .to_vec();
        let expected =
            Sha512::digest([public.clone(), proof.clone(), key.clone()].concat()).to_vec();
        Ok(Self {
            public,
            proof,
            key,
            expected,
        })
    }
    pub(super) fn verify(&self, server: &[u8]) -> Result<(), String> {
        if self.expected.as_slice().ct_eq(server).unwrap_u8() == 1 {
            Ok(())
        } else {
            Err("AirPlay pairing proof verification failed".into())
        }
    }
}
impl Drop for SrpProof {
    fn drop(&mut self) {
        self.key.fill(0);
        self.expected.fill(0);
    }
}

#[cfg(test)]
#[path = "crypto_tests.rs"]
mod tests;
