#![allow(dead_code)]
use base64::Engine;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn listen() -> (TcpListener, u16) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    (l, port)
}

/// Đọc tới hết phần đầu HTTP (\r\n\r\n). Trả phần đầu dạng chuỗi và phần thừa đã đọc lố.
pub async fn read_head(s: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = s.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = buf.split_off(i + 4);
            return Some((String::from_utf8_lossy(&buf).into_owned(), rest));
        }
        if buf.len() > 64 * 1024 {
            return None;
        }
    }
}

pub async fn target_server(body: &'static str) -> (u16, Arc<AtomicUsize>) {
    let (l, port) = listen().await;
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else { return };
            let h = h.clone();
            tokio::spawn(async move {
                if read_head(&mut s).await.is_some() {
                    h.fetch_add(1, Ordering::SeqCst);
                    let resp = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
                    let _ = s.write_all(resp.as_bytes()).await;
                }
            });
        }
    });
    (port, hits)
}

/// Như `target_server` nhưng ghi lại phần đầu của mỗi request.
pub async fn recording_target(body: &'static str) -> (u16, Arc<Mutex<Vec<String>>>) {
    let (l, port) = listen().await;
    let heads = Arc::new(Mutex::new(Vec::new()));
    let h = heads.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else { return };
            let h = h.clone();
            tokio::spawn(async move {
                if let Some((head, _)) = read_head(&mut s).await {
                    h.lock().unwrap().push(head);
                    let resp = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
                    let _ = s.write_all(resp.as_bytes()).await;
                }
            });
        }
    });
    (port, heads)
}

/// Nghe và nhận kết nối nhưng không bao giờ trả lời.
pub async fn blackhole() -> u16 {
    let (l, port) = listen().await;
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = l.accept().await {
            held.push(s);
        }
    });
    port
}

pub async fn http_proxy(user: &'static str, pass: &'static str) -> (u16, Arc<AtomicUsize>) {
    let (l, port) = listen().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let seen2 = seen.clone();
    let want = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}")));
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = l.accept().await else { return };
            let want = want.clone();
            let seen = seen2.clone();
            tokio::spawn(async move {
                let Some((head, rest)) = read_head(&mut c).await else { return };
                seen.fetch_add(1, Ordering::SeqCst);
                let authed = head.lines().any(|l| l.to_ascii_lowercase().starts_with("proxy-authorization:") && l[20..].trim() == want);
                if !authed {
                    let _ = c.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                    return;
                }
                let first = head.lines().next().unwrap_or("").to_string();
                let mut it = first.split(' ');
                let (method, target) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
                if method == "CONNECT" {
                    let Ok(mut up) = TcpStream::connect(target).await else {
                        let _ = c.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n").await;
                        return;
                    };
                    let _ = c.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await;
                    let _ = up.write_all(&rest).await;
                    let _ = tokio::io::copy_bidirectional(&mut c, &mut up).await;
                } else {
                    let url = url::Url::parse(target).unwrap();
                    let addr = format!("{}:{}", url.host_str().unwrap(), url.port_or_known_default().unwrap());
                    let Ok(mut up) = TcpStream::connect(addr).await else {
                        let _ = c.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n").await;
                        return;
                    };
                    let path = match url.query() {
                        Some(q) => format!("{}?{}", url.path(), q),
                        None => url.path().to_string(),
                    };
                    let mut out = format!("{method} {path} HTTP/1.1\r\n");
                    for l in head.lines().skip(1).filter(|l| !l.is_empty() && !l.to_ascii_lowercase().starts_with("proxy-")) {
                        out.push_str(l);
                        out.push_str("\r\n");
                    }
                    out.push_str("\r\n");
                    let _ = up.write_all(out.as_bytes()).await;
                    let _ = up.write_all(&rest).await;
                    let _ = tokio::io::copy_bidirectional(&mut c, &mut up).await;
                }
            });
        }
    });
    (port, seen)
}

pub async fn socks5_recorder() -> (u16, Arc<Mutex<Vec<(u8, String)>>>) {
    let (l, port) = listen().await;
    let reqs = Arc::new(Mutex::new(Vec::new()));
    let r2 = reqs.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else { return };
            let reqs = r2.clone();
            tokio::spawn(async move {
                let mut g = [0u8; 2];
                if s.read_exact(&mut g).await.is_err() { return; }
                let mut m = vec![0u8; g[1] as usize];
                if s.read_exact(&mut m).await.is_err() { return; }
                let _ = s.write_all(&[5, 0]).await;
                let mut h = [0u8; 4];
                if s.read_exact(&mut h).await.is_err() { return; }
                let host = match h[3] {
                    3 => { let mut n = [0u8; 1]; s.read_exact(&mut n).await.ok(); let mut d = vec![0u8; n[0] as usize]; s.read_exact(&mut d).await.ok(); String::from_utf8_lossy(&d).into_owned() }
                    1 => { let mut a = [0u8; 4]; s.read_exact(&mut a).await.ok(); a.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(".") }
                    _ => "ipv6".into(),
                };
                let mut p = [0u8; 2];
                s.read_exact(&mut p).await.ok();
                reqs.lock().unwrap().push((h[3], host));
                let _ = s.write_all(&[5, 1, 0, 1, 0, 0, 0, 0, 0, 0]).await;
            });
        }
    });
    (port, reqs)
}

pub async fn socks5_proxy(user: &'static str, pass: &'static str) -> u16 {
    let (l, port) = listen().await;
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else { return };
            tokio::spawn(async move {
                let mut g = [0u8; 2];
                if s.read_exact(&mut g).await.is_err() { return; }
                let mut m = vec![0u8; g[1] as usize];
                if s.read_exact(&mut m).await.is_err() { return; }
                if !m.contains(&2) { let _ = s.write_all(&[5, 0xff]).await; return; }
                let _ = s.write_all(&[5, 2]).await;
                let mut v = [0u8; 2];
                if s.read_exact(&mut v).await.is_err() { return; }
                let mut u = vec![0u8; v[1] as usize];
                s.read_exact(&mut u).await.ok();
                let mut pl = [0u8; 1];
                s.read_exact(&mut pl).await.ok();
                let mut p = vec![0u8; pl[0] as usize];
                s.read_exact(&mut p).await.ok();
                if u != user.as_bytes() || p != pass.as_bytes() { let _ = s.write_all(&[1, 1]).await; return; }
                let _ = s.write_all(&[1, 0]).await;
                let mut h = [0u8; 4];
                if s.read_exact(&mut h).await.is_err() { return; }
                let host = match h[3] {
                    3 => { let mut n = [0u8; 1]; s.read_exact(&mut n).await.ok(); let mut d = vec![0u8; n[0] as usize]; s.read_exact(&mut d).await.ok(); String::from_utf8_lossy(&d).into_owned() }
                    1 => { let mut a = [0u8; 4]; s.read_exact(&mut a).await.ok(); a.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(".") }
                    _ => return,
                };
                let mut pp = [0u8; 2];
                s.read_exact(&mut pp).await.ok();
                let target = format!("{}:{}", if host == "localhost" { "127.0.0.1".to_string() } else { host }, u16::from_be_bytes(pp));
                match TcpStream::connect(target).await {
                    Ok(mut up) => {
                        let _ = s.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).await;
                        let _ = tokio::io::copy_bidirectional(&mut s, &mut up).await;
                    }
                    Err(_) => { let _ = s.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await; }
                }
            });
        }
    });
    port
}

pub async fn closed_port() -> u16 {
    let (l, port) = listen().await;
    drop(l);
    port
}
