//! End-to-end filesystem rollback scenario for a failed store installation.

use std::path::Path;

use cas::address::ContentAddress;
use cas::store::{StoreConfig, StorePath, StoreReader};
use cas::transaction::StoreTransaction;

fn make_writable(path: &Path) -> std::io::Result<()> {
    let mut permissions = std::fs::metadata(path)?.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(permissions.mode() | 0o200);
    }
    #[cfg(not(unix))]
    permissions.set_readonly(false);
    std::fs::set_permissions(path, permissions)
}

#[test]
fn failed_commit_rolls_back_blobs_published_earlier_in_the_transaction() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let root = StorePath::new(directory.path())
        .unwrap_or_else(|error| panic!("typed store root: {error}"));
    let config =
        StoreConfig::new(root.as_path(), 2).unwrap_or_else(|error| panic!("store config: {error}"));
    let first = b"first";
    let second = (0_u64..)
        .map(u64::to_le_bytes)
        .find(|candidate| {
            ContentAddress::hash(candidate).to_hex()[..2]
                != ContentAddress::hash(first).to_hex()[..2]
        })
        .unwrap_or_else(|| panic!("distinct shard candidate"));
    let first_address = ContentAddress::hash(first);
    let second_address = ContentAddress::hash(&second);
    let blocking_parent = config
        .path_for(second_address)
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| panic!("address parent"));
    std::fs::create_dir_all(directory.path()).unwrap_or_else(|error| panic!("store root: {error}"));
    std::fs::write(&blocking_parent, b"blocks directory creation")
        .unwrap_or_else(|error| panic!("blocker file: {error}"));
    let mut transaction = StoreTransaction::begin(config.clone())
        .unwrap_or_else(|error| panic!("transaction: {error}"));
    transaction
        .stage_bytes(first)
        .unwrap_or_else(|error| panic!("stage first: {error}"));
    transaction
        .stage_bytes(&second)
        .unwrap_or_else(|error| panic!("stage second: {error}"));
    assert!(transaction.commit().is_err());
    assert!(!config.path_for(first_address).exists());
    let first_shard = config
        .path_for(first_address)
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| panic!("first shard"));
    assert!(!first_shard.exists());
}

#[test]
fn failed_final_publication_rolls_back_newly_committed_blobs() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let config = StoreConfig::new(directory.path(), 2)
        .unwrap_or_else(|error| panic!("store config: {error}"));
    let mut transaction = StoreTransaction::begin(config.clone())
        .unwrap_or_else(|error| panic!("transaction: {error}"));
    let address = transaction
        .stage_bytes(b"package payload")
        .unwrap_or_else(|error| panic!("stage package: {error}"));
    let publication =
        transaction.commit_with(|| Err(std::io::Error::other("package rename failed")));
    assert!(publication.is_err());
    assert!(!config.path_for(address).exists());
    assert_eq!(
        std::fs::read_dir(directory.path())
            .map(|entries| entries.count())
            .unwrap_or_else(|error| panic!("list rolled back store: {error}")),
        0
    );
}

#[test]
fn store_reader_detects_a_blob_changed_after_commit() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let config = StoreConfig::new(directory.path(), 2)
        .unwrap_or_else(|error| panic!("store config: {error}"));
    let mut transaction = StoreTransaction::begin(config.clone())
        .unwrap_or_else(|error| panic!("transaction: {error}"));
    let address = transaction
        .stage_bytes(b"valid blob")
        .unwrap_or_else(|error| panic!("stage blob: {error}"));
    transaction
        .commit()
        .unwrap_or_else(|error| panic!("commit blob: {error}"));
    let reader = StoreReader::new(config.clone());
    assert!(reader.verify(address).is_ok());
    let blob_path = config.path_for(address);
    std::fs::remove_file(&blob_path)
        .unwrap_or_else(|error| panic!("remove original blob: {error}"));
    std::fs::write(config.path_for(address), b"tampered blob")
        .unwrap_or_else(|error| panic!("tamper blob: {error}"));
    assert!(matches!(
        reader.verify(address),
        Err(cas::store::StoreReadError::IntegrityMismatch { expected, .. }) if expected == address
    ));
}

#[test]
fn store_reader_rejects_a_configuration_with_a_different_persisted_shard_width() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let original_config = StoreConfig::new(directory.path(), 1)
        .unwrap_or_else(|error| panic!("original store config: {error}"));
    let mut transaction = StoreTransaction::begin(original_config)
        .unwrap_or_else(|error| panic!("transaction: {error}"));
    let address = transaction
        .stage_bytes(b"persisted store layout")
        .unwrap_or_else(|error| panic!("stage content: {error}"));
    transaction
        .commit()
        .unwrap_or_else(|error| panic!("commit content: {error}"));

    let incompatible_config = StoreConfig::new(directory.path(), 2)
        .unwrap_or_else(|error| panic!("incompatible store config: {error}"));
    let result = StoreReader::new(incompatible_config).verify(address);
    let error = result
        .err()
        .unwrap_or_else(|| panic!("incompatible layout was accepted"));
    assert!(error.to_string().contains("layout"));
}

#[test]
fn a_new_transaction_repairs_a_corrupted_blob_at_its_content_address() {
    let directory =
        tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
    let config = StoreConfig::new(directory.path(), 2)
        .unwrap_or_else(|error| panic!("store config: {error}"));
    let content = b"original content";
    let address = ContentAddress::hash(content);
    let mut initial = StoreTransaction::begin(config.clone())
        .unwrap_or_else(|error| panic!("initial transaction: {error}"));
    initial
        .stage_bytes(content)
        .unwrap_or_else(|error| panic!("stage original content: {error}"));
    initial
        .commit()
        .unwrap_or_else(|error| panic!("commit original content: {error}"));

    let blob_path = config.path_for(address);
    make_writable(&blob_path).unwrap_or_else(|error| panic!("make blob writable: {error}"));
    std::fs::write(&blob_path, b"corrupted content")
        .unwrap_or_else(|error| panic!("corrupt existing blob: {error}"));
    assert!(StoreReader::new(config.clone()).verify(address).is_err());

    let mut repair = StoreTransaction::begin(config.clone())
        .unwrap_or_else(|error| panic!("repair transaction: {error}"));
    repair
        .stage_bytes(content)
        .unwrap_or_else(|error| panic!("restage original content: {error}"));
    repair
        .commit()
        .unwrap_or_else(|error| panic!("commit repaired content: {error}"));

    let reader = StoreReader::new(config.clone());
    assert!(reader.verify(address).is_ok());

    make_writable(&config.path_for(address))
        .unwrap_or_else(|error| panic!("make repaired blob writable: {error}"));
    std::fs::write(config.path_for(address), b"corrupted again")
        .unwrap_or_else(|error| panic!("corrupt repaired blob: {error}"));

    let mut failing_repair = StoreTransaction::begin(config.clone())
        .unwrap_or_else(|error| panic!("failing repair transaction: {error}"));
    failing_repair
        .stage_bytes(content)
        .unwrap_or_else(|error| panic!("stage content for failing repair: {error}"));
    let result = failing_repair.commit_with(|| Err(std::io::Error::other("publication failed")));
    assert!(result.is_err());
    assert_eq!(
        std::fs::read(config.path_for(address))
            .unwrap_or_else(|error| panic!("read rolled-back blob: {error}")),
        b"corrupted again"
    );
}
