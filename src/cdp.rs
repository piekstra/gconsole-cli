//! A minimal blocking Chrome DevTools Protocol client: one websocket to the
//! browser target on the loopback debug port, requests matched to replies by
//! id, page commands sent through flattened target sessions (`sessionId`).
//! Events read while waiting for a reply are queued for [`Cdp::event`].

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tungstenite::handshake::HandshakeError;
use tungstenite::{Message, WebSocket};

/// How long one socket read blocks before the deadline is checked again.
const READ_SLICE: Duration = Duration::from_millis(250);
/// Bound on the TCP connect, the HTTP probe and the websocket handshake.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// Events held before the oldest are dropped.
const MAX_QUEUED_EVENTS: usize = 10_000;

/// What a DevTools call can fail with. None of these carry a page value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CdpError {
    /// No reply within the call's deadline.
    Timeout(String),
    /// The socket closed or failed, or the port is not Chrome's.
    Transport(String),
    /// Chrome answered with a protocol error.
    Protocol { code: i64, message: String },
}

impl std::fmt::Display for CdpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CdpError::Timeout(method) => write!(f, "Chrome did not answer {method} in time"),
            CdpError::Transport(e) => write!(f, "the DevTools connection failed: {e}"),
            CdpError::Protocol { code, message } => write!(f, "Chrome refused the call: {message} ({code})"),
        }
    }
}

impl From<CdpError> for pk_cli_core::CliError {
    fn from(e: CdpError) -> Self {
        pk_cli_core::CliError::Upstream(e.to_string())
    }
}

/// The message channel a [`Cdp`] runs over: the browser websocket, or an
/// in-memory fake in tests.
pub trait Transport {
    fn send(&mut self, text: &str) -> Result<(), String>;
    /// The next text message; `Ok(None)` when none arrived within one read
    /// slice.
    fn recv(&mut self) -> Result<Option<String>, String>;
}

/// The browser-target websocket on Chrome's loopback debug port.
pub struct WsTransport {
    socket: WebSocket<TcpStream>,
}

impl WsTransport {
    fn connect(port: u16, path: &str) -> Result<Self, String> {
        let stream = loopback(port)?;
        let url = format!("ws://127.0.0.1:{port}{path}");
        let deadline = Instant::now() + CONNECT_TIMEOUT;
        let mut attempt = tungstenite::client(url.as_str(), stream);
        loop {
            match attempt {
                Ok((socket, _)) => return Ok(WsTransport { socket }),
                Err(HandshakeError::Interrupted(mid)) if Instant::now() < deadline => attempt = mid.handshake(),
                Err(HandshakeError::Interrupted(_)) => return Err("the websocket handshake did not finish".into()),
                Err(HandshakeError::Failure(e)) => return Err(format!("websocket handshake: {e}")),
            }
        }
    }
}

impl Transport for WsTransport {
    fn send(&mut self, text: &str) -> Result<(), String> {
        self.socket.send(Message::text(text)).map_err(|e| e.to_string())
    }

    fn recv(&mut self) -> Result<Option<String>, String> {
        loop {
            match self.socket.read() {
                Ok(Message::Text(text)) => return Ok(Some(text.as_str().to_owned())),
                Ok(Message::Close(_)) => return Err("Chrome closed the connection".into()),
                Ok(_) => continue,
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) =>
                {
                    return Ok(None)
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

impl Drop for WsTransport {
    fn drop(&mut self) {
        let _ = self.socket.close(None);
        let _ = self.socket.flush();
    }
}

fn loopback(port: u16) -> Result<TcpStream, String> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|e| format!("127.0.0.1:{port}: {e}"))?;
    stream
        .set_read_timeout(Some(READ_SLICE))
        .and_then(|()| stream.set_write_timeout(Some(CONNECT_TIMEOUT)))
        .map_err(|e| format!("configuring the socket: {e}"))?;
    Ok(stream)
}

/// `GET /json/version` on the debug port: Chrome's answer, or `None` when
/// nothing answers there.
pub fn version(port: u16) -> Option<Value> {
    let mut stream = loopback(port).ok()?;
    let req = format!("GET /json/version HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).ok()?;
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    while Instant::now() < deadline && buf.len() < 64 * 1024 {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => continue,
            Err(_) => return None,
        }
    }
    let text = String::from_utf8_lossy(&buf);
    let (head, body) = text.split_once("\r\n\r\n")?;
    if !head.starts_with("HTTP/1.1 200") && !head.starts_with("HTTP/1.0 200") {
        return None;
    }
    serde_json::from_str(body.trim()).ok()
}

/// The browser websocket's path from a `/json/version` answer, accepted only
/// when it is on this loopback port.
pub fn browser_path(version: &Value, port: u16) -> Result<String, CdpError> {
    let url = version
        .get("webSocketDebuggerUrl")
        .and_then(Value::as_str)
        .ok_or_else(|| CdpError::Transport("the debug port gave no websocket address".into()))?;
    let prefix = format!("ws://127.0.0.1:{port}/devtools/browser/");
    match url.strip_prefix(&format!("ws://127.0.0.1:{port}")) {
        Some(path) if url.starts_with(&prefix) => Ok(path.to_string()),
        _ => Err(CdpError::Transport(format!(
            "the debug port's websocket is not on 127.0.0.1:{port}"
        ))),
    }
}

/// A DevTools client over one [`Transport`].
pub struct Cdp<T: Transport = WsTransport> {
    transport: T,
    next_id: u64,
    events: VecDeque<Value>,
}

impl Cdp<WsTransport> {
    /// Connect to the browser target of the Chrome on `port`.
    pub fn connect(port: u16) -> Result<Self, CdpError> {
        let v = version(port).ok_or_else(|| CdpError::Transport(format!("nothing answers on 127.0.0.1:{port}")))?;
        let path = browser_path(&v, port)?;
        Ok(Cdp::new(
            WsTransport::connect(port, &path).map_err(CdpError::Transport)?,
        ))
    }
}

impl<T: Transport> Cdp<T> {
    pub fn new(transport: T) -> Self {
        Cdp {
            transport,
            next_id: 0,
            events: VecDeque::new(),
        }
    }

    /// Send `method` (to `session`'s target, or the browser) and wait up to
    /// `timeout` for its reply's `result`.
    pub fn call(
        &mut self,
        session: Option<&str>,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CdpError> {
        self.next_id += 1;
        let id = self.next_id;
        let mut msg = json!({ "id": id, "method": method, "params": params });
        if let Some(s) = session {
            msg["sessionId"] = Value::String(s.to_string());
        }
        self.transport.send(&msg.to_string()).map_err(CdpError::Transport)?;
        let deadline = Instant::now() + timeout;
        loop {
            if Instant::now() >= deadline {
                return Err(CdpError::Timeout(method.to_string()));
            }
            let Some(text) = self.transport.recv().map_err(CdpError::Transport)? else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            if v.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(err) = v.get("error") {
                    return Err(CdpError::Protocol {
                        code: err.get("code").and_then(Value::as_i64).unwrap_or(0),
                        message: err.get("message").and_then(Value::as_str).unwrap_or("").to_string(),
                    });
                }
                return Ok(v.get("result").cloned().unwrap_or(Value::Null));
            }
            if v.get("method").is_some() {
                self.queue(v);
            }
        }
    }

    /// The next event, queued or read, or `None` once `deadline` passes.
    pub fn event(&mut self, deadline: Instant) -> Result<Option<Value>, CdpError> {
        if let Some(e) = self.events.pop_front() {
            return Ok(Some(e));
        }
        while Instant::now() < deadline {
            let Some(text) = self.transport.recv().map_err(CdpError::Transport)? else {
                continue;
            };
            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                if v.get("method").is_some() {
                    return Ok(Some(v));
                }
            }
        }
        Ok(None)
    }

    fn queue(&mut self, event: Value) {
        if self.events.len() >= MAX_QUEUED_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }
}

#[cfg(test)]
pub(crate) mod fake {
    //! A scripted browser: answers each call from a closure and can push
    //! events, for unit tests of the page and console layers.

    use super::*;
    use std::collections::VecDeque;

    type Answer = Box<dyn FnMut(&Value) -> Vec<Value>>;

    pub struct FakeBrowser {
        pub sent: Vec<Value>,
        pending: VecDeque<String>,
        answer: Answer,
    }

    impl FakeBrowser {
        /// `answer` gets each sent message and returns the messages Chrome
        /// would send back (the reply, events).
        pub fn new(answer: impl FnMut(&Value) -> Vec<Value> + 'static) -> Self {
            FakeBrowser {
                sent: Vec::new(),
                pending: VecDeque::new(),
                answer: Box::new(answer),
            }
        }
    }

    impl Transport for FakeBrowser {
        fn send(&mut self, text: &str) -> Result<(), String> {
            let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
            for out in (self.answer)(&v) {
                self.pending.push_back(out.to_string());
            }
            self.sent.push(v);
            Ok(())
        }

        fn recv(&mut self) -> Result<Option<String>, String> {
            Ok(self.pending.pop_front())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::FakeBrowser;
    use super::*;

    #[test]
    fn call_matches_reply_and_queues_events() {
        let fake = FakeBrowser::new(|m| {
            let id = m["id"].clone();
            vec![
                json!({"method": "Page.loadEventFired", "params": {}}),
                json!({"id": id, "result": {"ok": true}}),
            ]
        });
        let mut cdp = Cdp::new(fake);
        let r = cdp
            .call(None, "Page.enable", json!({}), Duration::from_secs(1))
            .unwrap();
        assert_eq!(r, json!({"ok": true}));
        let e = cdp.event(Instant::now() + Duration::from_millis(10)).unwrap().unwrap();
        assert_eq!(e["method"], "Page.loadEventFired");
    }

    #[test]
    fn protocol_error_is_returned() {
        let fake =
            FakeBrowser::new(|m| vec![json!({"id": m["id"], "error": {"code": -32000, "message": "No target"}})]);
        let mut cdp = Cdp::new(fake);
        let e = cdp
            .call(Some("S"), "Target.closeTarget", json!({}), Duration::from_secs(1))
            .unwrap_err();
        assert_eq!(
            e,
            CdpError::Protocol {
                code: -32000,
                message: "No target".into()
            }
        );
    }

    #[test]
    fn session_id_is_sent() {
        let fake = FakeBrowser::new(|m| vec![json!({"id": m["id"], "result": {}})]);
        let mut cdp = Cdp::new(fake);
        cdp.call(Some("SESSION"), "Runtime.enable", json!({}), Duration::from_secs(1))
            .unwrap();
        assert_eq!(cdp.transport.sent[0]["sessionId"], "SESSION");
    }

    #[test]
    fn timeout_without_reply() {
        let fake = FakeBrowser::new(|_| vec![]);
        let mut cdp = Cdp::new(fake);
        let e = cdp.call(None, "X.y", json!({}), Duration::from_millis(20)).unwrap_err();
        assert_eq!(e, CdpError::Timeout("X.y".into()));
    }

    #[test]
    fn browser_path_only_on_loopback_port() {
        let ok = json!({"webSocketDebuggerUrl": "ws://127.0.0.1:9478/devtools/browser/abc"});
        assert_eq!(browser_path(&ok, 9478).unwrap(), "/devtools/browser/abc");
        let other_port = json!({"webSocketDebuggerUrl": "ws://127.0.0.1:9999/devtools/browser/abc"});
        assert!(browser_path(&other_port, 9478).is_err());
        let other_host = json!({"webSocketDebuggerUrl": "ws://example.com:9478/devtools/browser/abc"});
        assert!(browser_path(&other_host, 9478).is_err());
        let page = json!({"webSocketDebuggerUrl": "ws://127.0.0.1:9478/devtools/page/abc"});
        assert!(browser_path(&page, 9478).is_err());
    }
}
