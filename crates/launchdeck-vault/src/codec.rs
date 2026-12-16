//! Base64 for keyfile bytes in the body, Crockford base32 for the recovery
//! key, and UTC timestamps for entries. Small enough not to need a crate.

use zeroize::Zeroizing;

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub(crate) fn base64_encode(bytes: &[u8]) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(bytes.len().div_ceil(3) * 4));
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub(crate) fn base64_decode(text: &str) -> Option<Zeroizing<Vec<u8>>> {
    let t = text.as_bytes();
    if !t.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Zeroizing::new(Vec::with_capacity(t.len() / 4 * 3));
    for (index, chunk) in t.chunks(4).enumerate() {
        let last = index == t.len() / 4 - 1;
        let pad = chunk.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut n = 0u32;
        for &c in &chunk[..4 - pad] {
            let v = B64.iter().position(|&b| b == c)? as u32;
            n = (n << 6) | v;
        }
        n <<= 6 * pad as u32;
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..3 - pad]);
    }
    Some(out)
}

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// 32 bytes → 52 characters in groups of four, separated by `-` (Q17).
pub(crate) fn base32_encode(bytes: &[u8; 32]) -> Zeroizing<String> {
    let mut plain = Zeroizing::new(String::with_capacity(52));
    let mut acc = 0u32;
    let mut bits = 0;
    for &b in bytes {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            plain.push(CROCKFORD[((acc >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        plain.push(CROCKFORD[((acc << (5 - bits)) & 31) as usize] as char);
    }
    let mut out = Zeroizing::new(String::with_capacity(64));
    for (i, c) in plain.chars().enumerate() {
        if i > 0 && i % 4 == 0 {
            out.push('-');
        }
        out.push(c);
    }
    out
}

/// Reads a recovery key as typed: any case, with spaces or dashes, and the
/// letters people confuse with digits (`O` → 0, `I`/`L` → 1).
pub(crate) fn base32_decode(text: &str) -> Option<zeroize::Zeroizing<[u8; 32]>> {
    let mut out = Zeroizing::new([0u8; 32]);
    let mut acc = 0u32;
    let mut bits = 0;
    let mut n = 0;
    let mut chars = 0;
    for c in text.chars() {
        if !c.is_ascii() {
            return None;
        }
        let c = match c.to_ascii_uppercase() {
            ' ' | '-' => continue,
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        };
        let v = CROCKFORD.iter().position(|&b| b == c as u8)? as u32;
        chars += 1;
        acc = (acc << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            if n == 32 {
                return None;
            }
            out[n] = (acc >> bits) as u8;
            n += 1;
        }
    }
    // 52 characters carry 260 bits; the 4 spare ones must be zero, so one
    // key has one spelling.
    let spare_clear = acc & ((1 << bits) - 1) == 0;
    (chars == 52 && n == 32 && spare_clear).then_some(out)
}

/// Seconds since 1970 → `YYYY-MM-DDTHH:MM:SSZ`.
pub(crate) fn utc(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_rfc_vectors_and_round_trips() {
        for (plain, coded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64_encode(plain.as_bytes()).as_str(), coded);
            assert_eq!(
                base64_decode(coded).expect("decodes").as_slice(),
                plain.as_bytes()
            );
        }
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(
            base64_decode(&base64_encode(&all))
                .expect("decodes")
                .as_slice(),
            &all[..]
        );
        for bad in ["Zg=", "Z===", "Zg==Zm8=", "Zm9*"] {
            assert!(base64_decode(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_recovery_key_reads_back_however_it_is_typed() {
        let key = [0xA5u8; 32];
        let shown = base32_encode(&key);
        assert_eq!(shown.len(), 52 + 12);
        assert_eq!(shown.split('-').count(), 13);
        assert_eq!(*base32_decode(&shown).expect("as shown"), key);
        let typed = shown.to_lowercase().replace('-', " ");
        assert_eq!(*base32_decode(&typed).expect("lower case, spaces"), key);
        assert!(base32_decode(&shown[..shown.len() - 1]).is_none());
        assert!(base32_decode(&format!("{}0", shown.as_str())).is_none());
        assert!(base32_decode("U").is_none());
        assert!(
            base32_decode(&format!("Ł{}", &shown[1..])).is_none(),
            "non-ASCII"
        );
        // The last character holds 1 data bit and 4 spare ones; a set spare
        // bit would give the same key a second spelling.
        let mut spare = shown.to_string();
        let last = spare.pop().expect("last");
        let v = CROCKFORD
            .iter()
            .position(|&b| b == last as u8)
            .expect("digit");
        spare.push(CROCKFORD[v ^ 1] as char);
        assert!(base32_decode(&spare).is_none(), "spare bit set");
    }

    #[test]
    fn utc_dates() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc(1_797_379_199), "2026-12-15T23:59:59Z");
    }
}
