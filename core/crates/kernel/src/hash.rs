//! Asset identity: one lowercase hex SHA-256 shared by every stored, archived
//! or delivered asset.

use sha2::{Digest, Sha256};

/// Raw 32-byte SHA-256 digest of `bytes`.
pub fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Lowercase hexadecimal SHA-256 of `bytes`.
///
/// Every stored, archived or delivered asset is identified by this exact text,
/// so callers compare it without normalizing case.
pub fn sha256_hex(bytes: &[u8]) -> String {
    sha256_bytes(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{sha256_bytes, sha256_hex};

    #[test]
    fn sha256_bytes_matches_sha256_hex() {
        let digest = sha256_bytes(b"boardstudio");
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, sha256_hex(b"boardstudio"));
    }
}
