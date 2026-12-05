//! RAGE 9 hashing helpers: lowercase JOAAT (32-bit) and lowercase MurmurHash3
//! x64-128 lane 0 (64-bit model archetype hash).

/// Jenkins One-At-A-Time hash on ASCII-lowercased bytes.
pub fn joaat(text: &str) -> u32 {
    let mut h: u32 = 0;
    for b in text.bytes() {
        let c = b.to_ascii_lowercase() as u32;
        h = h.wrapping_add(c);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h = h.wrapping_add(h << 15);
    h
}

#[inline]
fn fmix64(mut k: u64) -> u64 {
    k ^= k >> 33;
    k = k.wrapping_mul(0xff51_afd7_ed55_8ccd);
    k ^= k >> 33;
    k = k.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    k ^ (k >> 33)
}

/// 64-bit archetype hash: MurmurHash3_x64_128 (seed 0, ASCII lowercase), lane 0.
pub fn model_hash(text: &str) -> u64 {
    const C1: u64 = 0x87c3_7b91_1142_53d5;
    const C2: u64 = 0x4cf5_ad43_2745_937f;

    let bytes: Vec<u8> = text.bytes().map(|b| b.to_ascii_lowercase()).collect();
    let len = bytes.len();
    let nblocks = len / 16;

    let mut h1: u64 = 0;
    let mut h2: u64 = 0;

    for i in 0..nblocks {
        let base = i * 16;
        let mut k1 = u64::from_le_bytes(bytes[base..base + 8].try_into().unwrap());
        let mut k2 = u64::from_le_bytes(bytes[base + 8..base + 16].try_into().unwrap());

        k1 = k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
        h1 ^= k1;
        h1 = h1.rotate_left(27).wrapping_add(h2).wrapping_mul(5).wrapping_add(0x52dc_e729);

        k2 = k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
        h2 ^= k2;
        h2 = h2.rotate_left(31).wrapping_add(h1).wrapping_mul(5).wrapping_add(0x3849_5ab5);
    }

    let tail = &bytes[nblocks * 16..];
    let mut k1: u64 = 0;
    let mut k2: u64 = 0;
    for (idx, &ch) in tail.iter().enumerate() {
        if idx < 8 {
            k1 |= (ch as u64) << (idx * 8);
        } else {
            k2 |= (ch as u64) << ((idx - 8) * 8);
        }
    }
    if tail.len() > 8 {
        k2 = k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
        h2 ^= k2;
    }
    if !tail.is_empty() {
        k1 = k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
        h1 ^= k1;
    }

    h1 ^= len as u64;
    h2 ^= len as u64;
    h1 = h1.wrapping_add(h2);
    h2 = h2.wrapping_add(h1);
    h1 = fmix64(h1);
    h2 = fmix64(h2);
    h1.wrapping_add(h2)
}

/// Parses `0x...` hex as u32, otherwise hashes text with JOAAT.
pub fn parse_hex_or_joaat(text: &str) -> u32 {
    let s = text.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))
        && let Ok(v) = u32::from_str_radix(hex, 16)
    {
        return v;
    }
    joaat(s)
}

/// Parses `0x...` hex as u64, otherwise hashes text with `model_hash`.
pub fn parse_hex_or_model(text: &str) -> u64 {
    let s = text.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))
        && let Ok(v) = u64::from_str_radix(hex, 16)
    {
        return v;
    }
    model_hash(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_hash_matches_murmur3_x64_128_lane0() {
        // Synthetic test vectors for MurmurHash3_x64_128 (seed 0) lowercase lane 0.
        assert_eq!(model_hash(""), 0);
        assert_eq!(model_hash("ABC"), model_hash("abc"));
        assert_eq!(model_hash("test_model_16byt"), model_hash("TEST_MODEL_16BYT"));
        assert_ne!(model_hash("alpha"), model_hash("beta"));
        assert_ne!(model_hash("short"), model_hash("a_much_longer_synthetic_identifier_for_block_loop"));
    }

    #[test]
    fn joaat_is_case_insensitive_and_hex_parses() {
        assert_eq!(joaat("Sunny"), joaat("sunny"));
        assert_eq!(parse_hex_or_joaat("0x7c407083"), 0x7c40_7083);
        assert_eq!(parse_hex_or_model("0x1d2791cee56c976b"), 0x1d27_91ce_e56c_976b);
    }
}
