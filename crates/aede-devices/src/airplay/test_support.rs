//! Synthetic receiver, independent SRP server arithmetic and real fragmented TCP/UDP exchanges.
//! No device, keychain, user credential or audio file is accessed by these tests.
use super::{crypto, tlv, wire};
use num_bigint::BigUint;
use sha2::{Digest, Sha512};
use srp::{groups::G_3072, server::SrpServer};
use std::{
    collections::{BTreeMap, VecDeque},
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    time::Duration,
};
pub(super) const SEED: [u8; 32] = [71; 32];
pub(super) const ID: &[u8] = b"synthetic-apple-tv";
pub(super) fn listener() -> (TcpListener, String) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let e = l.local_addr().unwrap().to_string();
    (l, e)
}
pub(super) struct Message {
    pub(super) first: String,
    pub(super) headers: BTreeMap<String, String>,
    pub(super) body: Vec<u8>,
}
pub(super) struct Peer {
    stream: TcpStream,
    cipher: Option<crypto::Channel>,
    buffer: VecDeque<u8>,
}
impl Peer {
    pub(super) fn accept(listener: &TcpListener) -> Self {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        Self {
            stream,
            cipher: None,
            buffer: VecDeque::new(),
        }
    }
    fn read(&mut self, bytes: &mut [u8]) {
        for byte in bytes {
            if self.buffer.is_empty() {
                if let Some(cipher) = &mut self.cipher {
                    let mut head = [0; 2];
                    self.stream.read_exact(&mut head).unwrap();
                    let mut body = vec![0; usize::from(u16::from_le_bytes(head)) + 16];
                    self.stream.read_exact(&mut body).unwrap();
                    self.buffer.extend(cipher.decode(head, &body).unwrap());
                } else {
                    let mut one = [0];
                    self.stream.read_exact(&mut one).unwrap();
                    self.buffer.push_back(one[0]);
                }
            }
            *byte = self.buffer.pop_front().unwrap();
        }
    }
    pub(super) fn message(&mut self) -> Message {
        let mut raw = Vec::new();
        while !raw.ends_with(b"\r\n\r\n") {
            assert!(raw.len() < 16384);
            let mut b = [0];
            self.read(&mut b);
            raw.push(b[0]);
        }
        let text = std::str::from_utf8(&raw).unwrap();
        let mut lines = text.split("\r\n");
        let first = lines.next().unwrap().to_string();
        let headers: BTreeMap<String, String> = lines
            .filter(|l| !l.is_empty())
            .map(|l| {
                let (k, v) = l.split_once(':').unwrap();
                (k.to_ascii_lowercase(), v.trim().into())
            })
            .collect();
        let mut body = vec![
            0;
            headers
                .get("content-length")
                .map(|s| s.parse().unwrap())
                .unwrap_or(0)
        ];
        self.read(&mut body);
        Message {
            first,
            headers,
            body,
        }
    }
    pub(super) fn send(&mut self, bytes: &[u8]) {
        let encrypted = self.cipher.as_mut().map(|c| c.encode(bytes).unwrap());
        for chunk in encrypted.as_deref().unwrap_or(bytes).chunks(37) {
            self.stream.write_all(chunk).unwrap();
        }
    }
    /// Heartbeats may interleave media reads on slower test hosts.
    pub(super) fn media_message(&mut self) -> Message {
        for _ in 0..4 {
            let request = self.message();
            if request.first != "POST /feedback RTSP/1.0" {
                return request;
            }
            self.reply(&request, &[]);
        }
        panic!("missing media control request after bounded feedback replies");
    }
    pub(super) fn reply(&mut self, request: &Message, body: &[u8]) {
        let protocol = request.first.split_whitespace().last().unwrap();
        let mut response = format!(
            "{protocol} 200 OK\r\nContent-Length: {}\r\nCSeq: {}\r\n\r\n",
            body.len(),
            request.headers["cseq"]
        )
        .into_bytes();
        response.extend(body);
        self.send(&response);
    }
    pub(super) fn encrypt(&mut self, secret: &[u8], events: bool) {
        let (salt, write, read) = if events {
            (
                b"Events-Salt".as_slice(),
                b"Events-Write-Encryption-Key".as_slice(),
                b"Events-Read-Encryption-Key".as_slice(),
            )
        } else {
            (
                b"Control-Salt".as_slice(),
                b"Control-Read-Encryption-Key".as_slice(),
                b"Control-Write-Encryption-Key".as_slice(),
            )
        };
        self.cipher = Some(crypto::Channel::new(
            crypto::derive(secret, salt, write).unwrap(),
            crypto::derive(secret, salt, read).unwrap(),
        ));
    }
}
#[derive(Clone, Copy)]
pub(super) enum PairReply {
    Valid,
    BadProof,
    BadSignature,
}
pub(super) fn pair(peer: &mut Peer, corrupt: PairReply) -> Option<(Vec<u8>, Vec<u8>)> {
    pair_with_pin(peer, corrupt, "1234")
}

pub(super) fn pair_with_pin(
    peer: &mut Peer,
    corrupt: PairReply,
    pin: &str,
) -> Option<(Vec<u8>, Vec<u8>)> {
    let r = peer.message();
    assert_eq!(r.first, "POST /pair-pin-start HTTP/1.1");
    peer.reply(&r, &[]);
    let r = peer.message();
    assert_eq!(r.first, "POST /pair-setup HTTP/1.1");
    assert_eq!(tlv::reply(&r.body, 1).unwrap()[&0], [0]);
    let salt = [9; 16];
    let b = BigUint::from_bytes_be(&[17; 32]);
    let x = BigUint::from_bytes_be(&Sha512::digest(
        [
            salt.as_slice(),
            &Sha512::digest(format!("Pair-Setup:{pin}")),
        ]
        .concat(),
    ));
    let verifier = G_3072.g.modpow(&x, &G_3072.n);
    let server = SrpServer::<Sha512>::new(&G_3072);
    let public = server
        .compute_b_pub(&b, &srp::utils::compute_k::<Sha512>(&G_3072), &verifier)
        .to_bytes_be();
    peer.reply(
        &r,
        &tlv::encode(&[(6, &[2]), (2, &salt), (3, &public)]).unwrap(),
    );
    let r = peer.message();
    let fields = tlv::reply(&r.body, 3).unwrap();
    let a = tlv::field(&fields, 3, 1, 384).unwrap();
    let pad = |p: &[u8]| {
        let mut v = vec![0; 384];
        v[384 - p.len()..].copy_from_slice(p);
        v
    };
    let u = srp::utils::compute_u::<Sha512>(&pad(a), &pad(&public));
    let secret = server.compute_premaster_secret(&BigUint::from_bytes_be(a), &verifier, &u, &b);
    let key = Sha512::digest(secret.to_bytes_be());
    let xor: Vec<u8> = Sha512::digest(G_3072.n.to_bytes_be())
        .iter()
        .zip(Sha512::digest(G_3072.g.to_bytes_be()))
        .map(|(a, b)| a ^ b)
        .collect();
    let m1 = Sha512::digest(
        [
            xor.as_slice(),
            &Sha512::digest(b"Pair-Setup"),
            &salt,
            a,
            &public,
            &key,
        ]
        .concat(),
    );
    if fields[&4] != m1.as_slice() {
        peer.reply(&r, &tlv::encode(&[(6, &[4]), (7, &[2])]).unwrap());
        return None;
    }
    let mut m2 = Sha512::digest([a, m1.as_slice(), key.as_slice()].concat()).to_vec();
    if matches!(corrupt, PairReply::BadProof) {
        m2[0] ^= 1;
    }
    peer.reply(&r, &tlv::encode(&[(6, &[4]), (4, &m2)]).unwrap());
    if matches!(corrupt, PairReply::BadProof) {
        return None;
    }
    let r = peer.message();
    let fields = tlv::reply(&r.body, 5).unwrap();
    let cipher =
        crypto::derive(&key, b"Pair-Setup-Encrypt-Salt", b"Pair-Setup-Encrypt-Info").unwrap();
    let plain = crypto::open(&cipher, b"PS-Msg05", &[], &fields[&5]).unwrap();
    let fields = tlv::decode(&plain).unwrap();
    let client = fields[&1].clone();
    let client_key = fields[&3].clone();
    let sign = crypto::derive(
        &key,
        b"Pair-Setup-Controller-Sign-Salt",
        b"Pair-Setup-Controller-Sign-Info",
    )
    .unwrap();
    crypto::verify(
        &client_key,
        &[sign.as_slice(), &client, &client_key].concat(),
        &fields[&10],
    )
    .unwrap();
    let public = crypto::public(&SEED).unwrap();
    let sign = crypto::derive(
        &key,
        b"Pair-Setup-Accessory-Sign-Salt",
        b"Pair-Setup-Accessory-Sign-Info",
    )
    .unwrap();
    let mut signature = crypto::sign(&SEED, &[sign.as_slice(), ID, &public].concat()).unwrap();
    if matches!(corrupt, PairReply::BadSignature) {
        signature[0] ^= 1;
    }
    let plain = tlv::encode(&[(1, ID), (3, &public), (10, &signature)]).unwrap();
    let encrypted = crypto::seal(&cipher, b"PS-Msg06", &[], &plain).unwrap();
    peer.reply(&r, &tlv::encode(&[(6, &[6]), (5, &encrypted)]).unwrap());
    Some((client, client_key))
}
pub(super) fn verify(
    peer: &mut Peer,
    client: &[u8],
    client_key: &[u8],
    bad_signature: bool,
) -> Vec<u8> {
    let r = peer.message();
    assert_eq!(r.first, "POST /pair-verify HTTP/1.1");
    let fields = tlv::reply(&r.body, 1).unwrap();
    let client_ephemeral = &fields[&3];
    let (private, public) = crypto::exchange().unwrap();
    let secret = crypto::shared(private, client_ephemeral).unwrap();
    let key = crypto::derive(
        &secret,
        b"Pair-Verify-Encrypt-Salt",
        b"Pair-Verify-Encrypt-Info",
    )
    .unwrap();
    let mut signature =
        crypto::sign(&SEED, &[public.as_slice(), ID, client_ephemeral].concat()).unwrap();
    if bad_signature {
        signature[0] ^= 1;
    }
    let plain = tlv::encode(&[(1, ID), (10, &signature)]).unwrap();
    let encrypted = crypto::seal(&key, b"PV-Msg02", &[], &plain).unwrap();
    peer.reply(
        &r,
        &tlv::encode(&[(6, &[2]), (3, &public), (5, &encrypted)]).unwrap(),
    );
    if bad_signature {
        return secret;
    }
    let r = peer.message();
    let fields = tlv::reply(&r.body, 3).unwrap();
    let plain = crypto::open(&key, b"PV-Msg03", &[], &fields[&5]).unwrap();
    let fields = tlv::decode(&plain).unwrap();
    assert_eq!(fields[&1], client);
    crypto::verify(
        client_key,
        &[client_ephemeral.as_slice(), client, &public].concat(),
        &fields[&10],
    )
    .unwrap();
    peer.reply(&r, &tlv::encode(&[(6, &[4])]).unwrap());
    peer.encrypt(&secret, false);
    secret
}
pub(super) fn plist_dictionary(
    fields: impl IntoIterator<Item = (&'static str, plist::Value)>,
) -> Vec<u8> {
    wire::encode(&plist::Value::Dictionary(
        fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
    ))
    .unwrap()
}
