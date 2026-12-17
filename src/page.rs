//! One tab in the profile's Chrome, driven over a flattened DevTools
//! session: open, navigate, evaluate, close.

use std::time::{Duration, Instant};

use pk_cli_core::CliError;
use serde_json::{json, Value};

use crate::cdp::{Cdp, Transport, WsTransport};

/// A call's own timeout, for the quick ones.
const CALL: Duration = Duration::from_secs(10);

/// A tab this process opened, closed again on drop.
pub struct Tab<T: Transport = WsTransport> {
    pub cdp: Cdp<T>,
    target: String,
    session: String,
    closed: bool,
}

impl Tab<WsTransport> {
    /// Open a new background tab in the Chrome on `port`.
    pub fn open(port: u16) -> Result<Self, CliError> {
        Tab::open_on(Cdp::connect(port)?, true)
    }

    /// Open a new tab in front, for the owner to use.
    pub fn open_visible(port: u16) -> Result<Self, CliError> {
        Tab::open_on(Cdp::connect(port)?, false)
    }
}

impl<T: Transport> Tab<T> {
    pub fn open_on(mut cdp: Cdp<T>, background: bool) -> Result<Self, CliError> {
        let created = cdp.call(
            None,
            "Target.createTarget",
            json!({"url": "about:blank", "background": background}),
            CALL,
        )?;
        let target = created["targetId"]
            .as_str()
            .ok_or_else(|| CliError::Upstream("Chrome opened no tab".into()))?
            .to_string();
        let attached = cdp.call(
            None,
            "Target.attachToTarget",
            json!({"targetId": target, "flatten": true}),
            CALL,
        )?;
        let session = attached["sessionId"]
            .as_str()
            .ok_or_else(|| CliError::Upstream("Chrome gave no session for the tab".into()))?
            .to_string();
        let mut tab = Tab {
            cdp,
            target,
            session,
            closed: false,
        };
        tab.call("Page.enable", json!({}))?;
        Ok(tab)
    }

    /// A call to this tab.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, CliError> {
        Ok(self.cdp.call(Some(&self.session), method, params, CALL)?)
    }

    /// A call to this tab with its own timeout.
    pub fn call_within(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, CliError> {
        Ok(self.cdp.call(Some(&self.session), method, params, timeout)?)
    }

    pub fn target_id(&self) -> &str {
        &self.target
    }

    pub fn session(&self) -> &str {
        &self.session
    }

    /// Go to `url` and wait for the page's load event, both within `timeout`.
    /// Chrome answers `Page.navigate` only once the navigation commits, which
    /// on a cold start (a new Chrome, sign-in redirects) can take longer than
    /// a quick call's 10 s; so the answer shares the page's own deadline.
    pub fn navigate(&mut self, url: &str, timeout: Duration) -> Result<(), CliError> {
        let deadline = Instant::now() + timeout;
        let r = self.call_within("Page.navigate", json!({"url": url}), timeout)?;
        if let Some(err) = r.get("errorText").and_then(Value::as_str) {
            return Err(CliError::Upstream(format!("Chrome could not open the page: {err}")));
        }
        while let Some(e) = self.cdp.event(deadline)? {
            if e.get("sessionId").and_then(Value::as_str) == Some(self.session.as_str())
                && e["method"] == "Page.loadEventFired"
            {
                return Ok(());
            }
        }
        Err(CliError::Upstream(format!(
            "the page did not finish loading within {}s",
            timeout.as_secs()
        )))
    }

    /// Evaluate `expression` in the page, awaiting a promise, and return its
    /// JSON value. A thrown error is an upstream error naming the exception.
    pub fn eval(&mut self, expression: &str, timeout: Duration) -> Result<Value, CliError> {
        let r = self.call_within(
            "Runtime.evaluate",
            json!({
                "expression": expression,
                "awaitPromise": true,
                "returnByValue": true,
                "userGesture": false,
            }),
            timeout + Duration::from_secs(2),
        )?;
        if let Some(ex) = r.get("exceptionDetails") {
            let text = ex
                .pointer("/exception/description")
                .and_then(Value::as_str)
                .or_else(|| ex.get("text").and_then(Value::as_str))
                .unwrap_or("an exception");
            let first = text.lines().next().unwrap_or(text);
            return Err(CliError::Upstream(format!("the page script failed: {first}")));
        }
        Ok(r.pointer("/result/value").cloned().unwrap_or(Value::Null))
    }

    /// The tab's address as the browser reports it, without running anything
    /// in the page (so nothing runs on Google's sign-in page). `None` once
    /// the tab is gone.
    pub fn address(&mut self) -> Result<Option<String>, CliError> {
        let target = self.target.clone();
        match self
            .cdp
            .call(None, "Target.getTargetInfo", json!({"targetId": target}), CALL)
        {
            Ok(r) => Ok(r.pointer("/targetInfo/url").and_then(Value::as_str).map(str::to_string)),
            Err(crate::cdp::CdpError::Protocol { .. }) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Close every other tab still on `about:blank` (the one Chrome opens at
    /// start), so the owner sees only this one.
    pub fn close_blank_others(&mut self) -> Result<(), CliError> {
        let targets = self.cdp.call(None, "Target.getTargets", json!({}), CALL)?;
        let blank: Vec<String> = targets["targetInfos"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["type"] == "page" && t["url"] == "about:blank" && t["targetId"] != self.target.as_str())
            .filter_map(|t| t["targetId"].as_str().map(str::to_string))
            .collect();
        for id in blank {
            let _ = self.cdp.call(None, "Target.closeTarget", json!({"targetId": id}), CALL);
        }
        Ok(())
    }

    /// The page's address.
    pub fn href(&mut self) -> Result<String, CliError> {
        Ok(self
            .eval("location.href", Duration::from_secs(5))?
            .as_str()
            .unwrap_or_default()
            .to_string())
    }

    /// Evaluate `expression` every quarter second until it is truthy, and
    /// return that value, or `None` at the deadline. Reads the page only.
    pub fn wait_for(&mut self, expression: &str, timeout: Duration) -> Result<Option<Value>, CliError> {
        let deadline = Instant::now() + timeout;
        loop {
            let v = self.eval(expression, Duration::from_secs(5))?;
            let truthy = !matches!(v, Value::Null | Value::Bool(false)) && v != json!("") && v != json!(0);
            if truthy {
                return Ok(Some(v));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// Close the tab now.
    pub fn close(mut self) {
        self.close_inner();
    }

    fn close_inner(&mut self) {
        if !self.closed {
            self.closed = true;
            let target = self.target.clone();
            let _ = self
                .cdp
                .call(None, "Target.closeTarget", json!({"targetId": target}), CALL);
        }
    }
}

impl<T: Transport> Drop for Tab<T> {
    fn drop(&mut self) {
        self.close_inner();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cdp::fake::FakeBrowser;

    fn browser() -> FakeBrowser {
        FakeBrowser::new(|m| {
            let id = m["id"].clone();
            let result = match m["method"].as_str().unwrap() {
                "Target.createTarget" => json!({"targetId": "T1"}),
                "Target.attachToTarget" => json!({"sessionId": "S1"}),
                "Runtime.evaluate" => {
                    let expr = m["params"]["expression"].as_str().unwrap();
                    if expr == "throw" {
                        return vec![json!({"id": id, "result": {
                            "result": {"type": "object"},
                            "exceptionDetails": {"text": "Uncaught", "exception": {"description": "Error: boom\n    at x"}}
                        }})];
                    }
                    json!({"result": {"type": "string", "value": "https://console.cloud.google.com/auth/audience"}})
                }
                "Page.navigate" => {
                    return vec![
                        json!({"id": id, "result": {"frameId": "F"}}),
                        json!({"method": "Page.loadEventFired", "sessionId": "S1", "params": {}}),
                    ]
                }
                _ => json!({}),
            };
            vec![json!({"id": id, "result": result})]
        })
    }

    #[test]
    fn interrupted_setup_closes_only_its_own_target() {
        let closed = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let observed = closed.clone();
        let browser = FakeBrowser::new(move |m| {
            if m["method"] == "Target.closeTarget" {
                observed.borrow_mut().push(m["params"]["targetId"].clone());
            }
            vec![json!({"id":m["id"],"result":{"targetId":"setup","sessionId":"new"}})]
        });
        let interrupted = || -> Result<(), CliError> {
            let tab = Tab::open_on(Cdp::new(browser), true)?;
            assert_eq!(tab.target_id(), "setup");
            let slot = std::sync::Mutex::new(Some(tab));
            // The same callback runs before exit(130), without unwinding.
            crate::chrome::close_setup(&slot);
            assert!(slot.lock().unwrap().is_none());
            crate::chrome::close_setup(&slot);
            Err(CliError::Upstream("helper stopped".into()))
        };
        assert!(interrupted().is_err());
        assert_eq!(*closed.borrow(), vec![json!("setup")]);
    }

    #[test]
    fn open_navigate_eval_close() {
        let mut tab = Tab::open_on(Cdp::new(browser()), true).unwrap();
        tab.navigate("https://console.cloud.google.com/", Duration::from_secs(1))
            .unwrap();
        assert_eq!(tab.href().unwrap(), "https://console.cloud.google.com/auth/audience");
        let err = tab.eval("throw", Duration::from_secs(1)).unwrap_err();
        assert_eq!(err.message(), "the page script failed: Error: boom");
        tab.close();
    }

    #[test]
    fn navigate_waits_for_chrome_s_answer_within_its_own_timeout() {
        // Chrome that has not answered Page.navigate yet (a cold start).
        let slow = FakeBrowser::new(|m| {
            let id = m["id"].clone();
            match m["method"].as_str().unwrap() {
                "Page.navigate" => vec![],
                "Target.createTarget" => vec![json!({"id": id, "result": {"targetId": "T1"}})],
                "Target.attachToTarget" => vec![json!({"id": id, "result": {"sessionId": "S1"}})],
                _ => vec![json!({"id": id, "result": {}})],
            }
        });
        let mut tab = Tab::open_on(Cdp::new(slow), true).unwrap();
        let started = Instant::now();
        let err = tab
            .navigate("https://console.cloud.google.com/", Duration::from_millis(300))
            .unwrap_err();
        let took = started.elapsed();
        assert!(took >= Duration::from_millis(300), "{took:?}");
        assert!(
            took < CALL,
            "the answer is waited for as long as the page, not a quick call's {CALL:?}: {took:?}"
        );
        assert_eq!(err.message(), "Chrome did not answer Page.navigate in time");
    }
}
