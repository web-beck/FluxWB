//! File hashes used to identify content: SHA-1 and SHA-512 for Modrinth, and the
//! CurseForge fingerprint (MurmurHash2, seed 1, over the file with whitespace removed).

use sha1::{Digest, Sha1};
use sha2::Sha512;

use crate::util::hex;

pub struct Hashes {
    pub sha1: String,
    pub sha512: String,
    pub fingerprint: u32,
}

pub fn hash(bytes: &[u8]) -> Hashes {
    Hashes {
        sha1: hex(&Sha1::digest(bytes)),
        sha512: hex(&Sha512::digest(bytes)),
        fingerprint: curseforge_fingerprint(bytes),
    }
}

pub fn curseforge_fingerprint(bytes: &[u8]) -> u32 {
    let filtered: Vec<u8> = bytes.iter().copied().filter(|b| !matches!(b, 9 | 10 | 13 | 32)).collect();
    murmur2(&filtered, 1)
}

/// MurmurHash2 (32-bit), as in Austin Appleby's reference implementation.
fn murmur2(data: &[u8], seed: u32) -> u32 {
    const M: u32 = 0x5bd1_e995;
    let mut h = seed ^ data.len() as u32;
    let mut chunks = data.chunks_exact(4);
    for c in &mut chunks {
        let mut k = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        k = k.wrapping_mul(M);
        k ^= k >> 24;
        k = k.wrapping_mul(M);
        h = h.wrapping_mul(M) ^ k;
    }
    let rest = chunks.remainder();
    if rest.len() >= 3 {
        h ^= u32::from(rest[2]) << 16;
    }
    if rest.len() >= 2 {
        h ^= u32::from(rest[1]) << 8;
    }
    if let Some(&b) = rest.first() {
        h ^= u32::from(b);
        h = h.wrapping_mul(M);
    }
    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^ (h >> 15)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha_known_values() {
        let h = hash(b"abc");
        assert_eq!(h.sha1, "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert!(h.sha512.starts_with("ddaf35a193617aba"));
    }

    /// Expected values cross-checked against the independent `murmurhash` npm package (v2).
    #[test]
    fn murmur2_known_values() {
        assert_eq!(murmur2(b"", 1), 0x5bd1_5e36);
        assert_eq!(murmur2(b"a", 1), 0x2550_b18c);
        assert_eq!(murmur2(b"hello world", 1), 0x83ea_5dee);
        assert_eq!(murmur2(b"The quick brown fox jumps over the lazy dog", 1), 0x1e10_49e7);
    }

    #[test]
    fn fingerprint_ignores_whitespace() {
        assert_eq!(curseforge_fingerprint(b"a b\tc\r\nd"), murmur2(b"abcd", 1));
    }
}
