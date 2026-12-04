//! End-to-end snapshot checks for the current process state.

use std::collections::BTreeMap;
use std::ffi::OsString;

use node_compat::process::ProcessInfo;

#[test]
fn captures_current_process_identity_arguments_and_environment() {
    let process =
        ProcessInfo::capture().unwrap_or_else(|error| panic!("capture process state: {error}"));
    let expected_environment = std::env::vars_os().collect::<BTreeMap<OsString, OsString>>();
    assert_eq!(process.process_id(), std::process::id());
    assert_eq!(
        process.current_directory(),
        std::env::current_dir().unwrap_or_else(|error| panic!("current directory: {error}"))
    );
    assert_eq!(
        process.executable(),
        std::env::current_exe().unwrap_or_else(|error| panic!("current executable: {error}"))
    );
    assert_eq!(
        process.arguments(),
        std::env::args_os().collect::<Vec<_>>().as_slice()
    );
    assert_eq!(process.environment(), &expected_environment);
}
