//! RFC 4648 base32 without padding, for the pairing code.

use data_encoding::BASE32_NOPAD;

pub fn encode(bytes: &[u8]) -> String {
    BASE32_NOPAD.encode(bytes)
}

/// Accepts lower case and ignores dashes and whitespace, so a typed code still pairs. Anything
/// else, including non-zero padding bits, is refused.
pub fn decode(text: &str) -> Option<Vec<u8>> {
    let clean: String = text
        .chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    BASE32_NOPAD.decode(clean.as_bytes()).ok()
}
