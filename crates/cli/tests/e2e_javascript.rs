#![allow(missing_docs)]

use std::process::Command;

fn pne() -> Command {
    Command::new(env!("CARGO_BIN_EXE_pne"))
}

#[test]
fn eval_prints_the_javascript_result() {
    let output = pne()
        .args(["eval", "1 + 2"])
        .output()
        .unwrap_or_else(|error| panic!("run PNE eval: {error}"));

    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "3\n");
}

#[test]
fn check_accepts_valid_typescript_without_output() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make source dir: {error}"));
    let source_path = directory.path().join("valid.ts");
    std::fs::write(
        &source_path,
        "export {}; const greeting: string = 'hello'; const length: number = greeting.length;",
    )
    .unwrap_or_else(|error| panic!("write valid TypeScript: {error}"));

    let output = pne()
        .arg("check")
        .arg(&source_path)
        .output()
        .unwrap_or_else(|error| panic!("check valid TypeScript: {error}"));

    assert!(
        output.status.success(),
        "stderr was: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());
}

#[test]
fn check_reports_type_mismatches_and_fails() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make source dir: {error}"));
    let source_path = directory.path().join("invalid.ts");
    std::fs::write(&source_path, "const count: number = 'many';")
        .unwrap_or_else(|error| panic!("write invalid TypeScript: {error}"));

    let output = pne()
        .arg("check")
        .arg(&source_path)
        .output()
        .unwrap_or_else(|error| panic!("check invalid TypeScript: {error}"));

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("TS2322"), "stderr was: {stderr}");
    assert!(stderr.contains("invalid.ts"), "stderr was: {stderr}");
}

#[test]
fn check_resolves_local_typescript_imports() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make source dir: {error}"));
    let source_path = directory.path().join("main.ts");
    std::fs::write(
        directory.path().join("types.ts"),
        "export type Status = 'ready' | 'stopped';",
    )
    .unwrap_or_else(|error| panic!("write imported TypeScript declaration: {error}"));
    std::fs::write(
        &source_path,
        "import type { Status } from './types'; const status: Status = 'missing';",
    )
    .unwrap_or_else(|error| panic!("write importing TypeScript: {error}"));

    let output = pne()
        .arg("check")
        .arg(&source_path)
        .output()
        .unwrap_or_else(|error| panic!("check imported TypeScript: {error}"));

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("TS2322"), "stderr was: {stderr}");
    assert!(
        !stderr.contains("TS2307"),
        "local type import was not resolved: {stderr}"
    );
}

#[test]
fn script_runs_console_methods_without_printing_the_final_expression() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make script dir: {error}"));
    let script_path = directory.path().join("hello.js");
    std::fs::write(
        &script_path,
        "console.log('hello', 2); console.error('problem'); 9 + 1;",
    )
    .unwrap_or_else(|error| panic!("write script: {error}"));

    let output = pne()
        .arg(&script_path)
        .output()
        .unwrap_or_else(|error| panic!("run PNE script: {error}"));

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "hello 2\n",
        "stderr was: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stderr), "problem\n");
}

#[test]
fn typescript_file_strips_types_before_execution() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make script dir: {error}"));
    let script_path = directory.path().join("hello.ts");
    std::fs::write(
        &script_path,
        "const greeting: string = 'hello'; console.log(greeting);",
    )
    .unwrap_or_else(|error| panic!("write TypeScript script: {error}"));

    let output = pne()
        .arg(&script_path)
        .output()
        .unwrap_or_else(|error| panic!("run PNE TypeScript script: {error}"));

    assert!(
        output.status.success(),
        "stderr was: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "hello\n");
}

#[test]
fn jsx_file_lowers_to_the_classic_react_runtime() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make script dir: {error}"));
    let script_path = directory.path().join("view.jsx");
    std::fs::write(
        &script_path,
        "const React = { createElement: (type, props, ...children) => ({ type, props, children }) }; const view = <button title=\"ok\">hello</button>; console.log(view.type, view.props.title, view.children[0]);",
    )
    .unwrap_or_else(|error| panic!("write JSX script: {error}"));

    let output = pne()
        .arg(&script_path)
        .output()
        .unwrap_or_else(|error| panic!("run PNE JSX script: {error}"));

    assert!(
        output.status.success(),
        "stderr was: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "button ok hello\n");
}

#[test]
fn tsx_file_lowers_types_and_jsx_before_execution() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make script dir: {error}"));
    let script_path = directory.path().join("view.tsx");
    std::fs::write(
        &script_path,
        "const React = { createElement: (type, props, ...children) => ({ type, props, children }) }; const label: string = 'ready'; const view = <button>{label}</button>; console.log(view.type, view.children[0]);",
    )
    .unwrap_or_else(|error| panic!("write TSX script: {error}"));

    let output = pne()
        .arg(&script_path)
        .output()
        .unwrap_or_else(|error| panic!("run PNE TSX script: {error}"));

    assert!(
        output.status.success(),
        "stderr was: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "button ready\n");
}

#[test]
fn malformed_typescript_reports_the_file_and_source_location() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make script dir: {error}"));
    let script_path = directory.path().join("invalid.ts");
    std::fs::write(&script_path, "const value: = 3;")
        .unwrap_or_else(|error| panic!("write invalid TypeScript script: {error}"));

    let output = pne()
        .arg(&script_path)
        .output()
        .unwrap_or_else(|error| panic!("run invalid PNE TypeScript script: {error}"));

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("invalid.ts"), "stderr was: {stderr}");
    assert!(stderr.contains("const value: = 3;"), "stderr was: {stderr}");
}

#[test]
fn eval_syntax_error_fails_with_a_diagnostic() {
    let output = pne()
        .args(["eval", "let ="])
        .output()
        .unwrap_or_else(|error| panic!("run invalid PNE eval: {error}"));

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("SyntaxError"));
}

#[test]
fn script_runtime_exception_fails_with_a_diagnostic() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make script dir: {error}"));
    let script_path = directory.path().join("failure.js");
    std::fs::write(&script_path, "throw new Error('boom');")
        .unwrap_or_else(|error| panic!("write script: {error}"));

    let output = pne()
        .arg(&script_path)
        .output()
        .unwrap_or_else(|error| panic!("run failing PNE script: {error}"));

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("boom"));
}

#[test]
fn missing_script_reports_a_file_error() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make script dir: {error}"));
    let script_path = directory.path().join("missing.js");

    let output = pne()
        .arg(&script_path)
        .output()
        .unwrap_or_else(|error| panic!("run missing PNE script: {error}"));

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("filesystem operation failed"));
}

#[test]
fn non_utf8_script_reports_a_source_encoding_error() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make script dir: {error}"));
    let script_path = directory.path().join("invalid.js");
    std::fs::write(&script_path, [0xff, 0xfe])
        .unwrap_or_else(|error| panic!("write non-UTF-8 script: {error}"));

    let output = pne()
        .arg(&script_path)
        .output()
        .unwrap_or_else(|error| panic!("run non-UTF-8 PNE script: {error}"));

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("script source must be UTF-8"));
}

#[test]
fn esm_script_loads_relative_modules() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make module dir: {error}"));
    let entry = directory.path().join("main.mjs");
    std::fs::write(
        directory.path().join("value.mjs"),
        "export const value = 42;",
    )
    .unwrap_or_else(|error| panic!("write imported module: {error}"));
    std::fs::write(
        &entry,
        "import { value } from './value.mjs'; console.log(value);",
    )
    .unwrap_or_else(|error| panic!("write ESM entry: {error}"));

    let output = pne()
        .arg(&entry)
        .output()
        .unwrap_or_else(|error| panic!("run ESM entry: {error}"));

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "42\n");
}

#[test]
fn esm_script_uses_package_import_exports_condition() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make module dir: {error}"));
    let package = directory.path().join("node_modules/example");
    std::fs::create_dir_all(&package).unwrap_or_else(|error| panic!("make package dir: {error}"));
    std::fs::write(
        package.join("package.json"),
        r#"{"name":"example","exports":{".":{"import":"./import.mjs","require":"./require.cjs"}}}"#,
    )
    .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    std::fs::write(
        package.join("import.mjs"),
        "export default 'import condition';",
    )
    .unwrap_or_else(|error| panic!("write import target: {error}"));
    std::fs::write(
        package.join("require.cjs"),
        "module.exports = 'require condition';",
    )
    .unwrap_or_else(|error| panic!("write require target: {error}"));
    let entry = directory.path().join("main.mjs");
    std::fs::write(&entry, "import value from 'example'; console.log(value);")
        .unwrap_or_else(|error| panic!("write ESM entry: {error}"));

    let output = pne()
        .arg(&entry)
        .output()
        .unwrap_or_else(|error| panic!("run ESM package import: {error}"));

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "import condition\n"
    );
}

#[test]
fn esm_script_evaluates_cyclic_modules_once() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make module dir: {error}"));
    let entry = directory.path().join("main.mjs");
    std::fs::write(
        directory.path().join("first.mjs"),
        "import './second.mjs'; globalThis.visits = (globalThis.visits ?? 0) + 1; export const first = true;",
    )
    .unwrap_or_else(|error| panic!("write first module: {error}"));
    std::fs::write(
        directory.path().join("second.mjs"),
        "import './first.mjs'; globalThis.visits = (globalThis.visits ?? 0) + 1;",
    )
    .unwrap_or_else(|error| panic!("write second module: {error}"));
    std::fs::write(
        &entry,
        "import './first.mjs'; console.log(globalThis.visits);",
    )
    .unwrap_or_else(|error| panic!("write ESM entry: {error}"));

    let output = pne()
        .arg(&entry)
        .output()
        .unwrap_or_else(|error| panic!("run cyclic ESM graph: {error}"));

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "2\n");
}

#[test]
fn esm_tsx_automatic_runtime_resolves_package_import() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make module dir: {error}"));
    let runtime = directory.path().join("node_modules/react");
    std::fs::create_dir_all(&runtime).unwrap_or_else(|error| panic!("make runtime dir: {error}"));
    std::fs::write(
        runtime.join("package.json"),
        r#"{"name":"react","exports":{"./jsx-runtime":"./jsx-runtime.js"},"type":"module"}"#,
    )
    .unwrap_or_else(|error| panic!("write runtime manifest: {error}"));
    std::fs::write(
        runtime.join("jsx-runtime.js"),
        "export const jsx = (type, props) => ({ type, props }); export const jsxs = jsx; export const Fragment = 'fragment';",
    )
    .unwrap_or_else(|error| panic!("write JSX runtime: {error}"));
    let entry = directory.path().join("main.tsx");
    std::fs::write(
        &entry,
        "/** @jsxRuntime automatic */\n/** @jsxImportSource react */\nconsole.log('before'); const view = <button>ready</button>; console.log(view.type, view.props.children);",
    )
    .unwrap_or_else(|error| panic!("write TSX entry: {error}"));

    let output = pne()
        .arg(&entry)
        .output()
        .unwrap_or_else(|error| panic!("run automatic JSX entry: {error}"));

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "before\nbutton ready\n",
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn esm_missing_module_reports_the_specifier() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make module dir: {error}"));
    let entry = directory.path().join("main.mjs");
    std::fs::write(&entry, "import './absent.mjs';")
        .unwrap_or_else(|error| panic!("write ESM entry: {error}"));

    let output = pne()
        .arg(&entry)
        .output()
        .unwrap_or_else(|error| panic!("run ESM entry with missing import: {error}"));

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("./absent.mjs"), "stderr: {stderr}");
}

#[test]
fn esm_syntax_error_fails_with_a_diagnostic() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("make module dir: {error}"));
    let entry = directory.path().join("invalid.mjs");
    std::fs::write(&entry, "export const value = ;")
        .unwrap_or_else(|error| panic!("write invalid ESM entry: {error}"));

    let output = pne()
        .arg(&entry)
        .output()
        .unwrap_or_else(|error| panic!("run invalid ESM entry: {error}"));

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("SyntaxError"), "stderr: {stderr}");
}
