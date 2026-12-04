//! Stress test for multi-importer lockfile parsing and resolution.

use std::fmt::Write as _;

use lockfile::graph::LockfileGraph;

#[test]
fn merges_multiple_yaml_documents_for_legacy_lockfiles() {
    let source = "---\nimporters: { .: {dependencies: {dep: {specifier: 1.0.0, version: 1.0.0}}}}\n---\npackages: { 'dep@1.0.0': {} }\n";
    let graph = LockfileGraph::parse(source)
        .unwrap_or_else(|error| panic!("parse multi-document lockfile: {error}"));

    assert_eq!(graph.package_count(), 1);
    assert_eq!(graph.importer_keys().count(), 1);
    assert_eq!(
        graph.resolve_importer_dependency(".", "dep"),
        Some("dep@1.0.0")
    );
}

#[test]
fn parses_and_resolves_a_large_multi_importer_workspace() {
    let source = generated_lockfile(1_000, 20, 128);
    let graph = LockfileGraph::parse(&source)
        .unwrap_or_else(|error| panic!("parse synthetic workspace lockfile: {error}"));

    assert_eq!(graph.package_count(), 128);
    assert_eq!(graph.importer_keys().count(), 1_000);

    for importer in 0..1_000 {
        let key = format!("packages/workspace-{importer:04}");
        let first_dependency = (importer * 13) % 128;
        let name = format!("dep-{first_dependency:04}");
        assert_eq!(
            graph.resolve_importer_dependency(&key, &name),
            Some(format!("{name}@1.0.0").as_str())
        );
        assert_eq!(
            graph
                .install_order(&key)
                .unwrap_or_else(|error| panic!("resolve {key}: {error}"))
                .len(),
            20
        );
    }
}

#[test]
fn parses_large_workspace_beyond_default_yaml_node_budget() {
    let source = generated_lockfile(5_000, 20, 256);
    let graph = LockfileGraph::parse(&source)
        .unwrap_or_else(|error| panic!("parse 5,000-importer workspace lockfile: {error}"));

    assert_eq!(graph.package_count(), 256);
    assert_eq!(graph.importer_keys().count(), 5_000);
}

fn generated_lockfile(importers: usize, dependencies: usize, packages: usize) -> String {
    let mut source = String::new();
    source.push_str("lockfileVersion: '9.0'\nimporters:\n");
    for importer in 0..importers {
        writeln!(source, "  packages/workspace-{importer:04}:").unwrap_or_else(|error| {
            panic!("write importer key: {error}");
        });
        source.push_str("    dependencies:\n");
        for dependency in 0..dependencies {
            let package = (importer * 13 + dependency) % packages;
            writeln!(
                source,
                "      dep-{package:04}: {{specifier: 1.0.0, version: 1.0.0}}"
            )
            .unwrap_or_else(|error| panic!("write importer dependency: {error}"));
        }
    }
    source.push_str("packages:\n");
    for package in 0..packages {
        writeln!(source, "  dep-{package:04}@1.0.0: {{}}").unwrap_or_else(|error| {
            panic!("write package record: {error}");
        });
    }
    source
}
