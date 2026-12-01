mod support;
use std::sync::atomic::Ordering;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn target_and_http_proxy_work_together() {
    let (tport, hits) = support::target_server("xin chào").await;
    let (pport, seen) = support::http_proxy("u", "p@ss").await;
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", pport)).await.unwrap();
    let auth = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, "u:p@ss");
    s.write_all(format!("GET http://127.0.0.1:{tport}/x HTTP/1.1\r\nHost: 127.0.0.1\r\nProxy-Authorization: Basic {auth}\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    assert!(out.starts_with("HTTP/1.1 200") && out.ends_with("xin chào"), "{out}");
    assert_eq!((hits.load(Ordering::SeqCst), seen.load(Ordering::SeqCst)), (1, 1));
}
