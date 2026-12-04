//! End-to-end checks for system properties and URL resolution.

use node_compat::{os, path, url};

#[test]
fn reports_current_platform_and_resolves_registry_archive_urls() {
    assert!(
        [
            "win32",
            "darwin",
            "linux",
            "freebsd",
            "openbsd",
            "netbsd",
            "dragonfly",
            "android",
            "sunos",
            "unknown"
        ]
        .contains(&os::platform())
    );
    assert!(!os::architecture().is_empty());
    assert!(["LE", "BE"].contains(&os::endianness()));
    assert!(os::temporary_directory().is_dir());
    assert!(os::available_parallelism().is_ok_and(|count| count > 0));

    assert_eq!(path::basename("packages/demo/index.js", None), "index.js");
    assert_eq!(
        path::basename("packages/demo/index.js", Some(".js")),
        "index"
    );
    assert_eq!(path::dirname("packages/demo/index.js"), "packages/demo");
    assert_eq!(path::extname("archive.tar.gz"), ".gz");
    assert_eq!(path::extname(".npmrc"), "");
    assert_eq!(path::normalize(""), ".");
    assert_eq!(path::normalize("src/../index.js"), "index.js");
    assert!(path::is_absolute(
        os::temporary_directory().to_string_lossy().as_ref()
    ));
    let working_directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary path workspace: {error}"));
    assert_eq!(
        path::resolve(working_directory.path(), ["src", "..", "index.js"]),
        working_directory.path().join("index.js")
    );
    let from = working_directory.path().join("src");
    let to = working_directory.path().join("test/index.js");
    assert_eq!(
        path::relative(&from, &to).unwrap_or_else(|error| panic!("relative path: {error}")),
        std::path::PathBuf::from("../test/index.js")
    );
    let parsed = path::parse("packages/demo/index.mjs");
    assert_eq!(parsed.dir, "packages/demo");
    assert_eq!(parsed.base, "index.mjs");
    assert_eq!(parsed.ext, ".mjs");
    assert_eq!(parsed.name, "index");
    assert_eq!(path::format(&parsed), "packages/demo/index.mjs");

    let archive = url::parse(
        "../demo-1.0.0.tgz?token=x#payload",
        Some("https://registry.example/api/packages/"),
    )
    .unwrap_or_else(|error| panic!("resolve package archive URL: {error}"));
    assert_eq!(archive.scheme(), "https");
    assert_eq!(archive.host_str(), Some("registry.example"));
    assert_eq!(archive.path(), "/api/demo-1.0.0.tgz");
    assert_eq!(archive.query(), Some("token=x"));
    assert_eq!(archive.fragment(), Some("payload"));
}

#[test]
fn converts_file_urls_and_paths_with_url_encoding() {
    let workspace =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let path = workspace.path().join("package #1/index file.js");
    std::fs::create_dir_all(path.parent().unwrap_or_else(|| panic!("path parent")))
        .unwrap_or_else(|error| panic!("create package path: {error}"));
    let file_url = url::path_to_file_url(&path)
        .unwrap_or_else(|error| panic!("convert path to file URL: {error}"));
    assert!(file_url.as_str().contains("%20"));
    assert!(file_url.as_str().contains("%23"));
    assert_eq!(
        url::file_url_to_path(&file_url)
            .unwrap_or_else(|error| panic!("convert file URL: {error}")),
        path
    );
}

#[test]
fn file_url_conversion_rejects_non_file_schemes() {
    let parsed = url::parse("https://example.test/package", None)
        .unwrap_or_else(|error| panic!("parse URL: {error}"));
    assert!(matches!(
        url::file_url_to_path(&parsed),
        Err(url::UrlConversionError::NotFileScheme)
    ));
}
