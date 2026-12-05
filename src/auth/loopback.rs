//! Loopback redirect listener: binds `127.0.0.1:0` for an ephemeral port (plan §4.1).
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

pub struct LoopbackServer {
    listener: TcpListener,
}

impl LoopbackServer {
    pub fn bind() -> std::io::Result<Self> {
        Ok(Self { listener: TcpListener::bind("127.0.0.1:0")? })
    }

    pub fn port(&self) -> u16 {
        self.listener.local_addr().expect("listener address").port()
    }

    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}/callback", self.port())
    }

    /// Waits for the single redirect request and returns `(code, state)`.
    pub fn wait_for_code(&self, timeout: Duration) -> std::io::Result<(String, Option<String>)> {
        let deadline = Instant::now() + timeout;
        let mut stream = accept_before(&self.listener, deadline)?;
        let head = read_head(&mut stream, deadline)?;
        let (path, query) = split_target(&head);
        if !path.starts_with("/callback") {
            return Err(std::io::Error::other(format!("unexpected redirect path: {path}")));
        }
        let params = parse_query(query);
        let code = params
            .iter()
            .find(|(k, _)| k == "code")
            .map(|(_, v)| v.clone())
            .filter(|c| !c.is_empty());
        let state = params.into_iter().find(|(k, _)| k == "state").map(|(_, v)| v);
        let code = code.ok_or_else(|| {
            std::io::Error::other("redirect carried no authorization code (user denied?)")
        })?;
        let _ = stream.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: 65\r\nConnection: close\r\n\r\n<!doctype html><p>Sign-in complete - you may close this tab.</p>",
        );
        let _ = stream.flush();
        Ok((code, state))
    }
}

fn accept_before(listener: &TcpListener, deadline: Instant) -> std::io::Result<TcpStream> {
    listener.set_nonblocking(true)?;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                listener.set_nonblocking(false)?;
                return Ok(stream);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    listener.set_nonblocking(false)?;
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "timed out waiting for OAuth redirect",
                    ));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                listener.set_nonblocking(false)?;
                return Err(e);
            }
        }
    }
}

fn read_head(stream: &mut TcpStream, deadline: Instant) -> std::io::Result<String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        if Instant::now() >= deadline {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "timed out reading OAuth redirect",
            ));
        }
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Err(std::io::Error::other("empty OAuth redirect request"));
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            return Ok(String::from_utf8_lossy(&buf[..pos]).into_owned());
        }
        if buf.len() > 16 * 1024 {
            return Err(std::io::Error::other("OAuth redirect request too large"));
        }
    }
}

fn split_target(head: &str) -> (&str, &str) {
    let target = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("");
    match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    }
}

fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|s| !s.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() + 1 => match s.get(i + 1..i + 3) {
                Some(hex) if hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
                    out.push(u8::from_str_radix(hex, 16).unwrap_or(b'?'));
                    i += 3;
                }
                _ => {
                    out.push(b'%');
                    i += 1;
                }
            },
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_decodes_callback_query() {
        assert_eq!(
            parse_query("code=4%2Fabc&state=x%2By&scope=a+b"),
            vec![
                ("code".to_string(), "4/abc".to_string()),
                ("state".to_string(), "x+y".to_string()),
                ("scope".to_string(), "a b".to_string()),
            ]
        );
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
    }

    #[test]
    fn splits_request_target() {
        let head = "GET /callback?code=abc&state=s HTTP/1.1\r\nHost: 127.0.0.1\r\n";
        assert_eq!(split_target(head), ("/callback", "code=abc&state=s"));
    }
}
