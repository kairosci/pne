//! End-to-end filesystem behavior for ordered package link fallbacks.

use cas::link::{CopyFallbackStrategy, HardlinkStrategy, link_with_fallback};

#[test]
fn copy_fallback_does_not_overwrite_an_existing_destination() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let source = directory.path().join("source");
    let destination = directory.path().join("destination");
    std::fs::write(&source, b"new package contents")
        .unwrap_or_else(|error| panic!("write source: {error}"));
    std::fs::write(&destination, b"existing project contents")
        .unwrap_or_else(|error| panic!("write destination: {error}"));

    assert!(
        link_with_fallback(
            &source,
            &destination,
            &[&HardlinkStrategy, &CopyFallbackStrategy],
        )
        .is_err()
    );
    assert_eq!(
        std::fs::read(&destination)
            .unwrap_or_else(|error| panic!("read existing destination: {error}")),
        b"existing project contents"
    );
}

#[test]
fn copy_fallback_preserves_read_only_file_permissions() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let source = directory.path().join("source");
    let destination = directory.path().join("destination");
    std::fs::write(&source, b"immutable package contents")
        .unwrap_or_else(|error| panic!("write source: {error}"));
    let mut permissions = std::fs::metadata(&source)
        .unwrap_or_else(|error| panic!("read source permissions: {error}"))
        .permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&source, permissions)
        .unwrap_or_else(|error| panic!("set source read-only: {error}"));

    link_with_fallback(&source, &destination, &[&CopyFallbackStrategy])
        .unwrap_or_else(|error| panic!("copy package file: {error}"));
    assert!(
        std::fs::metadata(destination)
            .unwrap_or_else(|error| panic!("read destination permissions: {error}"))
            .permissions()
            .readonly()
    );
}
