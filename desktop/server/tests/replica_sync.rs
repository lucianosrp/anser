//! Exercise the real desktop HTTP client in an isolated profile.
use anser_core::{cache, sync};
use std::time::Duration;
use tiny_http::{Response, Server};

#[test]
fn conditional_pull_and_rejected_snapshot() {
    let server = Server::http("127.0.0.1:0").unwrap();
    let dir = std::env::temp_dir().join(format!("anser-pull-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    std::env::set_var("ANSER_DESKTOP_DATA", dir.join("data"));
    std::env::set_var("ANSER_DESKTOP_SERVER_FILE", dir.join("server"));
    std::env::set_var("ANSER_SERVER", format!("http://{}", server.server_addr()));
    std::env::set_var("ANSER_TOKEN", "test-token");
    let mut conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE bank_transactions(source, txn_date)")
        .unwrap();
    let db = conn.serialize("main").unwrap().to_vec();
    let image = db.clone();
    let worker = std::thread::spawn(move || {
        let mut round = 0;
        loop {
            let req = server
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .unwrap();
            let authenticated = req.headers().iter().any(|h| h.field.equiv("Authorization"));
            assert_eq!(authenticated, req.url() != "/healthz");
            let reply = match req.url() {
                "/healthz" => Response::from_data(b"ok".to_vec()),
                "/api/export.json" => {
                    round += 1;
                    Response::from_data(format!(r#"{{"version":1,"round":{round}}}"#))
                }
                "/api/db.sqlite" => {
                    let tag = req
                        .headers()
                        .iter()
                        .find(|h| h.field.equiv("If-None-Match"));
                    if round == 1 {
                        assert!(tag.is_none());
                        Response::from_data(image.clone())
                    } else {
                        assert_eq!(tag.unwrap().value.as_str(), sync::snapshot_tag(&image));
                        if round == 3 {
                            req.respond(Response::from_data(image[..100].to_vec()))
                                .unwrap();
                            break;
                        }
                        Response::from_data(Vec::new()).with_status_code(304)
                    }
                }
                "/api/profile/avatar" => Response::from_data(Vec::new()).with_status_code(404),
                other => panic!("unexpected URL {other}"),
            };
            req.respond(reply).unwrap();
        }
    });
    sync::healthz(&cache::server_url()).unwrap();
    assert_eq!(sync::pull().unwrap().db_bytes, db.len());
    assert_eq!(sync::pull().unwrap().db_bytes, 0);
    assert!(sync::pull().is_err());
    worker.join().unwrap();
    assert_eq!(std::fs::read(cache::db_path()).unwrap(), db);
    assert_eq!(
        std::fs::read(cache::bundle_path()).unwrap(),
        br#"{"version":1,"round":2}"#
    );
    std::fs::remove_dir_all(dir).unwrap();
}
