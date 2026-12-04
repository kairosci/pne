//! End-to-end digest computation and integrity verification.

use cas::integrity::IntegrityHash;
use node_compat::crypto::{
    DigestAlgorithm, DigestEncoding, HashContext, HashContextError, HmacAlgorithm, digest,
    hmac_digest, hmac_verify, random_bytes, timing_safe_equal, verify_integrity,
};

#[test]
fn computes_common_hash_encodings_and_verifies_package_integrity() {
    let payload = b"abc";
    assert_eq!(
        digest(payload, DigestAlgorithm::Sha256, DigestEncoding::Hex),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        digest(payload, DigestAlgorithm::Sha384, DigestEncoding::Hex),
        "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
    );
    assert_eq!(
        digest(payload, DigestAlgorithm::Sha512, DigestEncoding::Base64),
        "3a81oZNherrMQXNJriBBMRLm+k6JqX6iCp7u5ktV05ohkpkqJ0/BqDa6PCOj/uu9RU1EI2Q86A4qmslPpUyknw=="
    );
    assert_eq!(
        digest(payload, DigestAlgorithm::Blake3, DigestEncoding::Base64Url),
        "ZDezrDhGUTP_tjt1JzqNtUjFWEZdedsD_TWcbNW9nYU"
    );
    let package_integrity = IntegrityHash::sha512(payload);
    assert!(verify_integrity(payload, &package_integrity));
    assert!(!verify_integrity(b"changed", &package_integrity));
}

#[test]
fn streaming_hash_accepts_chunks_and_finalizes_once() {
    for algorithm in [
        DigestAlgorithm::Sha256,
        DigestAlgorithm::Sha384,
        DigestAlgorithm::Sha512,
        DigestAlgorithm::Blake3,
    ] {
        let mut context = HashContext::new(algorithm);
        assert_eq!(context.update(b"a"), Ok(()));
        assert_eq!(context.update(b"bc"), Ok(()));
        assert_eq!(
            context.digest(DigestEncoding::Hex),
            Ok(digest(b"abc", algorithm, DigestEncoding::Hex))
        );
        assert_eq!(
            context.update(b"after"),
            Err(HashContextError::AlreadyFinalized)
        );
        assert_eq!(
            context.digest(DigestEncoding::Hex),
            Err(HashContextError::AlreadyFinalized)
        );
    }
}

#[test]
fn computes_node_compatible_hmac_sha256() {
    let key = [0x0b; 20];
    assert_eq!(
        hmac_digest(
            &key,
            b"Hi There",
            HmacAlgorithm::Sha256,
            DigestEncoding::Hex,
        )
        .unwrap_or_else(|error| panic!("compute HMAC: {error}")),
        "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
    );
}

#[test]
fn compares_equal_length_values_and_rejects_mismatched_lengths() {
    assert_eq!(timing_safe_equal(b"same", b"same"), Ok(true));
    assert_eq!(timing_safe_equal(b"same", b"sAme"), Ok(false));
    assert!(matches!(
        timing_safe_equal(b"short", b"longer"),
        Err(node_compat::crypto::TimingSafeEqualError::LengthMismatch { left: 5, right: 6 })
    ));
}

#[test]
fn obtains_random_bytes_from_the_operating_system() {
    assert!(random_bytes(0).is_ok_and(|bytes| bytes.is_empty()));
    let first = random_bytes(32).unwrap_or_else(|error| panic!("generate random bytes: {error}"));
    let second = random_bytes(32).unwrap_or_else(|error| panic!("generate random bytes: {error}"));
    assert_eq!(first.len(), 32);
    assert_ne!(first, second);
}

#[test]
fn verifies_hmac_without_returning_a_computed_signature() {
    let key = b"shared secret";
    let signature = hmac_digest(
        key,
        b"package metadata",
        HmacAlgorithm::Sha512,
        DigestEncoding::Hex,
    )
    .unwrap_or_else(|error| panic!("compute HMAC: {error}"));
    let signature = hex::decode(signature).unwrap_or_else(|error| panic!("decode HMAC: {error}"));
    assert!(
        hmac_verify(key, b"package metadata", &signature, HmacAlgorithm::Sha512,)
            .unwrap_or_else(|error| panic!("verify HMAC: {error}"))
    );
    assert!(
        !hmac_verify(key, b"changed metadata", &signature, HmacAlgorithm::Sha512,)
            .unwrap_or_else(|error| panic!("reject changed payload: {error}"))
    );
}
