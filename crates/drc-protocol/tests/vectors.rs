//! Compatibility vectors: every fixture under `tests/vectors/` goes through `parse_frame` and
//! `parse_hello` here. A case is `"ok"` or the exact `{code, message}` the Hub answers.

use drc_protocol::*;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

#[test]
fn every_vector_case_matches_the_rust_validator() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vectors");
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    assert_eq!(files.len(), 1, "the hello fixture, found {:?}", files);
    let mut cases = 0;
    for file in &files {
        let text = fs::read_to_string(file).unwrap();
        let doc: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        assert_eq!(doc["frameType"], json!("hello"), "{}: this crate parses the hello only", file.display());
        for case in doc["cases"].as_array().expect("cases") {
            let name = case["name"].as_str().unwrap_or("<unnamed>");
            let result = parse_frame(&case["frame"].to_string()).and_then(|frame| parse_hello(&frame).map(|_| ()));
            match (&case["expect"], result) {
                (Value::String(s), Ok(())) if s == "ok" => {}
                (Value::Object(exp), Err(e)) => {
                    assert_eq!(e.code.as_str(), exp["code"].as_str().unwrap(), "{} :: {name} code", file.display());
                    assert_eq!(e.message, exp["message"].as_str().unwrap(), "{} :: {name} message", file.display());
                }
                (expected, got) => panic!("{} :: {name}: expected {expected}, got {got:?}", file.display()),
            }
            cases += 1;
        }
    }
    assert!(cases >= 8, "only {cases} vector cases");
}
