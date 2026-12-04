//! End-to-end checks for module resolution against real package trees.

use std::fs;

use engine_core::module_graph::{NodeModuleResolver, ResolutionError, ResolutionMode};

#[test]
fn resolves_relative_conditional_scoped_and_private_imports_from_real_package_trees() {
    let workspace =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let project = workspace.path().join("project");
    let app = project.join("src");
    let package = project.join("node_modules/@scope/dual");
    fs::create_dir_all(&app).unwrap_or_else(|error| panic!("create app: {error}"));
    fs::create_dir_all(package.join("features"))
        .unwrap_or_else(|error| panic!("create package: {error}"));
    fs::write(app.join("main.mjs"), "import './local.js'")
        .unwrap_or_else(|error| panic!("write referrer: {error}"));
    fs::write(app.join("local.js"), "export default true")
        .unwrap_or_else(|error| panic!("write local module: {error}"));
    fs::write(
        app.join("package.json"),
        r##"{"imports":{"#internal":"./local.js"}}"##,
    )
    .unwrap_or_else(|error| panic!("write app manifest: {error}"));
    fs::write(package.join("package.json"), r##"{"exports":{".":{"import":"./index.mjs","require":"./index.cjs"},"./features/*":"./features/*.js"}}"##)
        .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    fs::write(package.join("index.mjs"), "export default 'esm'")
        .unwrap_or_else(|error| panic!("write esm entry: {error}"));
    fs::write(package.join("index.cjs"), "module.exports = 'cjs'")
        .unwrap_or_else(|error| panic!("write cjs entry: {error}"));
    fs::write(package.join("features/fast.js"), "export default true")
        .unwrap_or_else(|error| panic!("write feature: {error}"));

    let importer = NodeModuleResolver::new(ResolutionMode::Import);
    let require = NodeModuleResolver::new(ResolutionMode::Require);
    assert_eq!(
        importer
            .resolve_path(&app.join("main.mjs"), "@scope/dual")
            .unwrap_or_else(|error| panic!("resolve import condition: {error}")),
        package.join("index.mjs")
    );
    assert_eq!(
        require
            .resolve_path(&app.join("main.mjs"), "@scope/dual")
            .unwrap_or_else(|error| panic!("resolve require condition: {error}")),
        package.join("index.cjs")
    );
    assert_eq!(
        importer
            .resolve_path(&app.join("main.mjs"), "@scope/dual/features/fast")
            .unwrap_or_else(|error| panic!("resolve wildcard export: {error}")),
        package.join("features/fast.js")
    );
    assert_eq!(
        importer
            .resolve_path(&app.join("main.mjs"), "#internal")
            .unwrap_or_else(|error| panic!("resolve private import: {error}")),
        app.join("local.js")
    );
    assert!(matches!(
        importer.resolve_path(&app.join("main.mjs"), "@scope/dual/internal"),
        Err(ResolutionError::BlockedExport { .. })
    ));
}

#[test]
fn root_only_export_does_not_expose_unlisted_package_subpaths() {
    let workspace =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let app = workspace.path().join("project/src");
    let package = workspace.path().join("project/node_modules/root-only");
    fs::create_dir_all(&app).unwrap_or_else(|error| panic!("create app: {error}"));
    fs::create_dir_all(&package).unwrap_or_else(|error| panic!("create package: {error}"));
    fs::write(package.join("package.json"), r#"{"exports":"./index.js"}"#)
        .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    fs::write(package.join("index.js"), "export default true")
        .unwrap_or_else(|error| panic!("write package root: {error}"));
    fs::write(package.join("internal.js"), "export default false")
        .unwrap_or_else(|error| panic!("write package internal file: {error}"));

    let resolver = NodeModuleResolver::default();
    assert_eq!(
        resolver
            .resolve_path(&app.join("main.js"), "root-only")
            .unwrap_or_else(|error| panic!("resolve exported package root: {error}")),
        package.join("index.js")
    );
    assert!(matches!(
        resolver.resolve_path(&app.join("main.js"), "root-only/internal"),
        Err(ResolutionError::BlockedExport { .. })
    ));
}

#[test]
fn selects_the_most_specific_overlapping_export_pattern() {
    let workspace =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let app = workspace.path().join("project/src");
    let package = workspace.path().join("project/node_modules/patterns");
    fs::create_dir_all(&app).unwrap_or_else(|error| panic!("create app: {error}"));
    fs::create_dir_all(package.join("generic/special"))
        .unwrap_or_else(|error| panic!("create generic export target: {error}"));
    fs::create_dir_all(package.join("specific"))
        .unwrap_or_else(|error| panic!("create specific export target: {error}"));
    fs::write(
        package.join("package.json"),
        r#"{"exports":{"./features/*":"./generic/*.js","./features/special/*":"./specific/*.js"}}"#,
    )
    .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    fs::write(
        package.join("generic/special/fast.js"),
        "export default 'generic'",
    )
    .unwrap_or_else(|error| panic!("write generic target: {error}"));
    fs::write(
        package.join("specific/fast.js"),
        "export default 'specific'",
    )
    .unwrap_or_else(|error| panic!("write specific target: {error}"));

    let resolved = NodeModuleResolver::default()
        .resolve_path(&app.join("main.js"), "patterns/features/special/fast")
        .unwrap_or_else(|error| panic!("resolve overlapping export pattern: {error}"));
    assert_eq!(resolved, package.join("specific/fast.js"));
}

#[test]
fn conditional_exports_follow_the_manifest_key_order() {
    let workspace =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let app = workspace.path().join("project/src");
    let package = workspace
        .path()
        .join("project/node_modules/ordered-conditions");
    fs::create_dir_all(&app).unwrap_or_else(|error| panic!("create app: {error}"));
    fs::create_dir_all(&package).unwrap_or_else(|error| panic!("create package: {error}"));
    fs::write(
        package.join("package.json"),
        r#"{"exports":{".":{"node":"./node.js","import":"./import.js","default":"./default.js"}}}"#,
    )
    .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    fs::write(package.join("node.js"), "export default 'node'")
        .unwrap_or_else(|error| panic!("write node target: {error}"));
    fs::write(package.join("import.js"), "export default 'import'")
        .unwrap_or_else(|error| panic!("write import target: {error}"));
    fs::write(package.join("default.js"), "export default 'default'")
        .unwrap_or_else(|error| panic!("write default target: {error}"));

    assert_eq!(
        NodeModuleResolver::new(ResolutionMode::Import)
            .resolve_path(&app.join("main.js"), "ordered-conditions")
            .unwrap_or_else(|error| panic!("resolve ordered conditions: {error}")),
        package.join("node.js")
    );
}

#[test]
fn export_arrays_try_the_next_target_when_an_earlier_target_is_missing() {
    let workspace =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let app = workspace.path().join("project/src");
    let package = workspace.path().join("project/node_modules/fallbacks");
    fs::create_dir_all(&app).unwrap_or_else(|error| panic!("create app: {error}"));
    fs::create_dir_all(&package).unwrap_or_else(|error| panic!("create package: {error}"));
    fs::write(
        package.join("package.json"),
        r#"{"exports":{".":["./missing.js","./index.js"]}}"#,
    )
    .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    fs::write(package.join("index.js"), "export default true")
        .unwrap_or_else(|error| panic!("write fallback target: {error}"));

    assert_eq!(
        NodeModuleResolver::default()
            .resolve_path(&app.join("main.js"), "fallbacks")
            .unwrap_or_else(|error| panic!("resolve fallback export: {error}")),
        package.join("index.js")
    );
}

#[test]
fn private_imports_can_resolve_to_an_external_package() {
    let workspace =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let project = workspace.path().join("project");
    let app = project.join("src");
    let dependency = project.join("node_modules/dep-pkg");
    fs::create_dir_all(&app).unwrap_or_else(|error| panic!("create app: {error}"));
    fs::create_dir_all(&dependency)
        .unwrap_or_else(|error| panic!("create mapped dependency: {error}"));
    fs::write(
        app.join("package.json"),
        r##"{"imports":{"#dep":"dep-pkg"}}"##,
    )
    .unwrap_or_else(|error| panic!("write app manifest: {error}"));
    fs::write(
        dependency.join("package.json"),
        r#"{"exports":{".":"./index.js"}}"#,
    )
    .unwrap_or_else(|error| panic!("write dependency manifest: {error}"));
    fs::write(dependency.join("index.js"), "export default true")
        .unwrap_or_else(|error| panic!("write dependency entry: {error}"));

    assert_eq!(
        NodeModuleResolver::default()
            .resolve_path(&app.join("main.js"), "#dep")
            .unwrap_or_else(|error| panic!("resolve mapped dependency: {error}")),
        dependency.join("index.js")
    );
}

#[test]
fn package_exports_targets_do_not_gain_implicit_extensions() {
    let workspace =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let app = workspace.path().join("project/src");
    let package = workspace.path().join("project/node_modules/exact-export");
    fs::create_dir_all(&app).unwrap_or_else(|error| panic!("create app: {error}"));
    fs::create_dir_all(&package).unwrap_or_else(|error| panic!("create package: {error}"));
    fs::write(
        package.join("package.json"),
        r#"{"exports":{".":"./index"}}"#,
    )
    .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    fs::write(package.join("index.js"), "export default true")
        .unwrap_or_else(|error| panic!("write extension-only file: {error}"));

    assert!(matches!(
        NodeModuleResolver::default().resolve_path(&app.join("main.js"), "exact-export"),
        Err(ResolutionError::NotFound(_))
    ));
}

#[test]
fn null_conditional_export_blocks_only_the_matching_resolution_condition() {
    let workspace =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let app = workspace.path().join("project/src");
    let package = workspace
        .path()
        .join("project/node_modules/conditional-block");
    fs::create_dir_all(&app).unwrap_or_else(|error| panic!("create app: {error}"));
    fs::create_dir_all(&package).unwrap_or_else(|error| panic!("create package: {error}"));
    fs::write(
        package.join("package.json"),
        r#"{"exports":{".":{"import":null,"default":"./index.js"}}}"#,
    )
    .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    fs::write(package.join("index.js"), "module.exports = true")
        .unwrap_or_else(|error| panic!("write default target: {error}"));

    let importer = NodeModuleResolver::new(ResolutionMode::Import);
    assert!(matches!(
        importer.resolve_path(&app.join("main.mjs"), "conditional-block"),
        Err(ResolutionError::BlockedExport { .. })
    ));
    assert_eq!(
        NodeModuleResolver::new(ResolutionMode::Require)
            .resolve_path(&app.join("main.cjs"), "conditional-block")
            .unwrap_or_else(|error| panic!("resolve default condition: {error}")),
        package.join("index.js")
    );
}

#[cfg(unix)]
#[test]
fn refuses_an_export_that_escapes_the_package_through_a_symlink() {
    let workspace =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let project = workspace.path().join("project");
    let app = project.join("src");
    let package = project.join("node_modules/escape-package");
    fs::create_dir_all(&app).unwrap_or_else(|error| panic!("create app: {error}"));
    fs::create_dir_all(&package).unwrap_or_else(|error| panic!("create package: {error}"));
    let outside = workspace.path().join("outside.js");
    fs::write(&outside, "export default false")
        .unwrap_or_else(|error| panic!("write outside file: {error}"));
    fs::write(
        package.join("package.json"),
        r#"{"exports":{"./escape":"./escape.js"}}"#,
    )
    .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    std::os::unix::fs::symlink(&outside, package.join("escape.js"))
        .unwrap_or_else(|error| panic!("create escaping symlink: {error}"));

    let resolver = NodeModuleResolver::default();
    assert!(matches!(
        resolver.resolve_path(&app.join("main.js"), "escape-package/escape"),
        Err(ResolutionError::NotFound(_))
    ));
}
