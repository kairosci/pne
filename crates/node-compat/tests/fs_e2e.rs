//! End-to-end filesystem workflow used by package installation tooling.

use node_compat::fs;

#[test]
fn creates_updates_moves_and_removes_a_package_file() {
    let workspace =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary workspace: {error}"));
    let package_directory = workspace.path().join("node_modules/demo");
    fs::create_directory(&package_directory)
        .unwrap_or_else(|error| panic!("create package directory: {error}"));
    let original = package_directory.join("package.json");
    fs::write_file(&original, br#"{"name":"demo"}"#)
        .unwrap_or_else(|error| panic!("write package manifest: {error}"));
    fs::append_file(&original, b"\n")
        .unwrap_or_else(|error| panic!("append manifest newline: {error}"));
    assert_eq!(
        fs::read_file(&original).unwrap_or_else(|error| panic!("read package manifest: {error}")),
        b"{\"name\":\"demo\"}\n"
    );
    let copy = package_directory.join("package.json.copy");
    assert_eq!(
        fs::copy_file(&original, &copy)
            .unwrap_or_else(|error| panic!("copy package manifest: {error}")),
        b"{\"name\":\"demo\"}\n".len() as u64
    );
    assert_eq!(
        fs::read_file(&copy).unwrap_or_else(|error| panic!("read copied manifest: {error}")),
        b"{\"name\":\"demo\"}\n"
    );
    assert!(
        fs::metadata(&original)
            .unwrap_or_else(|error| panic!("read package metadata: {error}"))
            .is_file()
    );
    let entries = fs::read_directory(&package_directory)
        .unwrap_or_else(|error| panic!("read package directory: {error}"));
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["package.json", "package.json.copy"]
    );
    #[cfg(unix)]
    {
        let alias = package_directory.join("manifest-link");
        fs::create_symlink(&original, &alias, false)
            .unwrap_or_else(|error| panic!("create manifest symlink: {error}"));
        assert!(
            fs::metadata(&alias)
                .unwrap_or_else(|error| panic!("read symlink metadata: {error}"))
                .is_symlink()
        );
        assert_eq!(
            fs::read_link(&alias).unwrap_or_else(|error| panic!("read manifest symlink: {error}")),
            original
        );
        assert_eq!(
            fs::canonicalize(&alias)
                .unwrap_or_else(|error| panic!("canonicalize symlink: {error}")),
            fs::canonicalize(&original)
                .unwrap_or_else(|error| panic!("canonicalize manifest: {error}"))
        );
        fs::remove_file(&alias).unwrap_or_else(|error| panic!("remove manifest symlink: {error}"));
    }
    let published = package_directory.join("package.json.published");
    fs::rename(&original, &published)
        .unwrap_or_else(|error| panic!("publish package manifest: {error}"));
    fs::remove_file(&published).unwrap_or_else(|error| panic!("remove package manifest: {error}"));
    fs::remove_file(&copy).unwrap_or_else(|error| panic!("remove copied manifest: {error}"));
    fs::remove_directory(&package_directory)
        .unwrap_or_else(|error| panic!("remove package directory: {error}"));
    assert!(!package_directory.exists());
}

#[test]
fn asynchronous_file_operations_complete_through_an_executor() {
    let workspace =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary async workspace: {error}"));
    let package_directory = workspace.path().join("node_modules/async-demo");
    let executor = async_executor::Executor::new();
    let operation_directory = package_directory.clone();
    futures_lite::future::block_on(executor.run(async move {
        fs::create_directory_async(&operation_directory)
            .await
            .unwrap_or_else(|error| panic!("create async package directory: {error}"));
        let source = operation_directory.join("package.json");
        let copied = operation_directory.join("package.json.copy");
        let published = operation_directory.join("package.json.published");
        fs::write_file_async(&source, br#"{"name":"async-demo"}"#)
            .await
            .unwrap_or_else(|error| panic!("write async package manifest: {error}"));
        assert_eq!(
            fs::read_file_async(&source)
                .await
                .unwrap_or_else(|error| panic!("read async package manifest: {error}")),
            br#"{"name":"async-demo"}"#
        );
        assert_eq!(
            fs::copy_file_async(&source, &copied)
                .await
                .unwrap_or_else(|error| panic!("copy async package manifest: {error}")),
            br#"{"name":"async-demo"}"#.len() as u64
        );
        fs::rename_async(&copied, &published)
            .await
            .unwrap_or_else(|error| panic!("rename async package manifest: {error}"));
        assert_eq!(
            fs::read_file_async(&published)
                .await
                .unwrap_or_else(|error| panic!("read published async manifest: {error}")),
            br#"{"name":"async-demo"}"#
        );
        fs::remove_file_async(&source)
            .await
            .unwrap_or_else(|error| panic!("remove async source manifest: {error}"));
        fs::remove_directory_async(&operation_directory)
            .await
            .unwrap_or_else(|error| panic!("remove async package directory: {error}"));
    }));
    assert!(!package_directory.exists());
}
