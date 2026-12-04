//! End-to-end tests for installing package archives through the PNE executable.

use std::io::Write;
use std::process::{Command, Stdio};

use cas::address::ContentAddress;
use cas::integrity::IntegrityHash;
use cas::store::StoreConfig;

fn pne_command() -> Command {
    pne_command_with_shard_width("2")
}

fn pne_command_with_shard_width(width: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_pne"));
    command.env("PNE_CAS_SHARD_WIDTH", width);
    command
}

#[test]
fn install_requires_an_explicit_store_shard_width() {
    let integrity = IntegrityHash::sha512(b"archive").to_string();
    let output = Command::new(env!("CARGO_BIN_EXE_pne"))
        .args([
            "install-tarball",
            "archive.tgz",
            integrity.as_str(),
            "store",
            "package",
        ])
        .env_remove("PNE_CAS_SHARD_WIDTH")
        .output()
        .unwrap_or_else(|error| panic!("run PNE without store configuration: {error}"));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("PNE_CAS_SHARD_WIDTH"));
}

#[test]
fn install_rejects_an_invalid_store_shard_width() {
    let integrity = IntegrityHash::sha512(b"archive").to_string();
    for (width, expected_error) in [("0", "outside 1..=16"), ("wide", "not a valid integer")] {
        let output = Command::new(env!("CARGO_BIN_EXE_pne"))
            .args([
                "install-tarball",
                "archive.tgz",
                integrity.as_str(),
                "store",
                "package",
            ])
            .env("PNE_CAS_SHARD_WIDTH", width)
            .output()
            .unwrap_or_else(|error| panic!("run PNE with invalid store configuration: {error}"));
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(expected_error));
    }
}

fn gzip_package() -> Vec<u8> {
    let install_script = if cfg!(windows) {
        "if not exist phase.txt exit /b 9"
    } else {
        "test -f phase.txt"
    };
    gzip_package_with_script(install_script)
}

fn gzip_package_with_script(install_script: &str) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    let preinstall_script = if cfg!(windows) {
        "echo preinstall>phase.txt"
    } else {
        "printf preinstall > phase.txt"
    };
    let postinstall_script = if cfg!(windows) {
        "echo %npm_package_name%:%npm_lifecycle_event%>generated.txt"
    } else {
        "printf $npm_package_name:$npm_lifecycle_event > generated.txt"
    };
    let package_metadata = format!(
        "{{\"name\":\"demo\",\"version\":\"1.0.0\",\"scripts\":{{\"preinstall\":\"{preinstall_script}\",\"install\":\"{install_script}\",\"postinstall\":\"{postinstall_script}\"}}}}"
    );
    let entries: [(&str, &[u8], u32); 2] = [
        (
            "package/index.cjs",
            b"module.exports = 'installed through pne';",
            0o644,
        ),
        ("package/bin/tool", b"#!/bin/sh\necho installed\n", 0o755),
    ];
    for (path, contents, mode) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(contents.len() as u64);
        header.set_mode(mode);
        header.set_cksum();
        tar.append_data(&mut header, path, contents)
            .unwrap_or_else(|error| panic!("archive package file: {error}"));
    }
    let mut metadata_header = tar::Header::new_gnu();
    metadata_header.set_size(package_metadata.len() as u64);
    metadata_header.set_mode(0o644);
    metadata_header.set_cksum();
    tar.append_data(
        &mut metadata_header,
        "package/package.json",
        package_metadata.as_bytes(),
    )
    .unwrap_or_else(|error| panic!("archive package metadata: {error}"));
    let tar_bytes = tar
        .into_inner()
        .unwrap_or_else(|error| panic!("archive finalize: {error}"));
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut gzip, &tar_bytes)
        .unwrap_or_else(|error| panic!("gzip write: {error}"));
    gzip.finish()
        .unwrap_or_else(|error| panic!("gzip finalize: {error}"))
}

fn gzip_empty_package() -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Directory);
    header.set_size(0);
    header.set_mode(0o755);
    header.set_cksum();
    tar.append_data(&mut header, "package", std::io::empty())
        .unwrap_or_else(|error| panic!("archive directory: {error}"));
    let tar_bytes = tar
        .into_inner()
        .unwrap_or_else(|error| panic!("archive finalize: {error}"));
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut gzip, &tar_bytes)
        .unwrap_or_else(|error| panic!("gzip write: {error}"));
    gzip.finish()
        .unwrap_or_else(|error| panic!("gzip finalize: {error}"))
}

fn gzip_named_package(name: &str, body: &str) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    let metadata = format!("{{\"name\":\"{name}\",\"version\":\"1.0.0\"}}");
    for (path, contents) in [
        ("package/package.json", metadata),
        ("package/index.js", body.to_owned()),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_size(contents.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, path, contents.as_bytes())
            .unwrap_or_else(|error| panic!("append package entry: {error}"));
    }
    let tar_bytes = tar
        .into_inner()
        .unwrap_or_else(|error| panic!("archive finalize: {error}"));
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(&tar_bytes)
        .unwrap_or_else(|error| panic!("gzip write: {error}"));
    gzip.finish()
        .unwrap_or_else(|error| panic!("gzip finalize: {error}"))
}

fn gzip_package_with_bin(name: &str, manifest: &str, bin_contents: Option<&str>) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    let mut entries = vec![
        ("package/package.json", manifest.as_bytes().to_vec(), 0o644),
        (
            "package/index.js",
            format!("exports.name = '{name}';").into_bytes(),
            0o644,
        ),
    ];
    if let Some(contents) = bin_contents {
        entries.push(("package/bin/make-file", contents.as_bytes().to_vec(), 0o755));
    }
    for (path, contents, mode) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(contents.len() as u64);
        header.set_mode(mode);
        header.set_cksum();
        tar.append_data(&mut header, path, contents.as_slice())
            .unwrap_or_else(|error| panic!("append package entry: {error}"));
    }
    let tar_bytes = tar
        .into_inner()
        .unwrap_or_else(|error| panic!("archive finalize: {error}"));
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(&tar_bytes)
        .unwrap_or_else(|error| panic!("gzip write: {error}"));
    gzip.finish()
        .unwrap_or_else(|error| panic!("gzip finalize: {error}"))
}

#[test]
fn package_lifecycle_can_run_a_binary_from_a_locked_dependency() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let demo_path = directory.path().join("demo.tgz");
    let tool_path = directory.path().join("tool.tgz");
    let lockfile_path = directory.path().join("pnpm-lock.yaml");
    let project_path = directory.path().join("project");
    let store_path = directory.path().join("store");
    std::fs::create_dir_all(&project_path)
        .unwrap_or_else(|error| panic!("create project: {error}"));
    let install_script = if cfg!(windows) {
        "make-file && echo %npm_package_integrity%>integrity.txt && echo %npm_package_resolved%>resolved.txt && echo %npm_package_optional%>optional.txt"
    } else {
        "make-file && printf '%s' \"$npm_package_integrity\" > integrity.txt && printf '%s' \"$npm_package_resolved\" > resolved.txt && printf '%s' \"$npm_package_optional\" > optional.txt"
    };
    let demo_manifest = serde_json::json!({
        "name": "demo",
        "version": "1.0.0",
        "scripts": {"install": install_script}
    })
    .to_string();
    let demo = gzip_package_with_bin("demo", &demo_manifest, None);
    let tool = gzip_package_with_bin(
        "tool",
        r#"{"name":"tool","version":"1.0.0","bin":{"make-file":"./bin/make-file"}}"#,
        Some("#!/bin/sh\nprintf lifecycle-bin-ran > generated.txt\n"),
    );
    let demo_integrity = IntegrityHash::sha512(&demo);
    let tool_integrity = IntegrityHash::sha512(&tool);
    std::fs::write(&demo_path, demo).unwrap_or_else(|error| panic!("write demo archive: {error}"));
    std::fs::write(&tool_path, tool).unwrap_or_else(|error| panic!("write tool archive: {error}"));
    std::fs::write(&lockfile_path, format!(
        "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      demo:\n        specifier: 1.0.0\n        version: 1.0.0\npackages:\n  demo@1.0.0:\n    optional: true\n    resolution:\n      integrity: '{demo_integrity}'\n      tarball: '{}'\n  tool@1.0.0:\n    resolution:\n      integrity: '{tool_integrity}'\n      tarball: '{}'\nsnapshots:\n  demo@1.0.0:\n    dependencies:\n      tool: 1.0.0\n  tool@1.0.0: {{}}\n",
        demo_path.display(), tool_path.display()
    )).unwrap_or_else(|error| panic!("write lockfile: {error}"));
    let output = pne_command()
        .args([
            "install-locked-tree",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            ".",
            project_path
                .to_str()
                .unwrap_or_else(|| panic!("project path")),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(
            project_path.join("node_modules/.pnpm/demo@1.0.0/node_modules/demo/generated.txt")
        )
        .unwrap_or_else(|error| panic!("read lifecycle output: {error}")),
        "lifecycle-bin-ran"
    );
    let installed_demo = project_path.join("node_modules/.pnpm/demo@1.0.0/node_modules/demo");
    let newline = if cfg!(windows) { "\r\n" } else { "" };
    assert_eq!(
        std::fs::read_to_string(installed_demo.join("integrity.txt"))
            .unwrap_or_else(|error| panic!("read lifecycle integrity: {error}")),
        format!("{demo_integrity}{newline}")
    );
    assert_eq!(
        std::fs::read_to_string(installed_demo.join("resolved.txt"))
            .unwrap_or_else(|error| panic!("read lifecycle resolved URL: {error}")),
        format!("{}{newline}", demo_path.display())
    );
    assert_eq!(
        std::fs::read_to_string(installed_demo.join("optional.txt"))
            .unwrap_or_else(|error| panic!("read lifecycle optional metadata: {error}")),
        format!("true{newline}")
    );
}

#[test]
fn executable_links_a_workspace_dependency_from_an_importer_lockfile() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let project_path = directory.path().join("project");
    let workspace_package = project_path.join("packages/local-app");
    let standalone_package = project_path.join("packages/standalone");
    let tool_path = directory.path().join("tool.tgz");
    let lockfile_path = project_path.join("pnpm-lock.yaml");
    let store_path = directory.path().join("store");
    std::fs::create_dir_all(&workspace_package)
        .unwrap_or_else(|error| panic!("create workspace package: {error}"));
    std::fs::create_dir_all(&standalone_package)
        .unwrap_or_else(|error| panic!("create standalone workspace package: {error}"));
    let workspace_install = if cfg!(windows) {
        "if exist node_modules/tool/index.js (echo workspace-hook>hook.txt) else (exit /b 9)"
    } else {
        "test -f node_modules/tool/index.js && printf workspace-hook > hook.txt"
    };
    std::fs::write(
        workspace_package.join("package.json"),
        format!(r#"{{"name":"local-app","version":"1.0.0","scripts":{{"install":"{workspace_install}"}}}}"#),
    )
    .unwrap_or_else(|error| panic!("write workspace manifest: {error}"));
    std::fs::write(workspace_package.join("index.js"), "exports.local = true;")
        .unwrap_or_else(|error| panic!("write workspace module: {error}"));
    std::fs::write(
        standalone_package.join("package.json"),
        r#"{"name":"standalone","version":"1.0.0"}"#,
    )
    .unwrap_or_else(|error| panic!("write standalone workspace manifest: {error}"));
    let tool = gzip_named_package("tool", "exports.workspaceDependency = true;");
    let tool_integrity = IntegrityHash::sha512(&tool);
    std::fs::write(&tool_path, tool).unwrap_or_else(|error| panic!("write tool archive: {error}"));
    std::fs::write(&lockfile_path, format!(
        "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      local-app:\n        specifier: workspace:*\n        version: link:packages/local-app\n  packages/local-app:\n    dependencies:\n      tool:\n        specifier: 1.0.0\n        version: 1.0.0\n  packages/standalone:\n    dependencies:\n      tool:\n        specifier: 1.0.0\n        version: 1.0.0\npackages:\n  tool@1.0.0:\n    resolution:\n      integrity: '{tool_integrity}'\n      tarball: '{}'\nsnapshots:\n  tool@1.0.0: {{}}\n",
        tool_path.display()
    )).unwrap_or_else(|error| panic!("write workspace lockfile: {error}"));
    let output = pne_command()
        .args([
            "install-locked-tree",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            ".",
            project_path
                .to_str()
                .unwrap_or_else(|| panic!("project path")),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(project_path.join("node_modules/local-app/index.js"))
            .unwrap_or_else(|error| panic!("read linked workspace module: {error}")),
        "exports.local = true;"
    );
    assert_eq!(
        std::fs::read_to_string(workspace_package.join("node_modules/tool/index.js"))
            .unwrap_or_else(|error| panic!("read workspace dependency: {error}")),
        "exports.workspaceDependency = true;"
    );
    assert_eq!(
        std::fs::read_to_string(standalone_package.join("node_modules/tool/index.js"))
            .unwrap_or_else(|error| panic!("read independent workspace dependency: {error}")),
        "exports.workspaceDependency = true;"
    );
    assert_eq!(
        std::fs::read_to_string(workspace_package.join("hook.txt"))
            .unwrap_or_else(|error| panic!("read workspace lifecycle output: {error}")),
        if cfg!(windows) {
            "workspace-hook\r\n"
        } else {
            "workspace-hook"
        }
    );
}

#[test]
fn executable_rejects_workspace_links_that_escape_the_project_root() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let project_path = directory.path().join("project");
    let outside = directory.path().join("outside");
    let lockfile_path = project_path.join("pnpm-lock.yaml");
    let store_path = directory.path().join("store");
    std::fs::create_dir_all(&project_path)
        .unwrap_or_else(|error| panic!("create project: {error}"));
    std::fs::create_dir_all(&outside)
        .unwrap_or_else(|error| panic!("create outside directory: {error}"));
    std::fs::write(&lockfile_path,
        "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      outside:\n        specifier: workspace:*\n        version: link:../outside\npackages: {}\nsnapshots: {}\n",
    ).unwrap_or_else(|error| panic!("write workspace lockfile: {error}"));
    let output = pne_command()
        .args([
            "install-locked-tree",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            ".",
            project_path
                .to_str()
                .unwrap_or_else(|| panic!("project path")),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(!output.status.success());
    assert!(!project_path.join("node_modules").exists());
}

#[test]
fn executable_installs_packages_with_legacy_slash_prefixed_lockfile_keys() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let archive_path = directory.path().join("demo.tgz");
    let lockfile_path = directory.path().join("pnpm-lock.yaml");
    let project_path = directory.path().join("project");
    let store_path = directory.path().join("store");
    std::fs::create_dir_all(&project_path)
        .unwrap_or_else(|error| panic!("create project: {error}"));
    let archive = gzip_named_package("demo", "exports.legacy = true;");
    let integrity = IntegrityHash::sha512(&archive);
    std::fs::write(&archive_path, archive).unwrap_or_else(|error| panic!("write tarball: {error}"));
    std::fs::write(&lockfile_path, format!(
        "lockfileVersion: '5.4'\nimporters:\n  .:\n    dependencies:\n      demo:\n        specifier: 1.0.0\n        version: 1.0.0\npackages:\n  /demo@1.0.0:\n    resolution:\n      integrity: '{integrity}'\n      tarball: '{}'\nsnapshots: {{}}\n",
        archive_path.display()
    )).unwrap_or_else(|error| panic!("write legacy lockfile: {error}"));
    let output = pne_command()
        .args([
            "install-locked-tree",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            ".",
            project_path
                .to_str()
                .unwrap_or_else(|| panic!("project path")),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(project_path.join("node_modules/demo/index.js"))
            .unwrap_or_else(|error| panic!("read installed module: {error}")),
        "exports.legacy = true;"
    );
}

#[test]
fn executable_installs_scoped_packages_into_their_scope_directory() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let archive_path = directory.path().join("scoped.tgz");
    let lockfile_path = directory.path().join("pnpm-lock.yaml");
    let project_path = directory.path().join("project");
    let store_path = directory.path().join("store");
    std::fs::create_dir_all(&project_path)
        .unwrap_or_else(|error| panic!("create project: {error}"));
    let archive = gzip_named_package("@scope/demo", "exports.scoped = true;");
    let integrity = IntegrityHash::sha512(&archive);
    std::fs::write(&archive_path, archive).unwrap_or_else(|error| panic!("write tarball: {error}"));
    std::fs::write(&lockfile_path, format!(
        "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      '@scope/demo':\n        specifier: 1.0.0\n        version: 1.0.0\npackages:\n  '@scope/demo@1.0.0':\n    resolution:\n      integrity: '{integrity}'\n      tarball: '{}'\nsnapshots:\n  '@scope/demo@1.0.0': {{}}\n",
        archive_path.display()
    )).unwrap_or_else(|error| panic!("write scoped lockfile: {error}"));
    let output = pne_command()
        .args([
            "install-locked-tree",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            ".",
            project_path
                .to_str()
                .unwrap_or_else(|| panic!("project path")),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(project_path.join("node_modules/@scope/demo/index.js"))
            .unwrap_or_else(|error| panic!("read scoped package module: {error}")),
        "exports.scoped = true;"
    );
    assert!(
        project_path
            .join("node_modules/.pnpm/@scope+demo@1.0.0/node_modules/@scope/demo")
            .is_dir()
    );
}

#[test]
fn executable_installs_an_npm_alias_under_its_importer_name() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let archive_path = directory.path().join("realpkg.tgz");
    let lockfile_path = directory.path().join("pnpm-lock.yaml");
    let project_path = directory.path().join("project");
    let store_path = directory.path().join("store");
    std::fs::create_dir_all(&project_path)
        .unwrap_or_else(|error| panic!("create project: {error}"));
    let archive = gzip_named_package("realpkg", "exports.real = true;");
    let integrity = IntegrityHash::sha512(&archive);
    std::fs::write(&archive_path, archive).unwrap_or_else(|error| panic!("write tarball: {error}"));
    std::fs::write(&lockfile_path, format!(
        "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      alias:\n        specifier: npm:realpkg@1.0.0\n        version: realpkg@1.0.0\n      npm-alias:\n        specifier: npm:realpkg@1.0.0\n        version: npm:realpkg@1.0.0\npackages:\n  realpkg@1.0.0:\n    resolution:\n      integrity: '{integrity}'\n      tarball: '{}'\nsnapshots:\n  realpkg@1.0.0: {{}}\n",
        archive_path.display()
    )).unwrap_or_else(|error| panic!("write alias lockfile: {error}"));
    let output = pne_command()
        .args([
            "install-locked-tree",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            ".",
            project_path
                .to_str()
                .unwrap_or_else(|| panic!("project path")),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(project_path.join("node_modules/alias/package.json"))
            .unwrap_or_else(|error| panic!("read alias target manifest: {error}")),
        r#"{"name":"realpkg","version":"1.0.0"}"#
    );
    assert_eq!(
        std::fs::read_to_string(project_path.join("node_modules/alias/index.js"))
            .unwrap_or_else(|error| panic!("read aliased module: {error}")),
        "exports.real = true;"
    );
    assert_eq!(
        std::fs::read_to_string(project_path.join("node_modules/npm-alias/index.js"))
            .unwrap_or_else(|error| panic!("read npm-prefixed alias module: {error}")),
        "exports.real = true;"
    );
}

#[test]
fn failed_workspace_lifecycle_rolls_back_published_node_modules_trees() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let project_path = directory.path().join("project");
    let workspace_package = project_path.join("packages/failing");
    let lockfile_path = project_path.join("pnpm-lock.yaml");
    let store_path = directory.path().join("store");
    std::fs::create_dir_all(&workspace_package)
        .unwrap_or_else(|error| panic!("create workspace package: {error}"));
    let failure_script = if cfg!(windows) { "exit /b 8" } else { "exit 8" };
    std::fs::write(
        workspace_package.join("package.json"),
        format!(
            r#"{{"name":"failing","version":"1.0.0","scripts":{{"install":"{failure_script}"}}}}"#
        ),
    )
    .unwrap_or_else(|error| panic!("write workspace manifest: {error}"));
    std::fs::write(&lockfile_path,
        "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      failing:\n        specifier: workspace:*\n        version: link:packages/failing\n  packages/failing: {}\npackages: {}\nsnapshots: {}\n",
    ).unwrap_or_else(|error| panic!("write lockfile: {error}"));
    let output = pne_command()
        .args([
            "install-locked-tree",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            ".",
            project_path
                .to_str()
                .unwrap_or_else(|| panic!("project path")),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(!output.status.success());
    assert!(!project_path.join("node_modules").exists());
    assert!(!workspace_package.join("node_modules").exists());
}

#[test]
fn executable_installs_the_importer_dependency_closure_from_the_lockfile() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let demo_path = directory.path().join("demo.tgz");
    let other_path = directory.path().join("other.tgz");
    let dependency_v2_path = directory.path().join("dependency-v2.tgz");
    let dependency_v3_path = directory.path().join("dependency-v3.tgz");
    let lockfile_path = directory.path().join("pnpm-lock.yaml");
    let project_path = directory.path().join("project");
    let store_path = directory.path().join("store");
    std::fs::create_dir_all(&project_path)
        .unwrap_or_else(|error| panic!("create project: {error}"));
    let demo = gzip_named_package("demo", "exports.value = 'demo';");
    let other = gzip_named_package("other", "exports.value = 'other';");
    let dependency_v2 = gzip_named_package("dependency", "exports.value = 'dependency-v2';");
    let dependency_v3 = gzip_named_package("dependency", "exports.value = 'dependency-v3';");
    let demo_integrity = IntegrityHash::sha512(&demo);
    let other_integrity = IntegrityHash::sha512(&other);
    let dependency_v2_integrity = IntegrityHash::sha512(&dependency_v2);
    let dependency_v3_integrity = IntegrityHash::sha512(&dependency_v3);
    std::fs::write(&demo_path, &demo).unwrap_or_else(|error| panic!("write demo archive: {error}"));
    std::fs::write(&other_path, &other)
        .unwrap_or_else(|error| panic!("write other archive: {error}"));
    std::fs::write(&dependency_v2_path, &dependency_v2)
        .unwrap_or_else(|error| panic!("write dependency v2 archive: {error}"));
    std::fs::write(&dependency_v3_path, &dependency_v3)
        .unwrap_or_else(|error| panic!("write dependency v3 archive: {error}"));
    std::fs::write(&lockfile_path, format!(
        "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      demo:\n        specifier: 1.0.0\n        version: 1.0.0\n      other:\n        specifier: 1.0.0\n        version: 1.0.0\npackages:\n  demo@1.0.0:\n    resolution:\n      integrity: '{demo_integrity}'\n      tarball: '{}'\n  other@1.0.0:\n    resolution:\n      integrity: '{other_integrity}'\n      tarball: '{}'\n  dependency@2.0.0:\n    resolution:\n      integrity: '{dependency_v2_integrity}'\n      tarball: '{}'\n  dependency@3.0.0:\n    resolution:\n      integrity: '{dependency_v3_integrity}'\n      tarball: '{}'\nsnapshots:\n  demo@1.0.0:\n    dependencies:\n      dependency: 2.0.0\n  other@1.0.0:\n    dependencies:\n      dependency: 3.0.0\n  dependency@2.0.0: {{}}\n  dependency@3.0.0: {{}}\n",
        demo_path.display(), other_path.display(), dependency_v2_path.display(), dependency_v3_path.display()
    )).unwrap_or_else(|error| panic!("write pnpm lockfile: {error}"));
    let output = pne_command()
        .args([
            "install-locked-tree",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            ".",
            project_path
                .to_str()
                .unwrap_or_else(|| panic!("project path")),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let node_modules = project_path.join("node_modules");
    for (package_root, package, body) in [
        (node_modules.join("demo"), "demo", "exports.value = 'demo';"),
        (
            node_modules.join("other"),
            "other",
            "exports.value = 'other';",
        ),
        (
            node_modules.join("demo/node_modules/dependency"),
            "dependency",
            "exports.value = 'dependency-v2';",
        ),
        (
            node_modules.join("other/node_modules/dependency"),
            "dependency",
            "exports.value = 'dependency-v3';",
        ),
    ] {
        assert_eq!(
            std::fs::read_to_string(package_root.join("package.json"))
                .unwrap_or_else(|error| panic!("read {package} manifest: {error}")),
            format!("{{\"name\":\"{package}\",\"version\":\"1.0.0\"}}")
        );
        assert_eq!(
            std::fs::read_to_string(package_root.join("index.js"))
                .unwrap_or_else(|error| panic!("read {package} entry: {error}")),
            body
        );
    }
}

#[test]
fn executable_installs_a_verified_tarball_into_a_package_directory() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let archive_path = directory.path().join("demo.tgz");
    let store_path = directory.path().join("store");
    let target_path = directory.path().join("node_modules/demo");
    let archive = gzip_package();
    let integrity = IntegrityHash::sha512(&archive);
    std::fs::write(&archive_path, &archive)
        .unwrap_or_else(|error| panic!("write tarball: {error}"));
    let output = pne_command_with_shard_width("1")
        .args([
            "install-tarball",
            archive_path
                .to_str()
                .unwrap_or_else(|| panic!("archive path")),
            &integrity.to_string(),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
            target_path
                .to_str()
                .unwrap_or_else(|| panic!("target path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(target_path.join("index.cjs"))
            .unwrap_or_else(|error| panic!("read installed module: {error}")),
        "module.exports = 'installed through pne';"
    );
    let installed_metadata = std::fs::metadata(target_path.join("index.cjs"))
        .unwrap_or_else(|error| panic!("installed module metadata: {error}"));
    assert!(!installed_metadata.permissions().readonly());
    let source_address = ContentAddress::hash(b"module.exports = 'installed through pne';");
    let store_config =
        StoreConfig::new(&store_path, 1).unwrap_or_else(|error| panic!("store config: {error}"));
    assert!(
        std::fs::metadata(store_config.path_for(source_address))
            .unwrap_or_else(|error| panic!("CAS blob metadata: {error}"))
            .permissions()
            .readonly()
    );
    let installed_executable = target_path.join("bin/tool");
    assert_eq!(
        std::fs::read(&installed_executable)
            .unwrap_or_else(|error| panic!("read installed executable: {error}")),
        b"#!/bin/sh\necho installed\n"
    );
    assert_eq!(
        std::fs::read_to_string(target_path.join("generated.txt"))
            .unwrap_or_else(|error| panic!("read lifecycle output: {error}")),
        if cfg!(windows) {
            "demo:postinstall\r\n"
        } else {
            "demo:postinstall"
        }
    );
    assert_eq!(
        std::fs::read_to_string(target_path.join("phase.txt"))
            .unwrap_or_else(|error| panic!("read preinstall output: {error}")),
        if cfg!(windows) {
            "preinstall\r\n"
        } else {
            "preinstall"
        }
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(installed_executable)
            .unwrap_or_else(|error| panic!("executable metadata: {error}"))
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
    }
}

#[test]
fn executable_installs_using_integrity_from_a_pnpm_lockfile() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let archive_path = directory.path().join("demo.tgz");
    let lockfile_path = directory.path().join("pnpm-lock.yaml");
    let store_path = directory.path().join("store");
    let target_path = directory.path().join("node_modules/demo");
    let archive = gzip_package();
    let integrity = IntegrityHash::sha512(&archive);
    std::fs::write(&archive_path, &archive)
        .unwrap_or_else(|error| panic!("write tarball: {error}"));
    std::fs::write(
        &lockfile_path,
        format!(
            "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      demo:\n        specifier: 1.0.0\n        version: 1.0.0\npackages:\n  demo@1.0.0:\n    resolution:\n      integrity: '{integrity}'\n      tarball: '{}'\nsnapshots:\n  demo@1.0.0: {{}}\n",
            archive_path.to_str().unwrap_or_else(|| panic!("archive path"))
        ),
    )
    .unwrap_or_else(|error| panic!("write pnpm lockfile: {error}"));
    let output = pne_command()
        .args([
            "install-locked-tarball",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            "demo@1.0.0",
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
            target_path
                .to_str()
                .unwrap_or_else(|| panic!("target path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(target_path.join("index.cjs"))
            .unwrap_or_else(|error| panic!("read installed module: {error}")),
        "module.exports = 'installed through pne';"
    );
}

#[test]
fn executable_resolves_a_registry_tarball_from_lockfile_identity_and_configured_registry() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let lockfile_path = directory.path().join("pnpm-lock.yaml");
    let package_path = directory.path().join("package");
    let store_path = directory.path().join("store");
    let registry_directory = directory.path().join("registry");
    let registry_archive = registry_directory.join("demo/-/demo-1.0.0.tgz");
    std::fs::create_dir_all(
        registry_archive
            .parent()
            .unwrap_or_else(|| panic!("registry archive parent")),
    )
    .unwrap_or_else(|error| panic!("create registry archive directory: {error}"));
    let archive = gzip_package();
    let integrity = IntegrityHash::sha512(&archive);
    std::fs::write(&registry_archive, archive)
        .unwrap_or_else(|error| panic!("write registry archive: {error}"));
    std::fs::write(
        &lockfile_path,
        format!(
            "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      demo:\n        specifier: 1.0.0\n        version: 1.0.0\npackages:\n  demo@1.0.0:\n    resolution:\n      integrity: '{integrity}'\nsnapshots:\n  demo@1.0.0: {{}}\n"
        ),
    )
    .unwrap_or_else(|error| panic!("write registry lockfile: {error}"));
    let registry = node_compat::url::path_to_file_url(&registry_directory)
        .unwrap_or_else(|error| panic!("make registry URL: {error}"));
    let registry = format!("{}/", registry.as_str());
    std::fs::write(
        directory.path().join(".npmrc"),
        format!("registry={registry}\n"),
    )
    .unwrap_or_else(|error| panic!("write registry configuration: {error}"));
    let output = pne_command()
        .args([
            "install-locked-tarball",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            "demo@1.0.0",
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
            package_path
                .to_str()
                .unwrap_or_else(|| panic!("package path")),
        ])
        .env_remove("npm_config_registry")
        .env_remove("NPM_CONFIG_REGISTRY")
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(package_path.join("index.cjs"))
            .unwrap_or_else(|error| panic!("read installed registry package: {error}")),
        "module.exports = 'installed through pne';"
    );
}

#[test]
fn executable_uses_scoped_registry_and_base_metadata_for_peer_snapshot_packages() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let lockfile_path = directory.path().join("pnpm-lock.yaml");
    let package_path = directory.path().join("package");
    let store_path = directory.path().join("store");
    let archive = gzip_package();
    let integrity = IntegrityHash::sha512(&archive);
    let registry_directory = directory.path().join("scoped-registry");
    let registry_archive = registry_directory.join("@scope/demo/-/demo-1.0.0.tgz");
    std::fs::create_dir_all(
        registry_archive
            .parent()
            .unwrap_or_else(|| panic!("scoped registry archive parent")),
    )
    .unwrap_or_else(|error| panic!("create scoped registry archive directory: {error}"));
    std::fs::write(&registry_archive, archive)
        .unwrap_or_else(|error| panic!("write scoped registry archive: {error}"));
    let registry = node_compat::url::path_to_file_url(&registry_directory)
        .unwrap_or_else(|error| panic!("make scoped registry URL: {error}"));
    let registry = format!("{}/", registry.as_str());
    std::fs::write(
        directory.path().join(".npmrc"),
        format!("registry=https://invalid.example/\n@scope:registry={registry}\n"),
    )
    .unwrap_or_else(|error| panic!("write scoped registry configuration: {error}"));
    std::fs::write(
        &lockfile_path,
        format!(
            "lockfileVersion: '9.0'\npackages:\n  '@scope/demo@1.0.0':\n    resolution:\n      integrity: '{integrity}'\nsnapshots: {{}}\n---\nlockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      '@scope/demo':\n        specifier: 1.0.0\n        version: 1.0.0(peer@2.0.0)\npackages: {{}}\nsnapshots:\n  '@scope/demo@1.0.0(peer@2.0.0)': {{}}\n"
        ),
    )
    .unwrap_or_else(|error| panic!("write scoped lockfile: {error}"));
    let output = pne_command()
        .args([
            "install-locked-tarball",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            "@scope/demo@1.0.0(peer@2.0.0)",
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
            package_path
                .to_str()
                .unwrap_or_else(|| panic!("package path")),
        ])
        .env_remove("npm_config_registry")
        .env_remove("NPM_CONFIG_REGISTRY")
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(package_path.join("index.cjs"))
            .unwrap_or_else(|error| panic!("read installed scoped package: {error}")),
        "module.exports = 'installed through pne';"
    );
}

#[test]
fn lifecycle_script_can_resolve_a_peer_provider_from_its_snapshot() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let project_path = directory.path().join("project");
    let plugin_archive_path = directory.path().join("plugin.tgz");
    let host_archive_path = directory.path().join("host.tgz");
    let lockfile_path = project_path.join("pnpm-lock.yaml");
    let store_path = directory.path().join("store");
    std::fs::create_dir_all(&project_path)
        .unwrap_or_else(|error| panic!("create project: {error}"));
    let install_script = if cfg!(windows) {
        "if exist node_modules\\host\\index.js (echo peer-linked>peer.txt) else (exit /b 8)"
    } else {
        "test -f node_modules/host/index.js && printf peer-linked > peer.txt"
    };
    let plugin_archive = gzip_package_with_script(install_script);
    let host_archive = gzip_named_package("host", "module.exports = 'host';");
    let plugin_integrity = IntegrityHash::sha512(&plugin_archive);
    let host_integrity = IntegrityHash::sha512(&host_archive);
    std::fs::write(&plugin_archive_path, plugin_archive)
        .unwrap_or_else(|error| panic!("write plugin archive: {error}"));
    std::fs::write(&host_archive_path, host_archive)
        .unwrap_or_else(|error| panic!("write host archive: {error}"));
    std::fs::write(
        &lockfile_path,
        format!(
            "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      plugin:\n        specifier: 1.0.0\n        version: 1.0.0(host@2.0.0)\n      host:\n        specifier: 2.0.0\n        version: 2.0.0\npackages:\n  plugin@1.0.0:\n    resolution:\n      integrity: '{plugin_integrity}'\n      tarball: '{}'\n  host@2.0.0:\n    resolution:\n      integrity: '{host_integrity}'\n      tarball: '{}'\nsnapshots:\n  plugin@1.0.0(host@2.0.0):\n    dependencies:\n      host: 2.0.0\n  host@2.0.0: {{}}\n",
            plugin_archive_path.display(),
            host_archive_path.display()
        ),
    )
    .unwrap_or_else(|error| panic!("write peer lockfile: {error}"));
    let output = pne_command()
        .args([
            "install-locked-tree",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            ".",
            project_path
                .to_str()
                .unwrap_or_else(|| panic!("project path")),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(project_path.join("node_modules/plugin").join("peer.txt"))
            .unwrap_or_else(|error| panic!("read peer lifecycle result: {error}")),
        "peer-linked"
    );
}

#[test]
fn executable_installs_a_file_url_archive_from_a_pnpm_lockfile() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let archive_path = directory.path().join("local package/demo.tgz");
    let lockfile_path = directory.path().join("pnpm-lock.yaml");
    let store_path = directory.path().join("store");
    let target_path = directory.path().join("node_modules/demo");
    std::fs::create_dir_all(
        archive_path
            .parent()
            .unwrap_or_else(|| panic!("archive parent")),
    )
    .unwrap_or_else(|error| panic!("create archive directory: {error}"));
    let archive = gzip_package();
    let integrity = IntegrityHash::sha512(&archive);
    std::fs::write(&archive_path, &archive)
        .unwrap_or_else(|error| panic!("write tarball: {error}"));
    let archive_url = node_compat::url::path_to_file_url(&archive_path)
        .unwrap_or_else(|error| panic!("make file URL: {error}"));
    std::fs::write(
        &lockfile_path,
        format!(
            "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      demo:\n        specifier: 1.0.0\n        version: 1.0.0\npackages:\n  demo@1.0.0:\n    resolution:\n      integrity: '{integrity}'\n      tarball: '{archive_url}'\nsnapshots:\n  demo@1.0.0: {{}}\n"
        ),
    )
    .unwrap_or_else(|error| panic!("write pnpm lockfile: {error}"));

    let output = pne_command()
        .args([
            "install-locked-tarball",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            "demo@1.0.0",
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
            target_path
                .to_str()
                .unwrap_or_else(|| panic!("target path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(target_path.join("index.cjs"))
            .unwrap_or_else(|error| panic!("read installed module: {error}")),
        "module.exports = 'installed through pne';"
    );
}

#[test]
fn executable_skips_an_optional_package_for_another_operating_system() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let archive_path = directory.path().join("tool.tgz");
    let lockfile_path = directory.path().join("pnpm-lock.yaml");
    let project_path = directory.path().join("project");
    let store_path = directory.path().join("store");
    std::fs::create_dir_all(&project_path)
        .unwrap_or_else(|error| panic!("create project: {error}"));
    let archive = gzip_named_package("tool", "exports.platform = true;");
    let integrity = IntegrityHash::sha512(&archive);
    std::fs::write(&archive_path, archive).unwrap_or_else(|error| panic!("write tarball: {error}"));
    std::fs::write(
        &lockfile_path,
        format!(
            "lockfileVersion: '9.0'\nimporters:\n  .:\n    optionalDependencies:\n      tool:\n        specifier: 1.0.0\n        version: 1.0.0\npackages:\n  tool@1.0.0:\n    os: [pne-test-no-such-platform]\n    resolution:\n      integrity: '{integrity}'\n      tarball: '{}'\nsnapshots:\n  tool@1.0.0:\n    optional: true\n",
            archive_path.display()
        ),
    )
    .unwrap_or_else(|error| panic!("write lockfile: {error}"));

    let output = pne_command()
        .args([
            "install-locked-tree",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            ".",
            project_path
                .to_str()
                .unwrap_or_else(|| panic!("project path")),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!project_path.join("node_modules/tool").exists());
}

#[test]
fn executable_rejects_a_required_package_for_another_operating_system() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let archive_path = directory.path().join("tool.tgz");
    let lockfile_path = directory.path().join("pnpm-lock.yaml");
    let project_path = directory.path().join("project");
    let store_path = directory.path().join("store");
    std::fs::create_dir_all(&project_path)
        .unwrap_or_else(|error| panic!("create project: {error}"));
    let archive = gzip_named_package("tool", "exports.platform = true;");
    let integrity = IntegrityHash::sha512(&archive);
    std::fs::write(&archive_path, archive).unwrap_or_else(|error| panic!("write tarball: {error}"));
    std::fs::write(
        &lockfile_path,
        format!(
            "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      tool:\n        specifier: 1.0.0\n        version: 1.0.0\npackages:\n  tool@1.0.0:\n    os: [pne-test-no-such-platform]\n    resolution:\n      integrity: '{integrity}'\n      tarball: '{}'\nsnapshots:\n  tool@1.0.0: {{}}\n",
            archive_path.display()
        ),
    )
    .unwrap_or_else(|error| panic!("write lockfile: {error}"));

    let output = pne_command()
        .args([
            "install-locked-tree",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            ".",
            project_path
                .to_str()
                .unwrap_or_else(|| panic!("project path")),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("does not support"));
    assert!(!project_path.join("node_modules").exists());
}

#[test]
fn executable_reports_the_yaml_parser_cause_for_a_malformed_lockfile() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let lockfile_path = directory.path().join("pnpm-lock.yaml");
    let project_path = directory.path().join("project");
    let store_path = directory.path().join("store");
    std::fs::create_dir_all(&project_path)
        .unwrap_or_else(|error| panic!("create project: {error}"));
    std::fs::write(&lockfile_path, "packages: [\n")
        .unwrap_or_else(|error| panic!("write malformed lockfile: {error}"));

    let output = pne_command()
        .args([
            "install-locked-tree",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            ".",
            project_path
                .to_str()
                .unwrap_or_else(|| panic!("project path")),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("invalid lockfile YAML"));
    assert!(stderr.contains("line 1"));
    assert!(!project_path.join("node_modules").exists());
}

#[test]
fn executable_rejects_a_non_boolean_optional_lockfile_flag() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let lockfile_path = directory.path().join("pnpm-lock.yaml");
    let project_path = directory.path().join("project");
    let store_path = directory.path().join("store");
    std::fs::create_dir_all(&project_path)
        .unwrap_or_else(|error| panic!("create project: {error}"));
    std::fs::write(
        &lockfile_path,
        "lockfileVersion: '9.0'\nimporters:\n  .: {}\npackages:\n  tool@1.0.0: {}\nsnapshots:\n  tool@1.0.0:\n    optional: maybe\n",
    )
    .unwrap_or_else(|error| panic!("write malformed lockfile: {error}"));

    let output = pne_command()
        .args([
            "install-locked-tree",
            lockfile_path
                .to_str()
                .unwrap_or_else(|| panic!("lockfile path")),
            ".",
            project_path
                .to_str()
                .unwrap_or_else(|| panic!("project path")),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("invalid optional flag"));
    assert!(!project_path.join("node_modules").exists());
}

#[test]
fn executable_installs_a_verified_tarball_streamed_from_standard_input() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let store_path = directory.path().join("store");
    let target_path = directory.path().join("node_modules/demo");
    let archive = gzip_package();
    let integrity = IntegrityHash::sha512(&archive);
    let mut child = pne_command()
        .args([
            "install-tarball",
            "-",
            &integrity.to_string(),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
            target_path
                .to_str()
                .unwrap_or_else(|| panic!("target path")),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    child
        .stdin
        .take()
        .unwrap_or_else(|| panic!("access PNE standard input"))
        .write_all(&archive)
        .unwrap_or_else(|error| panic!("stream archive into PNE: {error}"));
    let output = child
        .wait_with_output()
        .unwrap_or_else(|error| panic!("wait for PNE executable: {error}"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(target_path.join("index.cjs"))
            .unwrap_or_else(|error| panic!("read downloaded package: {error}")),
        "module.exports = 'installed through pne';"
    );
}

#[test]
fn executable_rejects_bad_integrity_without_creating_a_package_directory() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let archive_path = directory.path().join("demo.tgz");
    let store_path = directory.path().join("store");
    let target_path = directory.path().join("node_modules/demo");
    let archive = gzip_package();
    std::fs::write(&archive_path, &archive)
        .unwrap_or_else(|error| panic!("write tarball: {error}"));
    let wrong_integrity = IntegrityHash::sha512(b"different tarball");
    let output = pne_command()
        .args([
            "install-tarball",
            archive_path
                .to_str()
                .unwrap_or_else(|| panic!("archive path")),
            &wrong_integrity.to_string(),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
            target_path
                .to_str()
                .unwrap_or_else(|| panic!("target path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(!output.status.success());
    assert!(!target_path.exists());
    assert_eq!(
        std::fs::read_dir(&store_path)
            .map(|entries| entries.count())
            .unwrap_or_else(|error| panic!("list failed store: {error}")),
        0
    );
}

#[test]
fn executable_refuses_to_replace_an_existing_package_directory() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let archive_path = directory.path().join("demo.tgz");
    let store_path = directory.path().join("store");
    let target_path = directory.path().join("node_modules/demo");
    std::fs::create_dir_all(&target_path)
        .unwrap_or_else(|error| panic!("create existing package: {error}"));
    std::fs::write(target_path.join("sentinel"), b"keep")
        .unwrap_or_else(|error| panic!("write existing package marker: {error}"));
    let archive = gzip_package();
    let integrity = IntegrityHash::sha512(&archive);
    std::fs::write(&archive_path, &archive)
        .unwrap_or_else(|error| panic!("write tarball: {error}"));
    let output = pne_command()
        .args([
            "install-tarball",
            archive_path
                .to_str()
                .unwrap_or_else(|| panic!("archive path")),
            &integrity.to_string(),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
            target_path
                .to_str()
                .unwrap_or_else(|| panic!("target path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(!output.status.success());
    assert_eq!(
        std::fs::read(target_path.join("sentinel"))
            .unwrap_or_else(|error| panic!("read preserved package marker: {error}")),
        b"keep"
    );
    assert!(!store_path.exists());
}

#[test]
fn executable_rejects_an_archive_without_regular_package_files() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let archive_path = directory.path().join("empty.tgz");
    let store_path = directory.path().join("store");
    let target_path = directory.path().join("node_modules/empty");
    let archive = gzip_empty_package();
    let integrity = IntegrityHash::sha512(&archive);
    std::fs::write(&archive_path, &archive)
        .unwrap_or_else(|error| panic!("write tarball: {error}"));
    let output = pne_command()
        .args([
            "install-tarball",
            archive_path
                .to_str()
                .unwrap_or_else(|| panic!("archive path")),
            &integrity.to_string(),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
            target_path
                .to_str()
                .unwrap_or_else(|| panic!("target path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(!output.status.success());
    assert!(!target_path.exists());
    assert_eq!(
        std::fs::read_dir(&store_path)
            .map(|entries| entries.count())
            .unwrap_or_else(|error| panic!("list failed store: {error}")),
        0
    );
}

#[test]
fn executable_does_not_publish_a_package_when_a_lifecycle_script_fails() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let archive_path = directory.path().join("demo.tgz");
    let store_path = directory.path().join("store");
    let target_path = directory.path().join("node_modules/demo");
    let failure_script = if cfg!(windows) { "exit /b 7" } else { "exit 7" };
    let archive = gzip_package_with_script(failure_script);
    let integrity = IntegrityHash::sha512(&archive);
    std::fs::write(&archive_path, &archive)
        .unwrap_or_else(|error| panic!("write tarball: {error}"));
    let output = pne_command()
        .args([
            "install-tarball",
            archive_path
                .to_str()
                .unwrap_or_else(|| panic!("archive path")),
            &integrity.to_string(),
            store_path.to_str().unwrap_or_else(|| panic!("store path")),
            target_path
                .to_str()
                .unwrap_or_else(|| panic!("target path")),
        ])
        .output()
        .unwrap_or_else(|error| panic!("run PNE executable: {error}"));
    assert!(!output.status.success());
    assert!(!target_path.exists());
    assert_eq!(
        std::fs::read_dir(&store_path)
            .map(|entries| entries.count())
            .unwrap_or_else(|error| panic!("list failed lifecycle store: {error}")),
        0
    );
    assert!(
        !target_path
            .parent()
            .unwrap_or_else(|| panic!("package parent"))
            .join(".pne-install-")
            .exists()
    );
}
