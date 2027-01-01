//! The AI run in a session (A6) on a real scan of a fake user folder under
//! `C:\ClearCache_TestZone\scan-tests\`: folders of 1 GiB made of sparse files, the built-in
//! rules, a fake transport (no network) and an in-memory cache.

use super::*;
use crate::core::accounting::Win32Opener;
use crate::core::ai::client::tests::{ok, FakeTransport};
use crate::core::events::{EventSink, ScanEvent};
use crate::core::rules::{Category, Grade, VerdictSource};
use crate::core::scan::progress::Progress;
use crate::core::scan::syncroots::SyncRootDetection;
use crate::core::scan::tree::NodeKind;
use crate::core::scan::{walk_phase, ScanResult};
use crate::core::selection::{self, StartOptions};
use crate::core::testzone::{fixture, sparse_file, write_file};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tempfile::TempDir;

#[derive(Default)]
struct Recorder(Mutex<Vec<ScanEvent>>);

impl EventSink for Recorder {
    fn send(&self, event: ScanEvent) {
        self.0.lock().unwrap().push(event);
    }
}

struct Fx {
    session: Arc<ScanSession>,
    gen: u64,
    events: Arc<Recorder>,
    home: PathBuf,
    _dir: TempDir,
}

const NEVER: fn(Duration) -> bool = |_| true;

/// `home\stuff\big`: 1.2 GiB in four sparse files below the 512 MiB row size, so `big` is an
/// end row; `stuff` holds it and a small folder. Scanned with the built-in rules, the result
/// changed by `before` before it is stored, then the selection started with auto-check on.
fn scan(before: impl FnOnce(&mut ScanResult)) -> Fx {
    let dir = fixture();
    let home = dir.path().join("home");
    for i in 0..4 {
        sparse_file(&home.join(format!(r"stuff\big\p{i}.bin")), 300 << 20);
    }
    write_file(&home.join(r"stuff\small\a.bin"), 1000);
    let c = crate::core::scan::tests::t5::rules_cfg(&home, &home, 256 << 20);
    let sync = SyncRootDetection::with_roots(Vec::new());
    let events = Arc::new(Recorder::default());
    let session = Arc::new(ScanSession::default());
    let guard = session.try_begin(Some(events.clone())).unwrap();
    let gen = guard.generation;
    let (mut r, _) = walk_phase(&c, &sync, &Progress::default()).unwrap();
    before(&mut r);
    assert!(session.set_result(gen, r));
    drop(guard);
    selection::start(
        &session,
        gen,
        StartOptions {
            opener: Arc::new(Win32Opener),
            sync,
            max_depth: 512,
            auto_check: true,
            paused: false,
        },
    );
    Fx {
        session,
        gen,
        events,
        home,
        _dir: dir,
    }
}

impl Fx {
    fn id(&self, rel: &str) -> u32 {
        let p = self.home.join(rel);
        self.session
            .with_result(self.gen, |r| {
                r.nodes
                    .iter()
                    .find(|n| n.kind == NodeKind::Folder && Path::new(&n.path) == p)
                    .map(|n| n.id)
            })
            .flatten()
            .unwrap_or_else(|| panic!("no folder row {p:?}"))
    }

    fn node(&self, rel: &str) -> crate::core::scan::FlatNode {
        let id = self.id(rel);
        self.session.with_node(self.gen, id, |n| n.clone()).unwrap()
    }

    fn total(&self, c: Category) -> u64 {
        self.session
            .with_result(self.gen, |r| {
                r.summary
                    .categories
                    .iter()
                    .find(|t| t.category == c)
                    .map_or(0, |t| t.bytes)
            })
            .unwrap()
    }

    fn kinds(&self) -> Vec<String> {
        self.events
            .0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| {
                serde_json::to_value(e).ok()?["kind"]
                    .as_str()
                    .map(str::to_string)
            })
            .filter(|k| matches!(k.as_str(), "verdicts" | "ai_progress" | "ai_done"))
            .collect()
    }
}

/// A reply whose text holds `results`.
fn reply(results: Vec<Value>) -> String {
    let text = json!({ "results": results }).to_string();
    json!({"candidates": [{"content": {"parts": [{"text": text}]}, "finishReason": "STOP"}]})
        .to_string()
}

fn answer(id: &str, grade: &str, confidence: f64) -> Value {
    json!({"id": id, "name": "게임 캐시", "grade": grade, "reason": "다시 받는 파일",
           "restore_hint": "런처가 다시 받습니다", "confidence": confidence})
}

/// The request id of `rel` in `p`.
fn rid(fx: &Fx, p: &AiPreview, rel: &str) -> String {
    let want = fx.home.join(rel);
    let user = fx.home.file_name().unwrap().to_string_lossy().into_owned();
    let masked = request::mask(&want.to_string_lossy(), Some(&user));
    p.items
        .iter()
        .find(|i| i.path == masked || Path::new(&i.path) == want)
        .unwrap_or_else(|| panic!("{rel} not in the preview"))
        .id
        .clone()
}

fn user(fx: &Fx) -> String {
    fx.home.file_name().unwrap().to_string_lossy().into_owned()
}

#[test]
fn m5_preview_holds_the_candidates_masked_and_numbers_them() {
    let fx = scan(|_| {});
    let u = user(&fx);
    let p = preview(&fx.session, fx.gen, Some(&u)).unwrap();
    assert_eq!(p.seq, 1);
    assert_eq!(p.model, MODEL);
    assert_eq!(p.batches, 1);
    rid(&fx, &p, r"stuff\big");
    rid(&fx, &p, "stuff");
    assert!(
        p.items.iter().all(|i| !i.path.contains(&u)),
        "{:?}",
        p.items
    );
    assert!(
        p.items.iter().all(|i| !i.path.contains("small")),
        "small folders stay home"
    );
    assert_eq!(preview(&fx.session, fx.gen, None).unwrap().seq, 2);
    assert_eq!(
        preview(&fx.session, fx.gen + 1, None).unwrap_err(),
        STALE,
        "another scan's preview"
    );
}

#[test]
fn m5_claim_takes_only_the_latest_preview_once() {
    let fx = scan(|_| {});
    let first = preview(&fx.session, fx.gen, None).unwrap();
    let second = preview(&fx.session, fx.gen, None).unwrap();
    let refused = |gen, seq| claim(&fx.session, gen, seq).err().unwrap();
    assert_eq!(refused(fx.gen, first.seq), PREVIEW_CHANGED);
    assert_eq!(refused(fx.gen + 1, second.seq), PREVIEW_CHANGED);
    let c = claim(&fx.session, fx.gen, second.seq).unwrap();
    assert_eq!(refused(fx.gen, second.seq), RUNNING);
    assert_eq!(
        preview(&fx.session, fx.gen, None).unwrap_err(),
        RUNNING,
        "no new preview while a run goes on"
    );
    drop(c);
    assert_eq!(refused(fx.gen, second.seq), PREVIEW_CHANGED, "used once");
}

#[test]
fn m5_claim_is_refused_during_a_quarantine_job() {
    let fx = scan(|_| {});
    let p = preview(&fx.session, fx.gen, None).unwrap();
    let job = fx.session.begin_job().unwrap();
    assert_eq!(
        claim(&fx.session, fx.gen, p.seq).err().unwrap(),
        JOB_RUNNING
    );
    drop(job);
    assert!(claim(&fx.session, fx.gen, p.seq).is_ok());
}

#[test]
fn m5_run_puts_answers_on_rows_and_moves_end_row_bytes() {
    let fx = scan(|_| {});
    let u = user(&fx);
    let p = preview(&fx.session, fx.gen, Some(&u)).unwrap();
    let (big, stuff) = (rid(&fx, &p, r"stuff\big"), rid(&fx, &p, "stuff"));
    let big_bytes = fx.node(r"stuff\big").tree_bytes;
    let (clean, review) = (
        fx.total(Category::CleanNow),
        fx.total(Category::NeedsReview),
    );
    let t = FakeTransport::new(vec![ok(
        200,
        reply(vec![
            answer(&big, "safe", 0.95),
            answer(&stuff, "user_data", 0.9),
        ]),
    )]);
    let cache = Cache::in_memory();
    let c = claim(&fx.session, fx.gen, p.seq).unwrap();
    let done = run(c, &t, "KEY123", Some(&cache), &NEVER, 1_800_000_000);
    assert_eq!(
        done,
        AiDone {
            judged: 2,
            ..AiDone::default()
        }
    );

    let n = fx.node(r"stuff\big");
    let v = n.verdict.as_ref().unwrap();
    assert_eq!((v.source, v.grade), (VerdictSource::Ai, Grade::Safe));
    assert_eq!(v.reason, "게임 캐시: 다시 받는 파일");
    assert_eq!(n.category, Some(Category::CleanNow));
    assert_eq!(n.ai.as_ref().unwrap().restore_hint, "런처가 다시 받습니다");
    assert_eq!(n.ai.as_ref().unwrap().cached_days, None);
    // `big` is an end row: its bytes move from (1b) to (1). `stuff` holds rows: no column.
    assert_eq!(fx.total(Category::CleanNow), clean + big_bytes);
    assert_eq!(fx.total(Category::NeedsReview), review - big_bytes);
    let s = fx.node("stuff");
    assert_eq!(s.verdict.unwrap().grade, Grade::UserData);

    // The key went only in the header; the body is the preview's items.
    let sent = t.sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1, "KEY123");
    assert!(!sent[0].2.contains("KEY123"));
    assert_eq!(sent[0].2, request::body(&p.items).to_string());

    // Both answers cached under the folders' keys.
    let key = cache::key(&n.path);
    assert!(cache
        .get(&key, MODEL, &cache::Seen::of(&n), 1_800_000_000)
        .is_some());
    assert_eq!(fx.kinds(), ["verdicts", "ai_progress", "ai_done"]);

    // Judged rows are no longer candidates: nothing is left to send.
    assert_eq!(preview(&fx.session, fx.gen, None).unwrap_err(), NOTHING);
}

#[test]
fn m5_ai_rows_are_never_checked_by_default() {
    // A cached "안전" before the selection starts, as at scan end.
    let fx = scan(|r| {
        let cache = Cache::in_memory();
        let id = ai_id(r, r"stuff\big");
        let n = &r.nodes[id as usize];
        let a = Answer {
            grade: Grade::Safe,
            name: "캐시".into(),
            reason: "다시 만듦".into(),
            restore_hint: String::new(),
            confidence: 0.99,
            answered: true,
        };
        let now = 1_800_000_000;
        cache.put(
            &cache::key(&n.path),
            MODEL,
            &a,
            &cache::Seen::of(n),
            now - 2 * 86_400,
        );
        assert_eq!(super::super::apply_cached(r, &cache, now), 1);
    });
    let n = fx.node(r"stuff\big");
    assert_eq!(n.verdict.as_ref().unwrap().source, VerdictSource::Ai);
    assert_eq!(n.ai.unwrap().cached_days, Some(2));
    let v = selection::view(&fx.session).unwrap();
    assert!(
        v.rows.iter().all(|r| r.id != fx.id(r"stuff\big")),
        "{:?}",
        v.rows
    );
}

fn ai_id(r: &ScanResult, rel: &str) -> u32 {
    r.nodes
        .iter()
        .find(|n| n.kind == NodeKind::Folder && n.path.ends_with(rel))
        .unwrap()
        .id
}

#[test]
fn m5_late_answers_skip_rows_moved_meanwhile() {
    let fx = scan(|_| {});
    let p = preview(&fx.session, fx.gen, None).unwrap();
    let (big, stuff) = (rid(&fx, &p, r"stuff\big"), rid(&fx, &p, "stuff"));
    let c = claim(&fx.session, fx.gen, p.seq).unwrap();
    // `big` goes to quarantine while the call is out.
    let big_id = fx.id(r"stuff\big");
    fx.session
        .result
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .mark_quarantined(big_id);
    let t = FakeTransport::new(vec![ok(
        200,
        reply(vec![
            answer(&big, "safe", 0.95),
            answer(&stuff, "safe", 0.95),
        ]),
    )]);
    let done = run(c, &t, "K", None, &NEVER, 0);
    assert_eq!(done.judged, 1);
    assert_eq!(
        fx.node(r"stuff\big").verdict.unwrap().source,
        VerdictSource::None
    );
    assert_eq!(fx.node("stuff").verdict.unwrap().source, VerdictSource::Ai);
}

#[test]
fn m5_a_new_scan_cancels_the_run_before_anything_is_sent() {
    let fx = scan(|_| {});
    let p = preview(&fx.session, fx.gen, None).unwrap();
    let c = claim(&fx.session, fx.gen, p.seq).unwrap();
    let _next = fx.session.try_begin(None).unwrap();
    let t = FakeTransport::new(Vec::new());
    let done = run(c, &t, "K", None, &NEVER, 0);
    assert_eq!(done.error.as_deref(), Some("AI 판정을 취소했습니다."));
    assert_eq!(done.stop, Some("cancelled"));
    assert!(t.sent.lock().unwrap().is_empty());
}

#[test]
fn m5_cancel_stops_after_the_batch_in_flight() {
    let fx = scan(|_| {});
    let p = preview(&fx.session, fx.gen, None).unwrap();
    let c = claim(&fx.session, fx.gen, p.seq).unwrap();
    cancel(&fx.session);
    let done = run(c, &FakeTransport::new(Vec::new()), "K", None, &NEVER, 0);
    assert_eq!(done.stop, Some("cancelled"));
    // The run is over: a new preview and claim work.
    let p = preview(&fx.session, fx.gen, None).unwrap();
    assert!(claim(&fx.session, fx.gen, p.seq).is_ok());
}

#[test]
fn m5_missing_answers_and_refusals_leave_rows_as_they_were() {
    let fx = scan(|_| {});
    let p = preview(&fx.session, fx.gen, None).unwrap();
    let big = rid(&fx, &p, r"stuff\big");
    // `stuff` is left out of the reply.
    let t = FakeTransport::new(vec![ok(200, reply(vec![answer(&big, "safe", 0.95)]))]);
    let cache = Cache::in_memory();
    let c = claim(&fx.session, fx.gen, p.seq).unwrap();
    let done = run(c, &t, "K", Some(&cache), &NEVER, 1_800_000_000);
    assert_eq!((done.judged, done.missing), (1, 1));
    assert_eq!(
        fx.node("stuff").verdict.unwrap().source,
        VerdictSource::None
    );
    let s = fx.node("stuff");
    assert!(cache
        .get(
            &cache::key(&s.path),
            MODEL,
            &cache::Seen::of(&s),
            1_800_000_000
        )
        .is_none());

    // A refused key: nothing changes, one fixed line.
    let p = preview(&fx.session, fx.gen, None).unwrap();
    let c = claim(&fx.session, fx.gen, p.seq).unwrap();
    let t = FakeTransport::new(vec![ok(403, "{\"error\": \"KEY123 bad\"}".into())]);
    let done = run(c, &t, "KEY123", None, &NEVER, 0);
    assert_eq!(done.judged, 0);
    assert_eq!(done.stop, Some("key"));
    assert!(!done.error.unwrap().contains("KEY123"));
    assert_eq!(
        fx.node("stuff").verdict.unwrap().source,
        VerdictSource::None
    );
}

#[test]
fn m5_log_line_has_counts_only() {
    let d = AiDone {
        judged: 3,
        missing: 1,
        unreadable: 0,
        error: Some("AI 서버에 연결하지 못했습니다.".into()),
        stop: Some("network"),
    };
    assert_eq!(
        log_line(&d, 42),
        "42 ai judged=3 missing=1 unreadable=0 stop=network\n"
    );
    assert_eq!(cached_line(5, 42), "42 ai cached=5\n");
}

#[test]
fn m5_rows_inside_app_data_stay_home() {
    // `stuff` carries an app data note: neither it nor `big` inside it goes (M4b).
    let fx = scan(|r| {
        let id = ai_id(r, "stuff");
        r.nodes[id as usize].app_link =
            Some(crate::core::apps::link::AppLink::Unknown { why: "test".into() });
    });
    assert_eq!(preview(&fx.session, fx.gen, None).unwrap_err(), NOTHING);
}

#[test]
fn m5_rows_holding_app_data_stay_home() {
    // Audit M5 P-1: `stuff` holds `big`, which carries an app data note (or a vendor
    // folder note). `stuff` would carry it off and send its name, so neither goes, and a
    // cached verdict does not land on `stuff` either.
    for vendor in [false, true] {
        let fx = scan(|r| {
            let id = ai_id(r, r"stuff\big") as usize;
            if vendor {
                r.nodes[id].app_vendor = Some(crate::core::apps::link::VendorSummary {
                    units: 1,
                    no_trace: 1,
                    installed: 0,
                    save_files: 2,
                });
            } else {
                r.nodes[id].app_link =
                    Some(crate::core::apps::link::AppLink::Unknown { why: "test".into() });
            }
            let cache = Cache::in_memory();
            let s = &r.nodes[ai_id(r, "stuff") as usize];
            let a = Answer {
                grade: Grade::Safe,
                name: "게임 캐시".into(),
                reason: "다시 만듦".into(),
                restore_hint: String::new(),
                confidence: 0.99,
                answered: true,
            };
            cache.put(
                &cache::key(&s.path),
                MODEL,
                &a,
                &cache::Seen::of(s),
                1_800_000_000,
            );
            assert_eq!(super::super::apply_cached(r, &cache, 1_800_000_000), 0);
        });
        assert_eq!(preview(&fx.session, fx.gen, None).unwrap_err(), NOTHING);
        assert_eq!(
            fx.node("stuff").verdict.unwrap().source,
            VerdictSource::None
        );
    }
}

#[test]
fn m5_a_new_scan_runs_while_the_old_call_is_out() {
    // Audit M5 P-5: the old scan's run is cancelled by the new scan; it must not hold up the
    // new scan's preview and run, and its end must not clear the new run's state.
    let fx = scan(|_| {});
    let p = preview(&fx.session, fx.gen, None).unwrap();
    let old = claim(&fx.session, fx.gen, p.seq).unwrap();
    let r = fx.session.result().unwrap();
    let g2 = fx.session.try_begin(None).unwrap();
    let gen2 = g2.generation;
    assert!(fx.session.set_result(gen2, r));
    drop(g2);
    assert!(old.token().is_cancelled());
    let p2 = preview(&fx.session, gen2, None).unwrap();
    let new = claim(&fx.session, gen2, p2.seq).unwrap();
    drop(old);
    // Still running: the new scan's run is the one counted.
    assert_eq!(preview(&fx.session, gen2, None).unwrap_err(), RUNNING);
    cancel(&fx.session);
    assert!(new.token().is_cancelled());
    drop(new);
    assert!(preview(&fx.session, gen2, None).is_ok());
}

#[test]
fn m5_the_scan_cancel_button_leaves_the_ai_run() {
    // Audit M5 P-6: [계산 취소] stops accounting, not the AI run; [취소] and a new scan do.
    let fx = scan(|_| {});
    let p = preview(&fx.session, fx.gen, None).unwrap();
    let c = claim(&fx.session, fx.gen, p.seq).unwrap();
    fx.session.cancel();
    assert!(!c.token().is_cancelled());
    cancel(&fx.session);
    assert!(c.token().is_cancelled());
}
