use crate::common::{installed, shipped};
use agent_model_local::models::{
    ensure_tables, loaded_by_app, measured, note_loaded, note_unloaded, record_measured, Loaded,
};
use std::collections::HashSet;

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

#[test]
fn the_tags_the_app_loaded_are_remembered_until_they_are_unloaded() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    note_loaded(&conn, "early:1b", 1);
    assert!(
        loaded_by_app(&conn).is_empty() && measured(&conn).is_empty(),
        "nothing is known before the tables exist"
    );

    ensure_tables(&conn).unwrap();
    note_loaded(&conn, "a:1b", 1);
    note_loaded(&conn, "b:1b", 2);
    note_loaded(&conn, "a:1b", 3);
    let both: HashSet<String> = ["a:1b".to_string(), "b:1b".to_string()].into();
    assert_eq!(loaded_by_app(&conn), both);

    note_unloaded(&conn, "a:1b");
    note_unloaded(&conn, "never-loaded:1b");
    let one: HashSet<String> = ["b:1b".to_string()].into();
    assert_eq!(loaded_by_app(&conn), one);
}

#[test]
fn only_a_loaded_model_with_a_size_and_a_context_is_measured() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    ensure_tables(&conn).unwrap();
    let copy = |tag: &str, size: u64, context: Option<u64>| Loaded {
        tag: tag.into(),
        size,
        size_vram: None,
        context,
        expires_at: None,
    };

    let loaded = [
        copy("contextless:1b", 5, None),
        copy("sizeless:1b", 0, Some(4096)),
        copy("unlisted:1b", 7, Some(4096)),
    ];
    let new = record_measured(&conn, &[], &loaded, None, 1).unwrap();
    assert_eq!(new, vec![("unlisted:1b".to_string(), 4096, 7)]);

    // A size that changed replaces the one recorded.
    let grown = [copy("unlisted:1b", 9, Some(4096))];
    let new = record_measured(&conn, &[], &grown, Some("0.34.2"), 2).unwrap();
    assert_eq!(new, vec![("unlisted:1b".to_string(), 4096, 9)]);
    assert_eq!(measured(&conn).len(), 1);
    assert_eq!(measured(&conn)[&("unlisted:1b".to_string(), 4096)], 9);
}
