//! Hashes, attention identifiers and base64url for the assistant protocol.

use sha2::{Digest, Sha256};

pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

pub fn hex(bytes: &[u8]) -> String {
    xenolib_text::utf16::hex(bytes)
}

/// Stable within one assistant's view, without exposing the underlying IDs.
pub fn attention_id(key: &[u8], parts: &str) -> String {
    let mac = xenolib_model::ids::hmac_sha256(key, parts.as_bytes());
    format!("att_{}", hex(&mac[..12]))
}

const B64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Buffer's "base64url": no padding.
pub fn b64url(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..=c.len() {
            out.push(B64URL[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

/// Buffer.from(text, "base64url"), as Node reads it: characters outside
/// the alphabet are skipped, and it stops at the first `=`.
pub fn b64url_decode(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => break,
            _ => continue,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attention_ids_keep_the_wire_format_and_depend_on_the_assistant_key() {
        let id = attention_id(b"test scope", "project:atlas");
        assert_eq!(id, "att_837d22f469710f40f328db76");
        assert_ne!(id, attention_id(b"other scope", "project:atlas"));
    }

    #[test]
    fn base64url_both_ways() {
        for s in ["", "f", "fo", "foo", "foob", "fooba", "foobar", "\u{ff}\u{fe}"] {
            assert_eq!(b64url_decode(&b64url(s.as_bytes())), s.as_bytes());
        }
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
    }
}
