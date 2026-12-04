//! End-to-end tests for host-independent Node path flavors.

use node_compat::path::{posix, win32};

#[test]
fn posix_paths_keep_posix_separators_on_every_host() {
    assert_eq!(posix::normalize("/alpha//beta/../gamma/"), "/alpha/gamma/");
    assert_eq!(posix::normalize("../../alpha/../beta"), "../../beta");
    assert_eq!(posix::join(["/alpha", "beta", "../gamma"]), "/alpha/gamma");
    assert!(posix::is_absolute("/alpha"));
    assert!(!posix::is_absolute(r"C:\alpha"));
}

#[test]
fn windows_paths_keep_windows_separators_on_every_host() {
    assert_eq!(
        win32::normalize(r"C:\alpha\\beta\..\gamma\"),
        r"C:\alpha\gamma\"
    );
    assert_eq!(win32::normalize(r"alpha\..\beta"), r"beta");
    assert!(win32::is_absolute(r"C:\alpha"));
    assert!(win32::is_absolute(r"\\server\share\alpha"));
    assert!(!win32::is_absolute(r"C:alpha"));
    assert!(!win32::is_absolute(r"\alpha"));
}
