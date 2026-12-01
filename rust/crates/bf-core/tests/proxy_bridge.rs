mod support;
use bf_core::proxy::bridge::{assert_reachable, ProxyBridge};
use bf_core::proxy::Upstream;
use bf_core::types::ProxyProtocol;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn up(protocol: ProxyProtocol, port: u16, user: Option<&str>, pass: Option<&str>) -> Upstream {
    Upstream { protocol, host: "127.0.0.1".into(), port, username: user.map(Into::into), password: pass.map(Into::into) }
}

async fn get_via(bridge_port: u16, url: &str) -> String {
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", bridge_port)).await.unwrap();
    s.write_all(format!("GET {url} HTTP/1.1\r\nHost: x\r\nProxy-Connection: keep-alive\r\n\r\n").as_bytes()).await.unwrap();
    let mut out = String::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_string(&mut out)).await;
    out
}

async fn connect_via(bridge_port: u16, authority: &str) -> String {
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", bridge_port)).await.unwrap();
    s.write_all(format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n").as_bytes()).await.unwrap();
    let mut buf = vec![0u8; 256];
    let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf)).await.ok().and_then(|r| r.ok()).unwrap_or(0);
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

#[tokio::test]
async fn http_upstream_with_auth_browser_needs_no_password() {
    let (tport, hits) = support::target_server("hello").await;
    let (pport, seen) = support::http_proxy("user", "p@ss").await;
    let b = ProxyBridge::open(up(ProxyProtocol::Http, pport, Some("user"), Some("p@ss"))).await.unwrap();
    assert_eq!(b.url(), format!("http://127.0.0.1:{}", b.port()));
    let out = get_via(b.port(), &format!("http://127.0.0.1:{tport}/")).await;
    assert!(out.starts_with("HTTP/1.1 200") && out.ends_with("hello"), "{out}");
    assert_eq!((hits.load(Ordering::SeqCst), seen.load(Ordering::SeqCst)), (1, 1));
    b.close().await;
}

#[tokio::test]
async fn connect_tunnel_through_http_upstream() {
    let (tport, hits) = support::target_server("qua-hầm").await;
    let (pport, _) = support::http_proxy("user", "p@ss").await;
    let b = ProxyBridge::open(up(ProxyProtocol::Http, pport, Some("user"), Some("p@ss"))).await.unwrap();
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", b.port())).await.unwrap();
    s.write_all(format!("CONNECT 127.0.0.1:{tport} HTTP/1.1\r\n\r\n").as_bytes()).await.unwrap();
    let mut head = vec![0u8; 39];
    s.read_exact(&mut head).await.unwrap();
    assert_eq!(&head[..], b"HTTP/1.1 200 Connection Established\r\n\r\n");
    s.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await.unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    assert!(out.ends_with("qua-hầm"));
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    b.close().await;
}

#[tokio::test]
async fn wrong_password_gives_407_and_dead_upstream_gives_5xx_never_direct() {
    let (tport, hits) = support::target_server("x").await;
    let (pport, _) = support::http_proxy("user", "p@ss").await;
    let bad = ProxyBridge::open(up(ProxyProtocol::Http, pport, Some("user"), Some("sai"))).await.unwrap();
    assert!(get_via(bad.port(), &format!("http://127.0.0.1:{tport}/")).await.starts_with("HTTP/1.1 407"));
    assert!(connect_via(bad.port(), &format!("127.0.0.1:{tport}")).await.starts_with("HTTP/1.1 407"));
    bad.close().await;
    let dead = ProxyBridge::open(up(ProxyProtocol::Http, support::closed_port().await, None, None)).await.unwrap();
    assert!(get_via(dead.port(), &format!("http://127.0.0.1:{tport}/")).await.starts_with("HTTP/1.1 502"));
    assert!(connect_via(dead.port(), &format!("127.0.0.1:{tport}")).await.starts_with("HTTP/1.1 502"));
    let dead_socks = ProxyBridge::open(up(ProxyProtocol::Socks5, support::closed_port().await, None, None)).await.unwrap();
    assert!(get_via(dead_socks.port(), &format!("http://127.0.0.1:{tport}/")).await.starts_with("HTTP/1.1 502"));
    assert_eq!(hits.load(Ordering::SeqCst), 0, "không bao giờ đi thẳng tới đích");
    dead.close().await;
    dead_socks.close().await;
}

#[tokio::test]
async fn socks5_sends_hostname_not_local_dns_for_http_and_connect() {
    for https in [false, true] {
        let (sport, reqs) = support::socks5_recorder().await;
        let b = ProxyBridge::open(up(ProxyProtocol::Socks5, sport, None, None)).await.unwrap();
        if https {
            connect_via(b.port(), "khong-duoc-tra-dns.invalid:443").await;
        } else {
            get_via(b.port(), "http://khong-duoc-tra-dns.invalid/").await;
        }
        assert_eq!(reqs.lock().unwrap().clone(), vec![(3u8, "khong-duoc-tra-dns.invalid".to_string())], "https={https}");
        b.close().await;
    }
}

#[tokio::test]
async fn socks5_with_password_reaches_target() {
    let (tport, hits) = support::target_server("socks-ok").await;
    let sport = support::socks5_proxy("u", "p:1").await;
    let b = ProxyBridge::open(up(ProxyProtocol::Socks5, sport, Some("u"), Some("p:1"))).await.unwrap();
    let out = get_via(b.port(), &format!("http://localhost:{tport}/a?b=1")).await;
    assert!(out.starts_with("HTTP/1.1 200") && out.ends_with("socks-ok"), "{out}");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    let bad = ProxyBridge::open(up(ProxyProtocol::Socks5, sport, Some("u"), Some("sai"))).await.unwrap();
    assert!(get_via(bad.port(), &format!("http://localhost:{tport}/")).await.starts_with("HTTP/1.1 407"));
    b.close().await;
    bad.close().await;
}

#[tokio::test]
async fn assert_reachable_open_and_closed() {
    let (tport, _) = support::target_server("x").await;
    assert!(assert_reachable("127.0.0.1", tport, Duration::from_secs(2)).await.is_ok());
    assert!(assert_reachable("127.0.0.1", support::closed_port().await, Duration::from_secs(1)).await.is_err());
}
