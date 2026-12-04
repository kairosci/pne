//! End-to-end package archive installation scenarios.

use cas::integrity::IntegrityHash;
use cas::link::{CopyFallbackStrategy, HardlinkStrategy, ReflinkStrategy, link_with_fallback};
use cas::store::{StoreConfig, StoreReader};
use cas::transaction::StoreTransaction;
use engine_core::module_graph::{NodeModuleResolver, ResolutionMode};
use lockfile::graph::LockfileGraph;
use tarball::{TarballFormat, TarballStreamProcessor};

fn tar_archive() -> Vec<u8> {
    let mut archive = tar::Builder::new(Vec::new());
    let package = br#"{"name":"demo","version":"1.0.0","exports":{".":{"import":"./index.mjs","require":"./index.cjs","default":"./index.js"},"./features/*":"./features/*.js","./escape":"./escape.js"}}"#;
    let esm_source = b"export default 'installed esm';";
    let cjs_source = b"module.exports = 'installed cjs';";
    let default_source = b"export default 'default branch';";
    let feature_source = b"export const feature = true;";
    for (path, content) in [
        ("package/package.json", package.as_slice()),
        ("package/index.mjs", esm_source.as_slice()),
        ("package/alias.mjs", esm_source.as_slice()),
        ("package/index.cjs", cjs_source.as_slice()),
        ("package/index.js", default_source.as_slice()),
        ("package/features/tool.js", feature_source.as_slice()),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        archive
            .append_data(&mut header, path, content)
            .unwrap_or_else(|error| panic!("archive entry: {error}"));
    }
    archive
        .into_inner()
        .unwrap_or_else(|error| panic!("archive finalize: {error}"))
}

fn compressed_tar(format: TarballFormat, tar_bytes: &[u8]) -> Vec<u8> {
    match format {
        TarballFormat::Gzip => {
            let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            let mut encoder = encoder;
            std::io::Write::write_all(&mut encoder, tar_bytes)
                .unwrap_or_else(|error| panic!("gzip write: {error}"));
            encoder
                .finish()
                .unwrap_or_else(|error| panic!("gzip finish: {error}"))
        }
        TarballFormat::Zstandard => zstd::stream::encode_all(tar_bytes, 1)
            .unwrap_or_else(|error| panic!("zstd encode: {error}")),
    }
}

fn gzip_fragment(contents: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut encoder, contents)
        .unwrap_or_else(|error| panic!("write gzip member: {error}"));
    encoder
        .finish()
        .unwrap_or_else(|error| panic!("finish gzip member: {error}"))
}

#[test]
fn reads_all_concatenated_gzip_members_and_verifies_the_complete_stream() {
    let archive = tar_archive();
    let boundary = archive.len() / 2;
    let mut compressed = gzip_fragment(&archive[..boundary]);
    compressed.extend(gzip_fragment(&archive[boundary..]));
    let expected = IntegrityHash::sha512(&compressed);
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let config = StoreConfig::builder(directory.path().join("store"))
        .shard_width(2)
        .build()
        .unwrap_or_else(|error| panic!("store config: {error}"));
    let mut transaction = StoreTransaction::begin(config)
        .unwrap_or_else(|error| panic!("start transaction: {error}"));
    let files = TarballStreamProcessor::new(TarballFormat::Gzip, Some(expected))
        .ingest(compressed.as_slice(), &mut transaction)
        .unwrap_or_else(|error| panic!("ingest concatenated gzip stream: {error}"));
    assert_eq!(files.len(), 6);
}

#[test]
fn installs_compressed_package_and_matches_lockfile_end_to_end() {
    let raw_archive = tar_archive();
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));

    for format in [TarballFormat::Gzip, TarballFormat::Zstandard] {
        let compressed = compressed_tar(format, &raw_archive);
        let expected = IntegrityHash::sha512(&compressed);
        let lockfile_source = format!(
            "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      demo:\n        specifier: 1.0.0\n        version: 1.0.0\npackages:\n  demo@1.0.0:\n    resolution:\n      integrity: '{}'\n  dependency@2.3.4:\n    resolution:\n      integrity: '{}'\nsnapshots:\n  demo@1.0.0:\n    dependencies:\n      dependency: 2.3.4\n  dependency@2.3.4: {{}}\n",
            expected, expected
        );
        let graph = LockfileGraph::parse(&lockfile_source)
            .unwrap_or_else(|error| panic!("parse lockfile: {error}"));
        assert_eq!(graph.package_count(), 2);
        assert_eq!(
            graph
                .importer_dependencies(".")
                .map(|dependencies| dependencies.collect::<Vec<_>>()),
            Some(vec!["demo@1.0.0"])
        );
        assert_eq!(
            graph.resolve_importer_dependency(".", "demo"),
            Some("demo@1.0.0")
        );
        assert_eq!(
            graph
                .dependencies("demo@1.0.0")
                .map(|dependencies| dependencies.collect::<Vec<_>>()),
            Some(vec!["dependency@2.3.4"])
        );
        assert_eq!(
            graph.resolve_package_dependency("demo@1.0.0", "dependency"),
            Some("dependency@2.3.4")
        );
        assert_eq!(
            graph
                .install_order(".")
                .unwrap_or_else(|error| panic!("resolve importer package graph: {error}")),
            ["dependency@2.3.4", "demo@1.0.0"]
        );
        assert_eq!(graph.package_integrity("demo@1.0.0"), Some(&expected));
        let serialized_lockfile = graph.to_yaml();
        let graph = LockfileGraph::parse(&serialized_lockfile)
            .unwrap_or_else(|error| panic!("reparse lockfile: {error}"));
        assert_eq!(graph.package_integrity("demo@1.0.0"), Some(&expected));
        let config = StoreConfig::builder(directory.path().join(format!("{:?}", format)))
            .shard_width(2)
            .build()
            .unwrap_or_else(|error| panic!("store config: {error}"));
        let mut transaction = StoreTransaction::begin(config.clone())
            .unwrap_or_else(|error| panic!("transaction: {error}"));
        let processor = TarballStreamProcessor::new(format, Some(expected));
        let files = processor
            .ingest(compressed.as_slice(), &mut transaction)
            .unwrap_or_else(|error| panic!("archive ingestion: {error}"));
        assert_eq!(files.len(), 6);
        let package_metadata = files
            .iter()
            .find(|file| file.path == "package/package.json")
            .unwrap_or_else(|| panic!("package metadata member"));
        let published = transaction
            .commit()
            .unwrap_or_else(|error| panic!("publish package: {error}"));
        let metadata_path = config.path_for(package_metadata.address);
        assert!(published.contains(&metadata_path));
        assert_eq!(published.len(), 5);
        let esm_file = files
            .iter()
            .find(|file| file.path == "package/index.mjs")
            .unwrap_or_else(|| panic!("ESM member"));
        let alias_file = files
            .iter()
            .find(|file| file.path == "package/alias.mjs")
            .unwrap_or_else(|| panic!("duplicate ESM member"));
        assert_eq!(esm_file.address, alias_file.address);
        let mut metadata_blob = StoreReader::new(config.clone())
            .open(package_metadata.address)
            .unwrap_or_else(|error| panic!("open installed metadata: {error}"));
        let mut metadata = Vec::new();
        std::io::Read::read_to_end(&mut metadata_blob, &mut metadata)
            .unwrap_or_else(|error| panic!("read installed metadata: {error}"));
        let manifest: serde_json::Value = serde_json::from_slice(&metadata)
            .unwrap_or_else(|error| panic!("parse installed metadata: {error}"));
        assert_eq!(manifest["name"], "demo");
        assert_eq!(manifest["version"], "1.0.0");
        let project = directory.path().join(format!("project-{:?}", format));
        let package_root = project.join("node_modules/demo");
        for file in &files {
            let relative = file
                .path
                .strip_prefix("package/")
                .unwrap_or_else(|| panic!("package-relative archive path"));
            let destination = package_root.join(relative);
            std::fs::create_dir_all(
                destination
                    .parent()
                    .unwrap_or_else(|| panic!("linked parent")),
            )
            .unwrap_or_else(|error| panic!("create package tree: {error}"));
            let source = config.path_for(file.address);
            link_with_fallback(
                &source,
                &destination,
                &[&ReflinkStrategy, &HardlinkStrategy, &CopyFallbackStrategy],
            )
            .unwrap_or_else(|error| panic!("link package file: {error}"));
        }
        let referrer = project.join("src/main.js");
        std::fs::create_dir_all(
            referrer
                .parent()
                .unwrap_or_else(|| panic!("project source directory")),
        )
        .unwrap_or_else(|error| panic!("create project source directory: {error}"));
        std::fs::write(&referrer, "import demo from 'demo';")
            .unwrap_or_else(|error| panic!("create project entry: {error}"));
        std::fs::write(
            project.join("package.json"),
            r##"{"imports":{"#shared":"./src/shared.js"}}"##,
        )
        .unwrap_or_else(|error| panic!("create project manifest: {error}"));
        std::fs::write(project.join("src/shared.js"), "export const shared = true;")
            .unwrap_or_else(|error| panic!("create package import target: {error}"));
        let import_resolved = NodeModuleResolver::default()
            .resolve_path(&referrer, "#shared")
            .unwrap_or_else(|error| panic!("resolve package imports mapping: {error}"));
        assert_eq!(import_resolved, project.join("src/shared.js"));
        let esm_resolved = NodeModuleResolver::default()
            .resolve_path(&referrer, "demo")
            .unwrap_or_else(|error| panic!("resolve ESM package export: {error}"));
        assert_eq!(esm_resolved, package_root.join("index.mjs"));
        assert_eq!(
            std::fs::read_to_string(esm_resolved)
                .unwrap_or_else(|error| panic!("read resolved ESM module: {error}")),
            "export default 'installed esm';"
        );
        let cjs_resolved = NodeModuleResolver::new(ResolutionMode::Require)
            .resolve_path(&referrer, "demo")
            .unwrap_or_else(|error| panic!("resolve CommonJS package export: {error}"));
        assert_eq!(cjs_resolved, package_root.join("index.cjs"));
        assert_eq!(
            std::fs::read_to_string(cjs_resolved)
                .unwrap_or_else(|error| panic!("read resolved CommonJS module: {error}")),
            "module.exports = 'installed cjs';"
        );
        let feature_resolved = NodeModuleResolver::default()
            .resolve_path(&referrer, "demo/features/tool")
            .unwrap_or_else(|error| panic!("resolve exported package feature: {error}"));
        assert_eq!(feature_resolved, package_root.join("features/tool.js"));
        assert_eq!(
            std::fs::read_to_string(feature_resolved)
                .unwrap_or_else(|error| panic!("read exported package feature: {error}")),
            "export const feature = true;"
        );
        #[cfg(unix)]
        {
            let outside = project.join("outside.js");
            std::fs::write(&outside, "export const outside = true;")
                .unwrap_or_else(|error| panic!("create external module: {error}"));
            std::os::unix::fs::symlink(&outside, package_root.join("escape.js"))
                .unwrap_or_else(|error| panic!("create package escape symlink: {error}"));
            assert!(
                NodeModuleResolver::default()
                    .resolve_path(&referrer, "demo/escape")
                    .is_err()
            );
        }
    }
}

#[test]
fn rejects_tampered_and_traversing_archives_without_publishing_files() {
    let compressed = compressed_tar(TarballFormat::Gzip, &tar_archive());
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let config = StoreConfig::new(directory.path(), 2)
        .unwrap_or_else(|error| panic!("store config: {error}"));
    let mut transaction = StoreTransaction::begin(config.clone())
        .unwrap_or_else(|error| panic!("transaction: {error}"));
    let wrong_integrity = IntegrityHash::sha512(b"different package payload");
    let processor = TarballStreamProcessor::new(TarballFormat::Gzip, Some(wrong_integrity));
    assert!(
        processor
            .ingest(compressed.as_slice(), &mut transaction)
            .is_err()
    );
    let aborted = transaction
        .commit()
        .unwrap_or_else(|error| panic!("commit aborted transaction: {error}"));
    assert!(aborted.is_empty());
    assert_eq!(
        std::fs::read_dir(directory.path())
            .map(|entries| entries.count())
            .unwrap_or_else(|error| panic!("store listing: {error}")),
        0
    );

    let mut malicious = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(4);
    header.set_mode(0o644);
    header.as_mut_bytes()[..9].copy_from_slice(b"../escape");
    header.set_cksum();
    malicious
        .append(&header, b"evil".as_slice())
        .unwrap_or_else(|error| panic!("malicious archive entry: {error}"));
    let malicious_tar = malicious
        .into_inner()
        .unwrap_or_else(|error| panic!("malicious archive finalize: {error}"));
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut encoder, &malicious_tar)
        .unwrap_or_else(|error| panic!("malicious gzip write: {error}"));
    let malicious_stream = encoder
        .finish()
        .unwrap_or_else(|error| panic!("malicious gzip finish: {error}"));
    let mut transaction = StoreTransaction::begin(config.clone())
        .unwrap_or_else(|error| panic!("malicious transaction: {error}"));
    let processor = TarballStreamProcessor::new(TarballFormat::Gzip, None);
    assert!(
        processor
            .ingest(malicious_stream.as_slice(), &mut transaction)
            .is_err()
    );
    let aborted = transaction
        .commit()
        .unwrap_or_else(|error| panic!("commit aborted transaction: {error}"));
    assert!(aborted.is_empty());
    assert_eq!(
        std::fs::read_dir(directory.path())
            .map(|entries| entries.count())
            .unwrap_or_else(|error| panic!("store listing: {error}")),
        0
    );
}
