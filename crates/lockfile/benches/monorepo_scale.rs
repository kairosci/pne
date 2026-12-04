//! Criterion benchmarks for large pnpm workspace lockfiles.

use std::fmt::Write as _;
use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use lockfile::graph::LockfileGraph;

fn monorepo_lockfile_parse(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("pnpm_lockfile_parse");
    for importers in [250, 1_000, 5_000] {
        let source = generated_lockfile(importers, 20, 256);
        group.bench_function(
            format!("{importers}_importers_20_edges_each"),
            |benchmark| {
                benchmark.iter(|| {
                    let graph = LockfileGraph::parse(black_box(&source))
                        .unwrap_or_else(|error| panic!("parse synthetic lockfile: {error}"));
                    black_box((graph.package_count(), graph.importer_keys().count()));
                });
            },
        );
    }
    group.finish();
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

criterion_group!(benches, monorepo_lockfile_parse);
criterion_main!(benches);
