//! A settings write through the real path, answered by the demo (which
//! refuses it). A process of its own: the settings are a global.

use anser_core::user_settings::{self, Status};
use anser_core::{Bundle, client, demo};
use serde_json::json;

#[test]
fn a_write_runs_to_its_answer() {
    demo::force(true);
    user_settings::set_from_bundle(&Bundle(json!({"user_settings": {}})));
    let r = client::block_on(user_settings::put("calendar", json!({"low_balance": 1})).unwrap()).unwrap();
    assert_eq!(r.status, 403);
    assert_eq!(user_settings::status("calendar"), Some(Status::Refused(demo::NOTE.into())));
    client::block_on(user_settings::settled("calendar")).unwrap();
}
