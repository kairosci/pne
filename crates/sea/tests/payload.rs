#![allow(missing_docs)]

use sea::bootstrap;
use sea::format::{MAGIC, Payload, PayloadFile, TRAILER_LEN, VERSION};
use std::io::Write;

fn payload() -> Payload {
    Payload::new(
        "app/main.js".to_owned(),
        vec![
            PayloadFile {
                path: "app/main.js".to_owned(),
                contents: b"console.log('sea');".to_vec(),
                executable: false,
            },
            PayloadFile {
                path: "app/helper.js".to_owned(),
                contents: b"export const value = 3;".to_vec(),
                executable: false,
            },
        ],
    )
    .unwrap_or_else(|error| panic!("valid payload: {error}"))
}

fn write_payload(encoded: &[u8]) -> tempfile::NamedTempFile {
    let mut file =
        tempfile::NamedTempFile::new().unwrap_or_else(|error| panic!("temporary file: {error}"));
    file.write_all(encoded)
        .unwrap_or_else(|error| panic!("write payload: {error}"));
    file
}

#[test]
fn payload_round_trips_and_extracts_its_files() {
    let encoded = payload()
        .encode()
        .unwrap_or_else(|error| panic!("encode payload: {error}"));
    let file = write_payload(&encoded);
    let parsed = Payload::read_from_path(file.path())
        .unwrap_or_else(|error| panic!("read payload: {error}"))
        .unwrap_or_else(|| panic!("payload trailer was not found"));
    assert_eq!(parsed.entry_path(), "app/main.js");
    assert_eq!(parsed.file_count(), 2);
    assert_eq!(
        parsed
            .entries()
            .map(|entry| (entry.path, entry.contents))
            .collect::<Vec<_>>(),
        vec![
            ("app/main.js", b"console.log('sea');".as_slice()),
            ("app/helper.js", b"export const value = 3;".as_slice()),
        ]
    );

    let extracted = bootstrap::extract(parsed).unwrap_or_else(|error| panic!("extract: {error}"));
    assert_eq!(
        std::fs::read_to_string(extracted.entry())
            .unwrap_or_else(|error| panic!("read extracted entry: {error}")),
        "console.log('sea');"
    );
    assert_eq!(
        std::fs::read_to_string(extracted.directory().join("app/helper.js"))
            .unwrap_or_else(|error| panic!("read extracted helper: {error}")),
        "export const value = 3;"
    );
}

#[test]
fn a_file_without_a_payload_is_not_detected() {
    let file = write_payload(b"plain executable contents");
    assert!(
        Payload::read_from_path(file.path())
            .unwrap_or_else(|error| panic!("detect payload: {error}"))
            .is_none()
    );
}

#[test]
fn unsafe_paths_are_rejected_when_building() {
    let error = Payload::new(
        "../escape.js".to_owned(),
        vec![PayloadFile {
            path: "../escape.js".to_owned(),
            contents: Vec::new(),
            executable: false,
        }],
    )
    .err()
    .unwrap_or_else(|| panic!("unsafe path was accepted"));
    assert!(error.to_string().contains("unsafe path"));
}

#[test]
fn a_missing_entry_is_rejected_when_building() {
    let error = Payload::new(
        "app/missing.js".to_owned(),
        vec![PayloadFile {
            path: "app/main.js".to_owned(),
            contents: Vec::new(),
            executable: false,
        }],
    )
    .err()
    .unwrap_or_else(|| panic!("missing entry was accepted"));
    assert!(error.to_string().contains("missing its entry"));
}

#[test]
fn a_changed_checksum_is_rejected() {
    let mut encoded = payload()
        .encode()
        .unwrap_or_else(|error| panic!("encode payload: {error}"));
    encoded[0] ^= 0xff;
    let file = write_payload(&encoded);
    let error = Payload::read_from_path(file.path())
        .err()
        .unwrap_or_else(|| panic!("corrupt payload was accepted"));
    assert!(error.to_string().contains("checksum"));
}

#[test]
fn a_truncated_length_is_rejected() {
    let mut encoded = payload()
        .encode()
        .unwrap_or_else(|error| panic!("encode payload: {error}"));
    let trailer_start = encoded.len() - TRAILER_LEN;
    let data_start = trailer_start + MAGIC.len() + 4 + 8;
    let inflated = payload().data_len() as u64 + 1;
    encoded[data_start..data_start + 8].copy_from_slice(&inflated.to_le_bytes());
    let file = write_payload(&encoded);
    let error = Payload::read_from_path(file.path())
        .err()
        .unwrap_or_else(|| panic!("truncated payload was accepted"));
    assert!(error.to_string().contains("truncated"));
}

#[test]
fn an_unknown_version_is_rejected() {
    let mut encoded = payload()
        .encode()
        .unwrap_or_else(|error| panic!("encode payload: {error}"));
    let version_start = encoded.len() - TRAILER_LEN + MAGIC.len();
    encoded[version_start..version_start + 4].copy_from_slice(&(VERSION + 1).to_le_bytes());
    let file = write_payload(&encoded);
    let error = Payload::read_from_path(file.path())
        .err()
        .unwrap_or_else(|| panic!("unknown version was accepted"));
    assert!(error.to_string().contains("unsupported"));
}
