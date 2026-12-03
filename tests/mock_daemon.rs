//! Adversarial tests against scripted fake daemons: squatters, tampering,
//! stalls and the "never resend a delivered request" guarantee.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hmac::{KeyInit, Mac};
use oxmgr_sdk::{Client, ErrorCode, IpcKey, RetryPolicy};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

const KEY: [u8; 32] = [9; 32];

fn proof(label: &str, client: &str, server: &str, body: Option<&str>) -> String {
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(&KEY).unwrap();
    for part in [Some(label), Some(client), Some(server), body]
        .into_iter()
        .flatten()
    {
        mac.update(&(part.len() as u64).to_be_bytes());
        mac.update(part.as_bytes());
    }
    hex::encode(mac.finalize().into_bytes())
}

fn client_for(addr: &str, retry: RetryPolicy) -> Client {
    Client::builder()
        .daemon_addr(addr)
        .key(IpcKey::from_bytes(KEY))
        .connect_timeout(Duration::from_millis(500))
        .request_timeout(Duration::from_millis(800))
        .retry(retry)
        .build()
}

/// Runs `handler` for every accepted connection and counts connections.
async fn serve<F, Fut>(handler: F) -> (String, Arc<AtomicUsize>)
where
    F: Fn(TcpStream) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let count = Arc::new(AtomicUsize::new(0));
    let counter = count.clone();
    let handler = Arc::new(handler);
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            counter.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(handler(stream));
        }
    });
    (addr, count)
}

/// A correct daemon handshake; returns the reader and both nonces.
async fn handshake(stream: TcpStream) -> (BufReader<TcpStream>, String, String) {
    let mut conn = BufReader::new(stream);
    let mut line = String::new();
    conn.read_line(&mut line).await.unwrap();
    let hello: Value = serde_json::from_str(&line).unwrap();
    let client_nonce = hello["nonce"].as_str().unwrap().to_string();
    let server_nonce = "c".repeat(64);
    let reply = json!({
        "oxmgr_ipc": 1,
        "nonce": server_nonce,
        "proof": proof("oxmgr-ipc-v1/server-hello", &client_nonce, &server_nonce, None),
    });
    conn.get_mut()
        .write_all(format!("{reply}\n").as_bytes())
        .await
        .unwrap();
    (conn, client_nonce, server_nonce)
}

#[tokio::test]
async fn honest_fake_daemon_roundtrip_verifies_request_signature() {
    let (addr, _) = serve(|stream| async move {
        let (mut conn, cn, sn) = handshake(stream).await;
        let mut line = String::new();
        conn.read_line(&mut line).await.unwrap();
        let frame: Value = serde_json::from_str(&line).unwrap();
        let body = frame["body"].as_str().unwrap();
        assert_eq!(
            frame["proof"].as_str().unwrap(),
            proof("oxmgr-ipc-v1/request", &cn, &sn, Some(body)),
            "client signed the request correctly"
        );
        assert_eq!(body, r#"{"type":"ping"}"#);
        let response = r#"{"ok":true,"message":"pong"}"#;
        let reply = json!({"body": response, "proof": proof("oxmgr-ipc-v1/response", &cn, &sn, Some(response))});
        conn.get_mut().write_all(format!("{reply}\n").as_bytes()).await.unwrap();
    })
    .await;
    client_for(&addr, RetryPolicy::none()).ping().await.unwrap();
}

#[tokio::test]
async fn squatter_learns_nothing_but_the_hello() {
    let seen = Arc::new(tokio::sync::Mutex::new(String::new()));
    let captured = seen.clone();
    let (addr, _) = serve(move |mut stream| {
        let captured = captured.clone();
        async move {
            let mut buf = vec![0_u8; 4096];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            // Answer like the old unauthenticated protocol.
            let _ = stream
                .write_all(b"{\"ok\":true,\"message\":\"pong\"}\n")
                .await;
            let mut rest = Vec::new();
            let _ = tokio::time::timeout(Duration::from_millis(300), stream.read_to_end(&mut rest))
                .await;
            let mut text = String::from_utf8_lossy(&buf[..n]).into_owned();
            text.push_str(&String::from_utf8_lossy(&rest));
            captured.lock().await.push_str(&text);
        }
    })
    .await;
    let err = client_for(&addr, RetryPolicy::none())
        .stop("SECRET_TARGET")
        .await
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::AuthenticationFailed, "{err}");
    tokio::time::sleep(Duration::from_millis(400)).await;
    let seen = seen.lock().await.clone();
    assert!(seen.contains("oxmgr_ipc"), "{seen}");
    assert!(!seen.contains("SECRET_TARGET"), "request leaked: {seen}");
}

#[tokio::test]
async fn daemon_with_wrong_key_is_rejected() {
    let (addr, count) = serve(|stream| async move {
        let mut conn = BufReader::new(stream);
        let mut line = String::new();
        conn.read_line(&mut line).await.unwrap();
        let reply = json!({"oxmgr_ipc":1,"nonce":"d".repeat(64),"proof":"00".repeat(32)});
        let _ = conn
            .get_mut()
            .write_all(format!("{reply}\n").as_bytes())
            .await;
    })
    .await;
    let err = client_for(&addr, RetryPolicy::default())
        .ping()
        .await
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::AuthenticationFailed);
    assert_eq!(
        count.load(Ordering::SeqCst),
        1,
        "authentication failures are not retried"
    );
}

#[tokio::test]
async fn tampered_response_is_rejected() {
    let (addr, _) = serve(|stream| async move {
        let (mut conn, cn, sn) = handshake(stream).await;
        let mut line = String::new();
        conn.read_line(&mut line).await.unwrap();
        let signed = r#"{"ok":true,"message":"pong"}"#;
        let tampered = r#"{"ok":true,"message":"pwned"}"#;
        let reply = json!({"body": tampered, "proof": proof("oxmgr-ipc-v1/response", &cn, &sn, Some(signed))});
        let _ = conn.get_mut().write_all(format!("{reply}\n").as_bytes()).await;
    })
    .await;
    let err = client_for(&addr, RetryPolicy::default())
        .ping()
        .await
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::AuthenticationFailed, "{err}");
}

#[tokio::test]
async fn oversized_hello_is_a_handshake_failure() {
    let (addr, _) = serve(|mut stream| async move {
        let _ = stream.write_all(&vec![b'x'; 8192]).await;
        let _ = stream.write_all(b"\n").await;
        tokio::time::sleep(Duration::from_millis(500)).await;
    })
    .await;
    let err = client_for(&addr, RetryPolicy::none())
        .ping()
        .await
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::AuthenticationFailed, "{err}");
}

#[tokio::test]
async fn silent_peer_hits_connect_timeout_and_is_retried() {
    let (addr, count) = serve(|stream| async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        drop(stream);
    })
    .await;
    let started = Instant::now();
    let err = client_for(
        &addr,
        RetryPolicy::new(1, Duration::from_millis(10), Duration::from_millis(10)),
    )
    .ping()
    .await
    .unwrap_err();
    assert_eq!(err.code(), ErrorCode::Timeout);
    assert_eq!(
        count.load(Ordering::SeqCst),
        2,
        "handshake timeouts are retried"
    );
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn close_before_hello_is_retried_until_success() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let seen = attempts.clone();
    let (addr, _) = serve(move |stream| {
        let attempt = seen.fetch_add(1, Ordering::SeqCst);
        async move {
            if attempt < 2 {
                drop(stream); // daemon restarting
                return;
            }
            let (mut conn, cn, sn) = handshake(stream).await;
            let mut line = String::new();
            conn.read_line(&mut line).await.unwrap();
            let response = r#"{"ok":true,"message":"ok","processes":[]}"#;
            let reply = json!({"body": response, "proof": proof("oxmgr-ipc-v1/response", &cn, &sn, Some(response))});
            conn.get_mut().write_all(format!("{reply}\n").as_bytes()).await.unwrap();
        }
    })
    .await;
    let list = client_for(
        &addr,
        RetryPolicy::new(3, Duration::from_millis(5), Duration::from_millis(20)),
    )
    .list()
    .await
    .unwrap();
    assert_eq!(list.len(), 0);
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn delivered_request_is_never_resent() {
    let (addr, count) = serve(|stream| async move {
        let (mut conn, _, _) = handshake(stream).await;
        let mut line = String::new();
        conn.read_line(&mut line).await.unwrap();
        // The request arrived; die without answering.
    })
    .await;
    let err = client_for(
        &addr,
        RetryPolicy::new(5, Duration::from_millis(1), Duration::from_millis(1)),
    )
    .delete("api")
    .await
    .unwrap_err();
    assert_eq!(err.code(), ErrorCode::ConnectionClosed, "{err}");
    assert_eq!(
        count.load(Ordering::SeqCst),
        1,
        "a delivered delete must not be repeated"
    );
}

#[tokio::test]
async fn slow_answer_hits_request_timeout_without_retry() {
    let (addr, count) = serve(|stream| async move {
        let (mut conn, _, _) = handshake(stream).await;
        let mut line = String::new();
        conn.read_line(&mut line).await.unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
    })
    .await;
    let err = client_for(&addr, RetryPolicy::default())
        .list()
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            oxmgr_sdk::Error::Timeout {
                operation: "request",
                ..
            }
        ),
        "{err}"
    );
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn daemon_failure_message_is_classified() {
    let (addr, _) = serve(|stream| async move {
        let (mut conn, cn, sn) = handshake(stream).await;
        let mut line = String::new();
        conn.read_line(&mut line).await.unwrap();
        let response = r#"{"ok":false,"message":"invalid process name: 'all' is a reserved name"}"#;
        let reply = json!({"body": response, "proof": proof("oxmgr-ipc-v1/response", &cn, &sn, Some(response))});
        conn.get_mut().write_all(format!("{reply}\n").as_bytes()).await.unwrap();
    })
    .await;
    let err = client_for(&addr, RetryPolicy::none())
        .stop("x")
        .await
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidProcessName);
    assert_eq!(
        err.to_string(),
        "invalid process name: 'all' is a reserved name"
    );
}

#[test]
fn golden_vectors_file_matches_this_implementation() {
    let vectors: Value = serde_json::from_str(include_str!("fixtures/vectors.json")).unwrap();
    let key = hex::decode(vectors["key_hex"].as_str().unwrap()).unwrap();
    let cn = vectors["client_nonce"].as_str().unwrap();
    let sn = vectors["server_nonce"].as_str().unwrap();
    let mac = |parts: &[&str]| {
        let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(&key).unwrap();
        for part in parts {
            mac.update(&(part.len() as u64).to_be_bytes());
            mac.update(part.as_bytes());
        }
        hex::encode(mac.finalize().into_bytes())
    };
    assert_eq!(
        mac(&["oxmgr-ipc-v1/server-hello", cn, sn]),
        vectors["server_hello_proof"].as_str().unwrap()
    );
    assert_eq!(
        mac(&[
            "oxmgr-ipc-v1/request",
            cn,
            sn,
            vectors["request_body"].as_str().unwrap()
        ]),
        vectors["request_proof"].as_str().unwrap()
    );
    assert_eq!(
        mac(&[
            "oxmgr-ipc-v1/response",
            cn,
            sn,
            vectors["response_body"].as_str().unwrap()
        ]),
        vectors["response_proof"].as_str().unwrap()
    );
}
