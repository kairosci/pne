#![allow(missing_docs)]

use std::fs;
use std::process::Command;

fn pne() -> Command {
    Command::new(env!("CARGO_BIN_EXE_pne"))
}

#[test]
fn sea_build_runs_an_application_without_its_source_tree() {
    let application =
        tempfile::tempdir().unwrap_or_else(|error| panic!("make application dir: {error}"));
    fs::write(
        application.path().join("package.json"),
        r#"{"name":"sea-app","type":"module"}"#,
    )
    .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    fs::write(
        application.path().join("message.js"),
        "export const message = 'hello from sea';",
    )
    .unwrap_or_else(|error| panic!("write helper module: {error}"));
    let entry = application.path().join("main.js");
    fs::write(
        &entry,
        "import { message } from './message.js'; console.log(message);",
    )
    .unwrap_or_else(|error| panic!("write entry module: {error}"));

    let output_directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("make output dir: {error}"));
    let output = output_directory.path().join(if cfg!(windows) {
        "sea-app.exe"
    } else {
        "sea-app"
    });
    let build = pne()
        .args(["sea", "build"])
        .arg(&entry)
        .arg(&output)
        .output()
        .unwrap_or_else(|error| panic!("run PNE sea build: {error}"));
    assert!(
        build.status.success(),
        "stderr was: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(String::from_utf8_lossy(&build.stdout).contains("payload bytes"));

    fs::remove_dir_all(application.path())
        .unwrap_or_else(|error| panic!("remove application source: {error}"));

    let run = Command::new(&output)
        .output()
        .unwrap_or_else(|error| panic!("run self-contained application: {error}"));
    assert!(
        run.status.success(),
        "stderr was: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "hello from sea\n",
        "stderr was: {}",
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn sea_build_runs_typescript_with_typescript_and_package_export_imports() {
    let application =
        tempfile::tempdir().unwrap_or_else(|error| panic!("make application dir: {error}"));
    fs::write(
        application.path().join("package.json"),
        r#"{"name":"sea-typed-app","type":"module"}"#,
    )
    .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    fs::write(
        application.path().join("label.ts"),
        "export const label: string = 'typed sea';\n",
    )
    .unwrap_or_else(|error| panic!("write TypeScript helper: {error}"));
    let package_directory = application.path().join("node_modules/sea-utils");
    fs::create_dir_all(&package_directory)
        .unwrap_or_else(|error| panic!("make package directory: {error}"));
    fs::write(
        package_directory.join("package.json"),
        r#"{"name":"sea-utils","type":"module","exports":{".":{"types":"./index.d.ts","import":"./index.js"}}}"#,
    )
    .unwrap_or_else(|error| panic!("write package exports: {error}"));
    fs::write(
        package_directory.join("index.d.ts"),
        "export declare const shout: (value: string) => string;\n",
    )
    .unwrap_or_else(|error| panic!("write package declarations: {error}"));
    fs::write(
        package_directory.join("index.js"),
        "export const shout = value => `${value.toUpperCase()}!`;\n",
    )
    .unwrap_or_else(|error| panic!("write package implementation: {error}"));
    let entry = application.path().join("main.ts");
    fs::write(
        &entry,
        "import { label } from './label'; import { shout } from 'sea-utils'; console.log(shout(label));\n",
    )
    .unwrap_or_else(|error| panic!("write TypeScript entry: {error}"));

    let output_directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("make output dir: {error}"));
    let output = output_directory.path().join(if cfg!(windows) {
        "typed-sea-app.exe"
    } else {
        "typed-sea-app"
    });
    let build = pne()
        .args(["sea", "build"])
        .arg(&entry)
        .arg(&output)
        .output()
        .unwrap_or_else(|error| panic!("run PNE sea build: {error}"));
    assert!(
        build.status.success(),
        "stderr was: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    fs::remove_dir_all(application.path())
        .unwrap_or_else(|error| panic!("remove application source: {error}"));

    let run = Command::new(&output)
        .output()
        .unwrap_or_else(|error| panic!("run self-contained TypeScript application: {error}"));
    assert!(
        run.status.success(),
        "stderr was: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "TYPED SEA!\n",
        "stderr was: {}",
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn sea_arguments_reach_process_argv_without_the_extraction_path() {
    let application =
        tempfile::tempdir().unwrap_or_else(|error| panic!("make application dir: {error}"));
    fs::write(
        application.path().join("package.json"),
        r#"{"name":"argv-app","type":"module"}"#,
    )
    .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    let entry = application.path().join("main.js");
    fs::write(
        &entry,
        "console.log(JSON.stringify({ executable: process.argv[0], arguments: process.argv.slice(1) }));\n",
    )
    .unwrap_or_else(|error| panic!("write entry module: {error}"));

    let output_directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("make output dir: {error}"));
    let output = output_directory.path().join(if cfg!(windows) {
        "argv-app.exe"
    } else {
        "argv-app"
    });
    let build = pne()
        .args(["sea", "build"])
        .arg(&entry)
        .arg(&output)
        .output()
        .unwrap_or_else(|error| panic!("run PNE sea build: {error}"));
    assert!(
        build.status.success(),
        "stderr was: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    fs::remove_dir_all(application.path())
        .unwrap_or_else(|error| panic!("remove application source: {error}"));

    let run = Command::new(&output)
        .args(["alpha", "beta"])
        .output()
        .unwrap_or_else(|error| panic!("run self-contained application: {error}"));
    assert!(
        run.status.success(),
        "stderr was: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(
        stdout.contains(r#""arguments":["alpha","beta"]"#),
        "stdout was: {stdout}"
    );
    assert!(
        !stdout.contains("pne-sea-"),
        "extraction path leaked into process.argv: {stdout}"
    );
}

#[test]
fn sea_build_rejects_a_missing_entry() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make output dir: {error}"));
    let output = directory.path().join("missing-app");
    let build = pne()
        .args(["sea", "build"])
        .arg(directory.path().join("missing.js"))
        .arg(&output)
        .output()
        .unwrap_or_else(|error| panic!("run PNE sea build: {error}"));
    assert!(!build.status.success());
    assert!(!output.exists());
}
