//! Wire format of the authenticated IPC protocol (version 1).
//!
//! ```text
//! client → {"oxmgr_ipc":1,"nonce":<client nonce>}
//! daemon → {"oxmgr_ipc":1,"nonce":<server nonce>,"proof":HMAC(key,"server-hello",nonces)}
//! client → {"body":<request JSON>,"proof":HMAC(key,"request",nonces,body)}
//! daemon → {"body":<response JSON>,"proof":HMAC(key,"response",nonces,body)}
//! ```
//!
//! Each HMAC-SHA256 input is the concatenation of its parts, every part
//! prefixed with its length as a big-endian `u64`, so distinct part lists can
//! never collide. Proofs are compared in constant time.

use hmac::{KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::error::{Error, Result};
use crate::key::IpcKey;

/// Protocol version announced in both hello frames.
pub const PROTOCOL_VERSION: u32 = 1;
/// Maximum size of a hello frame.
pub const MAX_HELLO_BYTES: usize = 1024;
/// Maximum size of a response frame (process lists can be long).
pub const MAX_RESPONSE_BYTES: usize = 64 * 1024 * 1024;
/// Maximum size of a request frame accepted by the daemon.
pub const MAX_REQUEST_BYTES: usize = 1024 * 1024;

const NONCE_LEN: usize = 32;

pub(crate) const LABEL_SERVER_HELLO: &[u8] = b"oxmgr-ipc-v1/server-hello";
pub(crate) const LABEL_REQUEST: &[u8] = b"oxmgr-ipc-v1/request";
pub(crate) const LABEL_RESPONSE: &[u8] = b"oxmgr-ipc-v1/response";

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct ClientHello {
    pub(crate) oxmgr_ipc: u32,
    pub(crate) nonce: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct ServerHello {
    pub(crate) oxmgr_ipc: u32,
    pub(crate) nonce: String,
    pub(crate) proof: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct SignedFrame {
    pub(crate) body: String,
    pub(crate) proof: String,
}

/// Per-connection state: the key and both nonces.
pub(crate) struct Session<'a> {
    pub(crate) key: &'a IpcKey,
    pub(crate) client_nonce: String,
    pub(crate) server_nonce: String,
}

impl Session<'_> {
    fn mac(&self, label: &[u8], body: Option<&[u8]>) -> Hmac {
        let mut mac = Hmac::new_from_slice(self.key.bytes()).unwrap_or_else(|_| unreachable!());
        for part in [
            Some(label),
            Some(self.client_nonce.as_bytes()),
            Some(self.server_nonce.as_bytes()),
            body,
        ]
        .into_iter()
        .flatten()
        {
            mac.update(&(part.len() as u64).to_be_bytes());
            mac.update(part);
        }
        mac
    }

    pub(crate) fn proof(&self, label: &[u8], body: Option<&[u8]>) -> String {
        hex::encode(self.mac(label, body).finalize().into_bytes())
    }

    /// Constant-time verification of a hex proof.
    pub(crate) fn verify(&self, label: &[u8], body: Option<&[u8]>, provided: &str) -> bool {
        let Ok(provided) = hex::decode(provided) else {
            return false;
        };
        self.mac(label, body).verify_slice(&provided).is_ok()
    }
}

type Hmac = hmac::Hmac<Sha256>;

pub(crate) fn random_nonce() -> Result<String> {
    let mut bytes = [0_u8; NONCE_LEN];
    getrandom::fill(&mut bytes).map_err(|err| {
        Error::Io(std::io::Error::other(format!(
            "no system randomness: {err}"
        )))
    })?;
    Ok(hex::encode(bytes))
}

pub(crate) fn is_valid_nonce(nonce: &str) -> bool {
    nonce.len() == NONCE_LEN * 2 && nonce.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Reads one newline-terminated JSON frame of at most `max_bytes` bytes without
/// ever buffering more than that.
pub(crate) async fn read_frame<T, R>(reader: &mut R, max_bytes: usize) -> Result<T>
where
    T: for<'de> Deserialize<'de>,
    R: AsyncBufRead + Unpin,
{
    let mut line = Vec::new();
    let limit = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let read = (&mut *reader)
        .take(limit)
        .read_until(b'\n', &mut line)
        .await
        .map_err(|err| Error::ConnectionClosed(err.to_string()))?;
    if read == 0 {
        return Err(Error::ConnectionClosed(
            "peer closed the connection before replying".into(),
        ));
    }
    if line.last() != Some(&b'\n') {
        if line.len() > max_bytes {
            return Err(Error::Protocol(format!(
                "frame exceeds the {max_bytes}-byte limit"
            )));
        }
        return Err(Error::ConnectionClosed(
            "connection closed in the middle of a frame".into(),
        ));
    }
    line.pop();
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    serde_json::from_slice(&line).map_err(|err| Error::Protocol(format!("malformed frame: {err}")))
}

/// Serialises `value` as one JSON line and flushes it.
pub(crate) async fn write_frame<T, W>(writer: &mut W, value: &T) -> Result<()>
where
    T: Serialize,
    W: AsyncWrite + Unpin,
{
    let mut payload =
        serde_json::to_vec(value).map_err(|err| Error::Protocol(format!("encode: {err}")))?;
    payload.push(b'\n');
    writer.write_all(&payload).await?;
    writer.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(key: &IpcKey) -> Session<'_> {
        Session {
            key,
            client_nonce: "a".repeat(64),
            server_nonce: "b".repeat(64),
        }
    }

    /// Golden vector shared with the TypeScript SDK (`test/vectors.json`).
    #[test]
    fn proofs_match_golden_vectors() {
        let key = IpcKey::from_bytes([7; 32]);
        let s = session(&key);
        assert_eq!(
            s.proof(LABEL_SERVER_HELLO, None),
            GOLDEN_SERVER_HELLO,
            "server hello proof"
        );
        assert_eq!(
            s.proof(LABEL_REQUEST, Some(br#"{"type":"ping"}"#)),
            GOLDEN_REQUEST,
            "request proof"
        );
    }

    pub(crate) const GOLDEN_SERVER_HELLO: &str =
        "5510637d627c5d719c8187b8ef24df92d343322e143ea01d9e29fac8eeffaa37";
    pub(crate) const GOLDEN_REQUEST: &str =
        "36744a1ebe395750e2ef13534a1e10ce3d963a1826cfc39db1a247363407b9e4";

    #[test]
    fn verify_accepts_own_proof_and_rejects_tampering() {
        let key = IpcKey::from_bytes([1; 32]);
        let s = session(&key);
        let proof = s.proof(LABEL_RESPONSE, Some(b"body"));
        assert!(s.verify(LABEL_RESPONSE, Some(b"body"), &proof));
        assert!(!s.verify(LABEL_RESPONSE, Some(b"bodz"), &proof));
        assert!(!s.verify(LABEL_REQUEST, Some(b"body"), &proof));
        assert!(!s.verify(LABEL_RESPONSE, Some(b"body"), "not-hex"));
        assert!(!s.verify(LABEL_RESPONSE, Some(b"body"), ""));
    }

    #[test]
    fn nonces_are_random_and_valid() {
        let a = random_nonce().expect("nonce");
        let b = random_nonce().expect("nonce");
        assert!(is_valid_nonce(&a));
        assert_ne!(a, b);
        assert!(!is_valid_nonce("xyz"));
        assert!(!is_valid_nonce(&"g".repeat(64)));
    }

    #[tokio::test]
    async fn read_frame_enforces_size_limit() {
        let data = vec![b'a'; 2048];
        let mut reader = tokio::io::BufReader::new(&data[..]);
        let err = read_frame::<serde_json::Value, _>(&mut reader, 1024)
            .await
            .expect_err("too big");
        assert_eq!(err.code(), crate::ErrorCode::Protocol);
    }

    #[tokio::test]
    async fn read_frame_reports_eof_and_truncation() {
        let mut empty = tokio::io::BufReader::new(&b""[..]);
        let err = read_frame::<serde_json::Value, _>(&mut empty, 64)
            .await
            .expect_err("eof");
        assert_eq!(err.code(), crate::ErrorCode::ConnectionClosed);

        let mut partial = tokio::io::BufReader::new(&b"{\"a\":1"[..]);
        let err = read_frame::<serde_json::Value, _>(&mut partial, 64)
            .await
            .expect_err("partial");
        assert_eq!(err.code(), crate::ErrorCode::ConnectionClosed);
    }

    #[tokio::test]
    async fn read_frame_accepts_crlf_and_rejects_garbage() {
        let mut crlf = tokio::io::BufReader::new(&b"{\"a\":1}\r\n"[..]);
        let value: serde_json::Value = read_frame(&mut crlf, 64).await.expect("crlf");
        assert_eq!(value["a"], 1);

        let mut garbage = tokio::io::BufReader::new(&b"nope\n"[..]);
        let err = read_frame::<serde_json::Value, _>(&mut garbage, 64)
            .await
            .expect_err("garbage");
        assert_eq!(err.code(), crate::ErrorCode::Protocol);
    }
}
