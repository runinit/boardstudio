//! Deterministic SHA-256 content fingerprinting for serializable inputs.

/// Compute the SHA-256 content fingerprint of a serializable value.
pub(crate) fn content_fingerprint(input: &impl serde::Serialize) -> Option<[u8; 32]> {
    let bytes = serde_json::to_vec(input).ok()?;
    Some(boardstudio_core_kernel::hash::sha256_bytes(&bytes))
}
