//! The row fingerprint the sync snapshot stores. Port of `hashRow` in the
//! web's `lib/merge.ts`: cyrb53, a small, fast, non-cryptographic 53-bit hash.
//!
//! The only question ever asked of these values is "did this row change?".
//! An accidental collision between two versions of one row would cost one
//! edit not being pushed, not corruption, and at 53 bits it's far rarer than
//! anything else here failing.
//!
//! JavaScript hashes UTF-16 code units (`charCodeAt`), so this walks
//! `encode_utf16`, and `Math.imul` is a wrapping 32-bit multiply. The output
//! is checked against fixtures produced by the web's own function
//! (`tests/fixtures/sync-hash-vectors.json`).

/// cyrb53 of `input`, in base 36 like the web's `toString(36)`.
pub fn hash_row(input: &str) -> String {
    let (mut h1, mut h2): (u32, u32) = (0xdead_beef, 0x41c6_ce57);
    for ch in input.encode_utf16() {
        let ch = u32::from(ch);
        h1 = (h1 ^ ch).wrapping_mul(2_654_435_761);
        h2 = (h2 ^ ch).wrapping_mul(1_597_334_677);
    }
    h1 = (h1 ^ (h1 >> 16)).wrapping_mul(2_246_822_507) ^ (h2 ^ (h2 >> 13)).wrapping_mul(3_266_489_909);
    h2 = (h2 ^ (h2 >> 16)).wrapping_mul(2_246_822_507) ^ (h1 ^ (h1 >> 13)).wrapping_mul(3_266_489_909);
    let n = 4_294_967_296_u64 * u64::from(2_097_151 & h2) + u64::from(h1);
    base36(n)
}

fn base36(mut n: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while n > 0 {
        out.push(DIGITS[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_web_function_byte_for_byte() {
        let raw = include_str!("../../../tests/fixtures/sync-hash-vectors.json");
        let vectors: serde_json::Value = serde_json::from_str(raw).unwrap();
        let vectors = vectors.as_array().unwrap();
        assert!(vectors.len() >= 10);
        for v in vectors {
            let input = v["input"].as_str().unwrap();
            assert_eq!(hash_row(input), v["hash"].as_str().unwrap(), "input {input:?}");
        }
    }

    // lib/merge.test.ts
    #[test]
    fn is_stable_and_separates_one_character() {
        assert_eq!(hash_row("hello"), hash_row("hello"));
        assert_ne!(hash_row("Essay 1"), hash_row("Essay 2"));
        assert!(!hash_row("").is_empty());
    }
}
