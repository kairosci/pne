//! End-to-end child process execution and output capture.

use std::io::Read;

use node_compat::process::{LifecycleExecutor, ProcessCommandBuilder};

#[test]
fn runs_a_real_child_and_captures_its_exit_status_and_output() {
    if std::env::var_os("PNE_PROCESS_PROBE").is_some() {
        assert_eq!(
            std::env::var("PNE_PROCESS_VALUE")
                .unwrap_or_else(|error| panic!("child environment variable: {error}")),
            "injected"
        );
        assert_eq!(
            std::env::current_dir()
                .unwrap_or_else(|error| panic!("child working directory: {error}")),
            std::path::PathBuf::from(
                std::env::var_os("PNE_PROCESS_DIRECTORY")
                    .unwrap_or_else(|| panic!("child directory variable"))
            )
        );
        return;
    }
    let executable = std::env::current_exe()
        .unwrap_or_else(|error| panic!("current test executable path: {error}"));
    let working_directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary child directory: {error}"));
    let working_directory_path = std::fs::canonicalize(working_directory.path())
        .unwrap_or_else(|error| panic!("canonicalize temporary child directory: {error}"));
    let output = ProcessCommandBuilder::new(executable)
        .argument("--exact")
        .argument("runs_a_real_child_and_captures_its_exit_status_and_output")
        .argument("--nocapture")
        .current_directory(&working_directory_path)
        .environment_variable("PNE_PROCESS_PROBE", "1")
        .environment_variable("PNE_PROCESS_VALUE", "injected")
        .environment_variable(
            "PNE_PROCESS_DIRECTORY",
            working_directory_path
                .to_str()
                .unwrap_or_else(|| panic!("child directory path")),
        )
        .output()
        .unwrap_or_else(|error| panic!("run child process: {error}"));
    assert!(
        output.success,
        "child exited with {:?}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status, Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("runs_a_real_child_and_captures_its_exit_status_and_output"));
    assert!(output.stderr.is_empty());
}

#[test]
fn process_spawn_probe() {
    if std::env::var_os("PNE_SPAWN_PROBE").is_some() {
        println!("spawn-child-output");
    }
}

#[test]
fn spawns_a_child_with_streams_and_waits_for_its_exit() {
    let executable = std::env::current_exe()
        .unwrap_or_else(|error| panic!("current test executable path: {error}"));
    let mut child = ProcessCommandBuilder::new(executable)
        .argument("--exact")
        .argument("process_spawn_probe")
        .argument("--nocapture")
        .environment_variable("PNE_SPAWN_PROBE", "1")
        .spawn()
        .unwrap_or_else(|error| panic!("spawn child process: {error}"));
    let mut output = String::new();
    child
        .stdout()
        .unwrap_or_else(|| panic!("child stdout pipe"))
        .read_to_string(&mut output)
        .unwrap_or_else(|error| panic!("read child stdout: {error}"));
    let status = child
        .wait()
        .unwrap_or_else(|error| panic!("wait for child process: {error}"));
    assert!(status.success);
    assert_eq!(status.status, Some(0));
    assert!(output.contains("spawn-child-output"));
}

#[test]
fn lifecycle_hooks_receive_package_name_version_and_event_environment() {
    let package = tempfile::tempdir().unwrap_or_else(|error| panic!("temporary package: {error}"));
    let script = if cfg!(windows) {
        "echo %npm_package_name%:%npm_package_version%:%npm_lifecycle_event%>lifecycle.txt"
    } else {
        "printf $npm_package_name:$npm_package_version:$npm_lifecycle_event > lifecycle.txt"
    };
    std::fs::write(
        package.path().join("package.json"),
        format!("{{\"name\":\"runtime-demo\",\"version\":\"3.4.5\",\"scripts\":{{\"postinstall\":\"{script}\"}}}}"),
    )
    .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    LifecycleExecutor::new(package.path())
        .run_manifest(&package.path().join("package.json"))
        .unwrap_or_else(|error| panic!("run package lifecycle: {error}"));
    let expected = if cfg!(windows) {
        "runtime-demo:3.4.5:postinstall\r\n"
    } else {
        "runtime-demo:3.4.5:postinstall"
    };
    assert_eq!(
        std::fs::read_to_string(package.path().join("lifecycle.txt"))
            .unwrap_or_else(|error| panic!("read lifecycle output: {error}")),
        expected
    );
}

#[cfg(unix)]
#[test]
fn lifecycle_executor_uses_the_configured_shell() {
    let package = tempfile::tempdir().unwrap_or_else(|error| panic!("temporary package: {error}"));
    std::fs::write(
        package.path().join("package.json"),
        "{\"scripts\":{\"install\":\"printf configured > shell.txt\"}}",
    )
    .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    LifecycleExecutor::new(package.path())
        .shell("sh")
        .run_manifest(&package.path().join("package.json"))
        .unwrap_or_else(|error| panic!("run package lifecycle: {error}"));
    assert_eq!(
        std::fs::read_to_string(package.path().join("shell.txt"))
            .unwrap_or_else(|error| panic!("read lifecycle output: {error}")),
        "configured"
    );
}

#[test]
fn lifecycle_executor_does_not_invent_a_package_name() {
    let package = tempfile::tempdir().unwrap_or_else(|error| panic!("temporary package: {error}"));
    let script = if cfg!(windows) {
        "echo [%npm_package_name%]>name.txt"
    } else {
        "printf '[%s]' \"$npm_package_name\" > name.txt"
    };
    std::fs::write(
        package.path().join("package.json"),
        serde_json::json!({"scripts": {"install": script}}).to_string(),
    )
    .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    LifecycleExecutor::new(package.path())
        .run_manifest(&package.path().join("package.json"))
        .unwrap_or_else(|error| panic!("run package lifecycle: {error}"));
    let expected = if cfg!(windows) { "[]\r\n" } else { "[]" };
    assert_eq!(
        std::fs::read_to_string(package.path().join("name.txt"))
            .unwrap_or_else(|error| panic!("read lifecycle output: {error}")),
        expected
    );
}

#[test]
fn lifecycle_executor_exports_supported_manifest_environment_fields() {
    let package = tempfile::tempdir().unwrap_or_else(|error| panic!("temporary package: {error}"));
    let script = if cfg!(windows) {
        "echo %npm_package_config_port%:%npm_package_engines_node%:%npm_package_bin_demo%>manifest-env.txt"
    } else {
        "printf '%s:%s:%s' \"$npm_package_config_port\" \"$npm_package_engines_node\" \"$npm_package_bin_demo\" > manifest-env.txt"
    };
    let manifest = serde_json::json!({
        "name": "demo",
        "version": "4.2.0",
        "config": {"port": "8080"},
        "engines": {"node": ">=20"},
        "bin": {"demo": "./bin/demo"},
        "scripts": {"install": script}
    });
    std::fs::write(package.path().join("package.json"), manifest.to_string())
        .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    LifecycleExecutor::new(package.path())
        .run_manifest(&package.path().join("package.json"))
        .unwrap_or_else(|error| panic!("run package lifecycle: {error}"));
    let expected = if cfg!(windows) {
        "8080:>=20:./bin/demo\r\n"
    } else {
        "8080:>=20:./bin/demo"
    };
    assert_eq!(
        std::fs::read_to_string(package.path().join("manifest-env.txt"))
            .unwrap_or_else(|error| panic!("read lifecycle output: {error}")),
        expected
    );
}
