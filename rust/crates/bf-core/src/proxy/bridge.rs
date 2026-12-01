use super::Upstream;
use crate::types::ProxyProtocol;
use base64::Engine;
use std::io;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

const MAX_HEAD: usize = 64 * 1024;

enum TunnelError {
    Auth,
    Other,
}

/// Cầu nối cục bộ: nhân trình duyệt dùng http://127.0.0.1:port không mật khẩu; cầu đi qua proxy thật (có mật khẩu).
pub struct ProxyBridge {
    port: u16,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

impl ProxyBridge {
    pub async fn open(up: Upstream) -> io::Result<ProxyBridge> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let (stop, mut stopped) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let mut conns = JoinSet::new();
            loop {
                tokio::select! {
                    _ = &mut stopped => break,
                    accepted = listener.accept() => {
                        if let Ok((client, _)) = accepted {
                            let up = up.clone();
                            conns.spawn(async move { let _ = handle(client, up).await; });
                        }
                    }
                }
            }
            conns.abort_all();
        });
        Ok(ProxyBridge { port, stop, task })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub async fn close(self) {
        let _ = self.stop.send(());
        let _ = self.task.await;
    }
}

pub async fn assert_reachable(host: &str, port: u16, timeout: Duration) -> io::Result<()> {
    match tokio::time::timeout(timeout, TcpStream::connect((host, port))).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(io::Error::new(io::ErrorKind::TimedOut, format!("Hết thời gian kết nối {host}:{port}"))),
    }
}

async fn read_head(s: &mut TcpStream) -> io::Result<Option<(Vec<u8>, Vec<u8>)>> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    loop {
        let n = s.read(&mut tmp).await?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = buf.split_off(i + 4);
            return Ok(Some((buf, rest)));
        }
        if buf.len() > MAX_HEAD {
            return Ok(None);
        }
    }
}

async fn reply(c: &mut TcpStream, status: &str) {
    let _ = c.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await;
}

fn basic(up: &Upstream) -> Option<String> {
    up.username.as_ref().map(|u| {
        let raw = format!("{}:{}", u, up.password.as_deref().unwrap_or(""));
        format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(raw))
    })
}

/// Mở đường hầm tới host:port qua upstream. Với SOCKS5, tên miền được gửi nguyên cho proxy (không tra DNS ở máy).
async fn tunnel(up: &Upstream, host: &str, port: u16) -> Result<TcpStream, TunnelError> {
    match up.protocol {
        ProxyProtocol::Socks5 => {
            let proxy = (up.host.as_str(), up.port);
            let r = match (&up.username, &up.password) {
                (Some(u), p) => tokio_socks::tcp::Socks5Stream::connect_with_password(proxy, (host, port), u, p.as_deref().unwrap_or("")).await,
                (None, _) => tokio_socks::tcp::Socks5Stream::connect(proxy, (host, port)).await,
            };
            match r {
                Ok(s) => Ok(s.into_inner()),
                Err(tokio_socks::Error::PasswordAuthFailure(_)) => Err(TunnelError::Auth),
                Err(_) => Err(TunnelError::Other),
            }
        }
        ProxyProtocol::Http => {
            let mut s = TcpStream::connect((up.host.as_str(), up.port)).await.map_err(|_| TunnelError::Other)?;
            let mut req = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n");
            if let Some(a) = basic(up) {
                req.push_str(&format!("Proxy-Authorization: {a}\r\n"));
            }
            req.push_str("\r\n");
            s.write_all(req.as_bytes()).await.map_err(|_| TunnelError::Other)?;
            let (head, _rest) = read_head(&mut s).await.map_err(|_| TunnelError::Other)?.ok_or(TunnelError::Other)?;
            let line = String::from_utf8_lossy(&head);
            let code = line.split(' ').nth(1).unwrap_or("");
            match code {
                "200" => Ok(s),
                "407" => Err(TunnelError::Auth),
                _ => Err(TunnelError::Other),
            }
        }
    }
}

/// Bỏ header của proxy và Connection; trả các header còn lại (mỗi dòng kết thúc \r\n).
fn forward_headers(req: &httparse::Request) -> String {
    let mut out = String::new();
    for h in req.headers.iter() {
        let n = h.name.to_ascii_lowercase();
        if n == "proxy-authorization" || n == "proxy-connection" || n == "connection" {
            continue;
        }
        out.push_str(h.name);
        out.push_str(": ");
        out.push_str(&String::from_utf8_lossy(h.value));
        out.push_str("\r\n");
    }
    out
}

async fn handle(mut client: TcpStream, up: Upstream) -> io::Result<()> {
    let Some((head, rest)) = read_head(&mut client).await? else {
        reply(&mut client, "400 Bad Request").await;
        return Ok(());
    };
    let mut headers = [httparse::EMPTY_HEADER; 128];
    let mut req = httparse::Request::new(&mut headers);
    if !matches!(req.parse(&head), Ok(httparse::Status::Complete(_))) {
        reply(&mut client, "400 Bad Request").await;
        return Ok(());
    }
    let method = req.method.unwrap_or("").to_string();
    let target = req.path.unwrap_or("").to_string();

    if method == "CONNECT" {
        let Some((host, port)) = target.rsplit_once(':').and_then(|(h, p)| p.parse::<u16>().ok().map(|p| (h.trim_matches(|c| c == '[' || c == ']').to_string(), p))) else {
            reply(&mut client, "400 Bad Request").await;
            return Ok(());
        };
        match tunnel(&up, &host, port).await {
            Ok(mut upstream) => {
                client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await?;
                upstream.write_all(&rest).await?;
                let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
            }
            Err(TunnelError::Auth) => reply(&mut client, "407 Proxy Authentication Required").await,
            Err(TunnelError::Other) => reply(&mut client, "502 Bad Gateway").await,
        }
        return Ok(());
    }

    let Ok(url) = url::Url::parse(&target) else {
        reply(&mut client, "400 Bad Request").await;
        return Ok(());
    };
    if url.scheme() != "http" || url.host_str().is_none() {
        reply(&mut client, "400 Bad Request").await;
        return Ok(());
    }
    let host = url.host_str().unwrap_or("").trim_matches(|c| c == '[' || c == ']').to_string();
    let port = url.port_or_known_default().unwrap_or(80);
    let hdrs = forward_headers(&req);
    let (mut upstream, line) = match up.protocol {
        ProxyProtocol::Http => {
            let Ok(s) = TcpStream::connect((up.host.as_str(), up.port)).await else {
                reply(&mut client, "502 Bad Gateway").await;
                return Ok(());
            };
            let mut line = format!("{method} {target} HTTP/1.1\r\n");
            if let Some(a) = basic(&up) {
                line.push_str(&format!("Proxy-Authorization: {a}\r\n"));
            }
            (s, line)
        }
        ProxyProtocol::Socks5 => match tunnel(&up, &host, port).await {
            Ok(s) => {
                let path = match url.query() {
                    Some(q) => format!("{}?{}", url.path(), q),
                    None => url.path().to_string(),
                };
                (s, format!("{method} {path} HTTP/1.1\r\n"))
            }
            Err(TunnelError::Auth) => {
                reply(&mut client, "407 Proxy Authentication Required").await;
                return Ok(());
            }
            Err(TunnelError::Other) => {
                reply(&mut client, "502 Bad Gateway").await;
                return Ok(());
            }
        },
    };
    let out = format!("{line}{hdrs}Connection: close\r\n\r\n");
    upstream.write_all(out.as_bytes()).await?;
    upstream.write_all(&rest).await?;
    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
    Ok(())
}
