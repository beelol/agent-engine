mod common;

use agent_model_local::models::{ensure_tables, measured, record_measured, Loaded};
use common::{installed, shipped};

#[test]
fn measured_sizes_are_recorded_under_the_base_tag() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    ensure_tables(&conn).unwrap();
    let cat = shipped();
    let e = cat.iter().find(|e| e.tag == "qwen3-coder:30b").unwrap();
    let models = vec![installed("qwen3-coder:30b-64k", e)];
    let loaded = [Loaded {
        tag: "qwen3-coder:30b-64k".into(),
        size: 25_411_736_042,
        size_vram: Some(25_411_736_042),
        context: Some(65536),
        expires_at: None,
    }];
    let new = record_measured(&conn, &models, &loaded, Some("0.34.2"), 1).unwrap();
    assert_eq!(
        new,
        vec![("qwen3-coder:30b".to_string(), 65536, 25_411_736_042)]
    );
    assert!(
        record_measured(&conn, &models, &loaded, Some("0.34.2"), 2)
            .unwrap()
            .is_empty(),
        "the same number is not recorded twice"
    );
    assert_eq!(
        measured(&conn)[&("qwen3-coder:30b".to_string(), 65536)],
        25_411_736_042
    );
}
