//! A led server and the reader against each other over a real socket: what is
//! asked, how often, that reading only ever is a GET, and what a change sends.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use anser_engine::{db, fetch, shared};
use serde_json::{json, Value};

const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAA";

/// What the server answers next, and every request it got.
#[derive(Default)]
struct Led {
    answers: Mutex<Vec<(u16, Value)>>,
    asked: Mutex<Vec<String>>,
    /// the last body
    sent: Mutex<Value>,
}

fn serve(led: Arc<Led>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = l.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let (mut got, mut buf) = (Vec::new(), [0; 4096]);
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut buf) {
                    Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                    _ => break,
                }
            }
            // a change has a body
            let at = got.windows(4).position(|w| w == b"\r\n\r\n").map_or(got.len(), |p| p + 4);
            let head = String::from_utf8_lossy(&got[..at]).to_lowercase();
            let long: usize = head.split("content-length: ").nth(1).and_then(|l| l.lines().next()?.trim().parse().ok()).unwrap_or(0);
            while got.len() < at + long {
                match s.read(&mut buf) {
                    Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                    _ => break,
                }
            }
            if long > 0 {
                *led.sent.lock().unwrap() = serde_json::from_slice(&got[at..]).unwrap_or_default();
            }
            let text = String::from_utf8_lossy(&got[..at]).to_string();
            let signed = text.to_lowercase().contains(&format!("authorization: bearer {}", KEY.to_lowercase()));
            led.asked.lock().unwrap().push(format!("{}{}", text.lines().next().unwrap_or(""), if signed { "" } else { " (no key)" }));
            let (status, body) = led.answers.lock().unwrap().remove(0);
            let body = body.to_string();
            let _ = write!(s, "HTTP/1.1 {status} x\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    at
}

fn group(rev: i64, full: bool, me: &str, entries: Value) -> Value {
    json!({"id": "flat", "name": "Flat", "emoji": "", "currency": "GBP", "rev": rev, "me": me, "full": full, "tricount": null,
           "members": [{"id": "ann", "name": "Ann"}, {"id": "bo", "name": "Bo"}], "entries": entries})
}

fn dinner(id: &str, total: i64) -> Value {
    json!({"id": id, "kind": "expense", "title": "Dinner", "amount": total, "currency": "GBP", "date": "2026-01-05", "by": "ann", "total": total,
           "owed": {"ann": total / 2, "bo": total / 2}, "added_at": 1_767_657_600})
}

#[test]
fn only_what_changed_is_asked_for_and_only_with_get() {
    let home = std::env::temp_dir().join(format!("anser-shared-led-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("data")).unwrap();
    let led = Arc::new(Led::default());
    let at = serve(led.clone());
    for (k, v) in [("ANSER_HOME", home.clone()), ("ANSER_DATA_DIR", home.join("data")), ("ANSER_DB", home.join("data/anser.db"))] {
        std::env::set_var(k, v);
    }
    for k in ["ANSER_OFFLINE", "HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"].into_iter().chain(anser_engine::secrets::SECRET_KEYS) {
        std::env::remove_var(k);
    }
    let conn = db::open().unwrap();
    let now = || chrono::Utc::now().timestamp_millis();
    assert!(!fetch::connected().contains(&"led") && fetch::due(&conn, now()).is_empty(), "no link: nothing to ask");
    std::env::set_var("LED_LINK", format!("http://{at}/u/{KEY}"));
    assert_eq!(fetch::due(&conn, now()), ["led"]);
    assert!(fetch::seen(&conn, "led") && !fetch::connected_apis().contains(&"led"), "a refresh reads it too, as shared expenses, not a holding");

    let answers = |v: Vec<(u16, Value)>| *led.answers.lock().unwrap() = v;
    let asked = || std::mem::take(&mut *led.asked.lock().unwrap());
    let read = || fetch::fetch_source(&conn, "led", false, &|_| {});
    let balance = || shared::groups(&conn).first().map(|g| g.balance(None));
    let ok = |groups: Value| (200, json!({"name": "Ann", "groups": groups, "gone": [], "digits": {"GBP": 2}}));

    answers(vec![ok(json!([group(3, true, "ann", json!([dinner("1", 4000)]))]))]);
    read().unwrap();
    assert_eq!((balance(), asked()), (Some(2000), vec!["GET /api/groups? HTTP/1.1".to_string()]));
    assert!(fetch::due(&conn, now()).is_empty());
    assert_eq!(fetch::due(&conn, now() + 31 * 60_000), ["led"], "every half hour");

    answers(vec![ok(json!([])), ok(json!([group(5, false, "ann", json!([{"id": "1", "gone": true}, dinner("2", 1000)]))]))]);
    read().unwrap();
    read().unwrap();
    assert_eq!((balance(), asked()), (Some(500), vec!["GET /api/groups?flat=3 HTTP/1.1".to_string(); 2]));

    // the link's owner says they are the other one now: all of it, again
    answers(vec![ok(json!([group(6, false, "bo", json!([]))])), ok(json!([group(6, true, "bo", json!([dinner("2", 1000)]))]))]);
    read().unwrap();
    assert_eq!((balance(), asked()), (Some(-500), vec!["GET /api/groups?flat=5 HTTP/1.1".to_string(), "GET /api/groups? HTTP/1.1".to_string()]));

    // down, turned away, or something else at that address: said, and what was read stays
    answers(vec![(401, json!({"error": "no"})), (404, json!({})), (200, json!({"hello": 1}))]);
    let why: Vec<String> = (0..3).map(|_| read().unwrap_err().to_string()).collect();
    assert!(why[0].contains("doesn't work any more") && why[1].contains("update it") && why[2].contains("isn't understood"), "{why:?}");
    assert!(why.iter().all(|w| !w.contains(KEY) && !w.contains(&at)));
    assert_eq!(balance(), Some(-500));
    assert!(fetch::due(&conn, now() + 31 * 60_000).is_empty(), "a server that is down is left alone longer");
    assert!(!std::fs::read_to_string(home.join("data/fetch_status.json")).unwrap().contains(KEY));

    // a change: only an expense of a group that is held, in one request, and a refusal in led's words
    let link = fetch::led::Link::parse(&format!("http://{at}/u/{KEY}")).unwrap();
    let held = BTreeMap::from([("flat".to_string(), 6)]);
    let change = |ops: Value| fetch::led::change(&link, &held, ops.as_array().unwrap()).map_err(|e| e.to_string());
    let put = json!({"op": "put_entry", "group": "flat", "entry": dinner("3", 700)});
    answers(vec![(200, json!({"groups": [], "gone": [], "refused": []})), (200, json!({"refused": [{"i": 0, "why": "Choose who paid"}]})), (401, json!({})), (502, json!({}))]);
    asked();
    assert_eq!(change(json!([put])), Ok(()));
    assert_eq!(*led.sent.lock().unwrap(), json!({"since": {"flat": 6}, "ops": [put]}));
    assert_eq!(change(json!([put])).unwrap_err(), "Choose who paid");
    assert!(change(json!([put])).unwrap_err().contains("doesn't work any more") && change(json!([put])).unwrap_err().contains("HTTP 502"));
    assert_eq!(asked(), vec!["POST /api/sync HTTP/1.1".to_string(); 4]);
    for no in [json!([]), json!([{"op": "leave", "group": "flat"}]), json!([{"op": "del_entry", "group": "other", "entry": "3"}]), json!([put, {"op": "put_group", "group": "flat"}])] {
        assert!(change(no).unwrap_err().contains("your own groups"));
    }
    assert!(asked().is_empty(), "and nothing else is even sent");

    // the test before a link is saved
    answers(vec![ok(json!([group(6, true, "bo", json!([]))]))]);
    let v = fetch::verify::test("led", &BTreeMap::from([("LED_LINK".to_string(), format!("http://{at}/u/{KEY}"))]));
    assert_eq!((v.ok, v.detail.as_str()), (true, "Ann's groups: Flat."));
    assert!(asked().iter().all(|a| a.starts_with("GET /api/groups?")));
    let _ = std::fs::remove_dir_all(&home);
}
