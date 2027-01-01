//! Calls to Gemini (plan D2, D3, D12). One address, the key in a header, fixed time limits, no
//! proxy and no redirects. Error text shown to the user is fixed: a server message could echo
//! the request, so its body never reaches the screen (plan, 조심할 점 4).

use std::time::Duration;

use super::request::{self, AiItem, MODEL};
use super::response::{self, Answer};

const API: &str = "https://generativelanguage.googleapis.com/v1beta/models/";
/// A 429 is sent again once, only when the server asks to wait this long or less (E7).
pub const MAX_RETRY_WAIT: Duration = Duration::from_secs(30);
const BODY_LIMIT: u64 = 4 * 1024 * 1024;

pub fn generate_url() -> String {
    format!("{API}{MODEL}:generateContent")
}

pub fn model_url() -> String {
    format!("{API}{MODEL}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub body: String,
    /// The `Retry-After` header, in seconds.
    pub retry_after: Option<Duration>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetError {
    Timeout,
    Connect,
    Other,
}

/// The network, so tests never use it.
pub trait Transport: Send + Sync {
    fn post_json(&self, url: &str, key: &str, body: &str) -> Result<Reply, NetError>;
    fn get(&self, url: &str, key: &str) -> Result<Reply, NetError>;
}

/// The real network: `ureq` over Windows TLS (SChannel) with the system's roots.
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl Default for UreqTransport {
    fn default() -> Self {
        UreqTransport {
            agent: agent_config().build().into(),
        }
    }
}

fn agent_config() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(60)))
        .max_redirects(0)
        .http_status_as_error(false)
        // Not the HTTP(S)_PROXY variables: the key goes to Google only (E8).
        .proxy(None)
        .user_agent("ClearCache")
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
}

fn net_error(e: &ureq::Error) -> NetError {
    match e {
        ureq::Error::Timeout(_) => NetError::Timeout,
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Io(_) => {
            NetError::Connect
        }
        _ => NetError::Other,
    }
}

fn read(mut r: ureq::http::Response<ureq::Body>) -> Result<Reply, NetError> {
    let status = r.status().as_u16();
    let retry_after = r
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    let body = r
        .body_mut()
        .with_config()
        .limit(BODY_LIMIT)
        .read_to_string()
        .map_err(|e| net_error(&e))?;
    Ok(Reply {
        status,
        body,
        retry_after,
    })
}

impl Transport for UreqTransport {
    fn post_json(&self, url: &str, key: &str, body: &str) -> Result<Reply, NetError> {
        let r = self
            .agent
            .post(url)
            .header("x-goog-api-key", key)
            .header("Content-Type", "application/json")
            .send(body)
            .map_err(|e| net_error(&e))?;
        read(r)
    }

    fn get(&self, url: &str, key: &str) -> Result<Reply, NetError> {
        let r = self
            .agent
            .get(url)
            .header("x-goog-api-key", key)
            .call()
            .map_err(|e| net_error(&e))?;
        read(r)
    }
}

/// Why sending stopped. Each has one fixed line for the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    Key,
    Quota,
    Network,
    Server,
    /// Any other refusal (a 400 for our request's shape, 404 for the model, …).
    Rejected(u16),
    Cancelled,
}

impl Stop {
    pub fn message(&self) -> String {
        match self {
            Stop::Key => "API 키가 맞지 않습니다. 설정에서 다시 저장하세요.".into(),
            Stop::Quota => "요청 한도에 걸렸습니다. 잠시 뒤 다시 누르세요.".into(),
            Stop::Network => "AI 서버에 연결하지 못했습니다.".into(),
            Stop::Server => "AI 서버에 문제가 있어 멈췄습니다. 잠시 뒤 다시 누르세요.".into(),
            Stop::Rejected(code) => format!("AI 서버가 요청을 거부했습니다({code})."),
            Stop::Cancelled => "AI 판정을 취소했습니다.".into(),
        }
    }
}

/// A key the server refuses: 401, 403, or 400 with `API_KEY_INVALID`.
fn bad_key(r: &Reply) -> bool {
    matches!(r.status, 401 | 403) || (r.status == 400 && r.body.contains("API_KEY_INVALID"))
}

/// How long a 429 asks to wait: the header, or `retryDelay` ("17s", "2.5s") in the body.
fn retry_wait(r: &Reply) -> Option<Duration> {
    if let Some(d) = r.retry_after {
        return Some(d);
    }
    let v: serde_json::Value = serde_json::from_str(&r.body).ok()?;
    v["error"]["details"]
        .as_array()?
        .iter()
        .filter_map(|d| d["retryDelay"].as_str())
        .filter_map(|s| s.strip_suffix('s')?.parse::<f64>().ok())
        // Too big, negative or NaN is no wait at all (that 429 stops the run): a server reply
        // must never panic the app (audit M5 P-3).
        .find_map(|s| Duration::try_from_secs_f64(s).ok())
}

/// One batch's result: every sent id answered, or the reply could not be read (its folders
/// stay "모름").
#[derive(Debug, Clone, PartialEq)]
pub enum Batch {
    Answers(Vec<(String, Answer)>),
    Unreadable,
}

/// The things a run needs from outside, so tests drive it without a network or a clock.
pub struct Run<'a> {
    pub transport: &'a dyn Transport,
    pub key: &'a str,
    pub cancelled: &'a dyn Fn() -> bool,
    /// Waits, returning `false` if cancelled meanwhile.
    pub wait: &'a dyn Fn(Duration) -> bool,
}

/// Sends `items` in batches of `request::BATCH`, one at a time (D12), and hands each batch's
/// answers to `done(batch index, batch count, batch)` as soon as it is in. Stops at the first
/// refusal; batches already done stay done.
pub fn run(
    r: &Run,
    items: &[AiItem],
    done: &mut dyn FnMut(usize, usize, Batch),
) -> Result<(), Stop> {
    let batches: Vec<&[AiItem]> = items.chunks(request::BATCH).collect();
    let count = batches.len();
    let url = generate_url();
    for (i, batch) in batches.into_iter().enumerate() {
        if (r.cancelled)() {
            return Err(Stop::Cancelled);
        }
        let body = request::body(batch).to_string();
        let ids: Vec<String> = batch.iter().map(|it| it.id.clone()).collect();
        let mut retried = false;
        let reply = loop {
            let reply = r
                .transport
                .post_json(&url, r.key, &body)
                .map_err(|_| Stop::Network)?;
            if reply.status != 429 {
                break reply;
            }
            match retry_wait(&reply) {
                Some(d) if !retried && d <= MAX_RETRY_WAIT => {
                    retried = true;
                    if !(r.wait)(d) {
                        return Err(Stop::Cancelled);
                    }
                }
                _ => return Err(Stop::Quota),
            }
        };
        if bad_key(&reply) {
            return Err(Stop::Key);
        }
        match reply.status {
            200 => {}
            500..=599 => return Err(Stop::Server),
            code => return Err(Stop::Rejected(code)),
        }
        let batch = response::answer_text(&reply.body)
            .and_then(|t| response::parse(&t, &ids))
            .map_or(Batch::Unreadable, Batch::Answers);
        done(i, count, batch);
    }
    Ok(())
}

/// Whether a key works (D5), by reading the model's description: no tokens spent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyCheck {
    Ok,
    Refused,
    /// No reply at all (network, TLS, timeout).
    Unreachable,
    /// Google answered with another status: 404 (the model is gone), 429 (quota), 5xx.
    Status(u16),
}

pub fn check_key(t: &dyn Transport, key: &str) -> KeyCheck {
    match t.get(&model_url(), key) {
        Ok(r) if r.status == 200 => KeyCheck::Ok,
        Ok(r) if bad_key(&r) => KeyCheck::Refused,
        Ok(r) => KeyCheck::Status(r.status),
        Err(_) => KeyCheck::Unreachable,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::core::ai::tests::row;
    use crate::core::rules::Grade;
    use crate::core::scan::GIB;
    use serde_json::json;
    use std::cell::Cell;
    use std::sync::Mutex;

    /// Answers posts from a script; records what was sent.
    pub(crate) struct FakeTransport {
        pub replies: Mutex<Vec<Result<Reply, NetError>>>,
        pub sent: Mutex<Vec<(String, String, String)>>,
    }

    impl FakeTransport {
        pub(crate) fn new(replies: Vec<Result<Reply, NetError>>) -> Self {
            FakeTransport {
                replies: Mutex::new(replies.into_iter().rev().collect()),
                sent: Mutex::new(Vec::new()),
            }
        }

        fn next(&self, url: &str, key: &str, body: &str) -> Result<Reply, NetError> {
            self.sent
                .lock()
                .unwrap()
                .push((url.into(), key.into(), body.into()));
            self.replies
                .lock()
                .unwrap()
                .pop()
                .expect("no scripted reply left")
        }
    }

    impl Transport for FakeTransport {
        fn post_json(&self, url: &str, key: &str, body: &str) -> Result<Reply, NetError> {
            self.next(url, key, body)
        }
        fn get(&self, url: &str, key: &str) -> Result<Reply, NetError> {
            self.next(url, key, "")
        }
    }

    pub(crate) fn ok(status: u16, body: String) -> Result<Reply, NetError> {
        Ok(Reply {
            status,
            body,
            retry_after: None,
        })
    }

    /// A Gemini reply judging every id of `ids` "safe" with high confidence.
    pub(crate) fn gemini(ids: &[String]) -> String {
        let results: Vec<_> = ids
            .iter()
            .map(|i| json!({"id": i, "name": "캐시", "grade": "safe", "reason": "캐시", "restore_hint": "", "confidence": 0.95}))
            .collect();
        json!({"candidates": [{"content": {"parts": [{"text": json!({"results": results}).to_string()}]}, "finishReason": "STOP"}]})
            .to_string()
    }

    pub(crate) fn items(n: usize) -> Vec<AiItem> {
        (1..=n)
            .map(|i| request::item(format!("f{i}"), &row(i as u32, r"C:\x\big", GIB), None))
            .collect()
    }

    fn ids(from: usize, to: usize) -> Vec<String> {
        (from..=to).map(|i| format!("f{i}")).collect()
    }

    type Driven = (Result<(), Stop>, Vec<(usize, usize, Batch)>);

    fn drive(t: &FakeTransport, items: &[AiItem]) -> Driven {
        let never = || false;
        let wait = |_| true;
        let r = Run {
            transport: t,
            key: "KEY123",
            cancelled: &never,
            wait: &wait,
        };
        let mut got = Vec::new();
        let res = run(&r, items, &mut |i, n, b| got.push((i, n, b)));
        (res, got)
    }

    #[test]
    fn m5_run_sends_batches_of_twenty() {
        let t = FakeTransport::new(vec![
            ok(200, gemini(&ids(1, 20))),
            ok(200, gemini(&ids(21, 40))),
            ok(200, gemini(&ids(41, 45))),
        ]);
        let (res, got) = drive(&t, &items(45));
        assert_eq!(res, Ok(()));
        assert_eq!(got.len(), 3);
        assert!(got.iter().all(|(_, n, _)| *n == 3));
        let Batch::Answers(a) = &got[2].2 else {
            panic!()
        };
        assert_eq!(a.len(), 5);
        assert_eq!(a[0].0, "f41");
        assert_eq!(a[0].1.grade, Grade::Safe);
        let sent = t.sent.lock().unwrap();
        assert_eq!(sent.len(), 3);
        // The key goes in the header (the transport's argument), never in the address or body.
        for (url, key, body) in sent.iter() {
            assert_eq!(url, &generate_url());
            assert_eq!(key, "KEY123");
            assert!(!url.contains("KEY123") && !body.contains("KEY123"));
        }
        let first: serde_json::Value = serde_json::from_str(&sent[0].2).unwrap();
        let input: serde_json::Value =
            serde_json::from_str(first["contents"][0]["parts"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(input["folders"].as_array().unwrap().len(), 20);
    }

    #[test]
    fn m5_run_stops_on_refusals() {
        let cases: Vec<(Result<Reply, NetError>, Stop)> = vec![
            (ok(401, "{}".into()), Stop::Key),
            (ok(403, "{}".into()), Stop::Key),
            (ok(400, r#"{"error":{"status":"INVALID_ARGUMENT","details":[{"reason":"API_KEY_INVALID"}]}}"#.into()), Stop::Key),
            (ok(400, "{}".into()), Stop::Rejected(400)),
            (ok(404, "{}".into()), Stop::Rejected(404)),
            (ok(503, "{}".into()), Stop::Server),
            (Err(NetError::Timeout), Stop::Network),
            (Err(NetError::Connect), Stop::Network),
            (ok(429, "{}".into()), Stop::Quota),
        ];
        for (reply, want) in cases {
            let t = FakeTransport::new(vec![ok(200, gemini(&ids(1, 20))), reply]);
            let (res, got) = drive(&t, &items(25));
            assert_eq!(res, Err(want.clone()), "{want:?}");
            // The first batch stays done.
            assert_eq!(got.len(), 1, "{want:?}");
        }
    }

    #[test]
    fn m5_run_retries_a_short_429_once() {
        let wait429 = |secs: &str| {
            ok(
                429,
                json!({"error":{"details":[{"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay": secs}]}})
                    .to_string(),
            )
        };
        // Short wait: sent again and answered.
        let t = FakeTransport::new(vec![wait429("12s"), ok(200, gemini(&ids(1, 2)))]);
        let waited = Cell::new(Duration::ZERO);
        let never = || false;
        let wait = |d| {
            waited.set(d);
            true
        };
        let r = Run {
            transport: &t,
            key: "k",
            cancelled: &never,
            wait: &wait,
        };
        let mut n = 0;
        assert_eq!(run(&r, &items(2), &mut |_, _, _| n += 1), Ok(()));
        assert_eq!(n, 1);
        assert_eq!(waited.get(), Duration::from_secs(12));
        // Twice in a row: stops.
        let t = FakeTransport::new(vec![wait429("1s"), wait429("1s")]);
        assert_eq!(drive(&t, &items(2)).0, Err(Stop::Quota));
        // Too long a wait: stops without waiting.
        let t = FakeTransport::new(vec![wait429("31s")]);
        assert_eq!(drive(&t, &items(2)).0, Err(Stop::Quota));
        // The header counts too.
        let t = FakeTransport::new(vec![
            Ok(Reply {
                status: 429,
                body: String::new(),
                retry_after: Some(Duration::from_secs(5)),
            }),
            ok(200, gemini(&ids(1, 2))),
        ]);
        assert_eq!(drive(&t, &items(2)).0, Ok(()));
        // Cancelled while waiting.
        let t = FakeTransport::new(vec![wait429("5s")]);
        let no = |_| false;
        let r = Run {
            transport: &t,
            key: "k",
            cancelled: &never,
            wait: &no,
        };
        assert_eq!(run(&r, &items(2), &mut |_, _, _| {}), Err(Stop::Cancelled));
    }

    #[test]
    fn m5_run_cancel_stops_before_the_next_batch() {
        let t = FakeTransport::new(vec![ok(200, gemini(&ids(1, 20)))]);
        let calls = Cell::new(0);
        let cancelled = || {
            calls.set(calls.get() + 1);
            calls.get() > 1
        };
        let wait = |_| true;
        let r = Run {
            transport: &t,
            key: "k",
            cancelled: &cancelled,
            wait: &wait,
        };
        let mut got = 0;
        assert_eq!(
            run(&r, &items(30), &mut |_, _, _| got += 1),
            Err(Stop::Cancelled)
        );
        assert_eq!(got, 1);
        assert_eq!(t.sent.lock().unwrap().len(), 1);
    }

    #[test]
    fn m5_run_keeps_going_past_an_unreadable_batch() {
        let t = FakeTransport::new(vec![
            ok(
                200,
                "{\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"oops\"}]}}]}".into(),
            ),
            ok(200, gemini(&ids(21, 21))),
        ]);
        let (res, got) = drive(&t, &items(21));
        assert_eq!(res, Ok(()));
        assert_eq!(got[0].2, Batch::Unreadable);
        assert!(matches!(got[1].2, Batch::Answers(_)));
    }

    #[test]
    fn m5_stop_messages_carry_no_server_text() {
        for s in [
            Stop::Key,
            Stop::Quota,
            Stop::Network,
            Stop::Server,
            Stop::Rejected(400),
            Stop::Cancelled,
        ] {
            let m = s.message();
            assert!(!m.is_empty() && !m.contains('{'), "{m}");
        }
    }

    #[test]
    fn m5_check_key() {
        let t = FakeTransport::new(vec![ok(200, "{}".into())]);
        assert_eq!(check_key(&t, "k"), KeyCheck::Ok);
        assert_eq!(t.sent.lock().unwrap()[0].0, model_url());
        let t = FakeTransport::new(vec![ok(403, "{}".into())]);
        assert_eq!(check_key(&t, "k"), KeyCheck::Refused);
        let t = FakeTransport::new(vec![ok(400, "API_KEY_INVALID".into())]);
        assert_eq!(check_key(&t, "k"), KeyCheck::Refused);
        let t = FakeTransport::new(vec![Err(NetError::Connect)]);
        assert_eq!(check_key(&t, "k"), KeyCheck::Unreachable);
        for code in [404, 429, 500] {
            let t = FakeTransport::new(vec![ok(code, "{}".into())]);
            assert_eq!(check_key(&t, "k"), KeyCheck::Status(code));
        }
    }

    /// Audit M5 P-3: a `retryDelay` too big for a `Duration` (or negative, or NaN) is no
    /// wait at all: the run stops on quota and never panics (release builds abort on panic).
    #[test]
    fn m5_a_huge_retry_delay_stops_without_panic() {
        for delay in ["1e20s", "-5s", "NaNs", "infs"] {
            let body = json!({"error":{"details":[{"retryDelay": delay}]}}).to_string();
            let t = FakeTransport::new(vec![ok(429, body)]);
            let never = || false;
            let wait = |_| true;
            let r = Run {
                transport: &t,
                key: "k",
                cancelled: &never,
                wait: &wait,
            };
            assert_eq!(
                run(&r, &items(1), &mut |_, _, _| {}),
                Err(Stop::Quota),
                "{delay}"
            );
        }
    }

    /// E8: the agent ignores `HTTPS_PROXY`, follows no redirect and reads every status.
    #[test]
    fn m5_agent_has_no_proxy_and_no_redirects() {
        std::env::set_var("HTTPS_PROXY", "http://127.0.0.1:9");
        std::env::set_var("ALL_PROXY", "http://127.0.0.1:9");
        let c = agent_config().build();
        std::env::remove_var("HTTPS_PROXY");
        std::env::remove_var("ALL_PROXY");
        assert!(c.proxy().is_none());
        assert_eq!(c.max_redirects(), 0);
        assert!(!c.http_status_as_error());
    }
}
