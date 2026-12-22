//! Deterministic CBOR (RFC 8949 Section 4.2.1) encoder and strict validator/decoder.
//!
//! Strict decoding guarantees canonical byte representations and rejects:
//! - indefinite-length items (additional info 31)
//! - non-minimal integer encodings
//! - duplicate or non-canonically ordered map keys
//! - invalid UTF-8 text strings
//! - trailing bytes after the root item

use anyhow::{bail, ensure, Result};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cbor {
    Uint(u64),
    NegInt(i64),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Cbor>),
    /// Stored with canonical encoded-key order.
    Map(Vec<(Cbor, Cbor)>),
    Bool(bool),
    Null,
}

impl Cbor {
    pub fn map_from_text(entries: Vec<(&str, Cbor)>) -> Result<Self> {
        let mut keyed: Vec<(Vec<u8>, Cbor, Cbor)> = Vec::with_capacity(entries.len());
        for (k, v) in entries {
            let key = Cbor::Text(k.to_owned());
            let encoded = encode(&key);
            keyed.push((encoded, key, v));
        }
        // RFC 8949 Section 4.2.1: keys sorted in bytewise lexicographic order of their deterministic encoding.
        keyed.sort_by(|a, b| a.0.cmp(&b.0));
        for pair in keyed.windows(2) {
            ensure!(pair[0].0 != pair[1].0, "duplicate CBOR map key");
        }
        Ok(Cbor::Map(
            keyed.into_iter().map(|(_, k, v)| (k, v)).collect(),
        ))
    }

    pub fn as_map(&self) -> Option<&[(Cbor, Cbor)]> {
        match self {
            Cbor::Map(m) => Some(m),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Cbor::Text(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Cbor::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Cbor::Uint(n) => Some(*n),
            _ => None,
        }
    }

    pub fn to_text_map(&self) -> Result<BTreeMap<String, Cbor>> {
        let Some(entries) = self.as_map() else {
            bail!("expected CBOR map");
        };
        let mut out = BTreeMap::new();
        for (k, v) in entries {
            let Some(name) = k.as_text() else {
                bail!("expected text key in CBOR map");
            };
            ensure!(
                out.insert(name.to_owned(), v.clone()).is_none(),
                "duplicate CBOR map key: {name}"
            );
        }
        Ok(out)
    }
}

fn write_head(out: &mut Vec<u8>, major: u8, val: u64) {
    let prefix = major << 5;
    if val < 24 {
        out.push(prefix | (val as u8));
    } else if val <= u8::MAX as u64 {
        out.push(prefix | 24);
        out.push(val as u8);
    } else if val <= u16::MAX as u64 {
        out.push(prefix | 25);
        out.extend_from_slice(&(val as u16).to_be_bytes());
    } else if val <= u32::MAX as u64 {
        out.push(prefix | 26);
        out.extend_from_slice(&(val as u32).to_be_bytes());
    } else {
        out.push(prefix | 27);
        out.extend_from_slice(&val.to_be_bytes());
    }
}

pub fn encode(value: &Cbor) -> Vec<u8> {
    let mut out = Vec::new();
    encode_into(value, &mut out);
    out
}

fn encode_into(value: &Cbor, out: &mut Vec<u8>) {
    match value {
        Cbor::Uint(n) => write_head(out, 0, *n),
        Cbor::NegInt(n) => {
            if *n >= 0 {
                write_head(out, 0, *n as u64);
            } else {
                let mag = (-1i128 - i128::from(*n)) as u64;
                write_head(out, 1, mag);
            }
        }
        Cbor::Bytes(b) => {
            write_head(out, 2, b.len() as u64);
            out.extend_from_slice(b);
        }
        Cbor::Text(s) => {
            write_head(out, 3, s.len() as u64);
            out.extend_from_slice(s.as_bytes());
        }
        Cbor::Array(items) => {
            write_head(out, 4, items.len() as u64);
            for item in items {
                encode_into(item, out);
            }
        }
        Cbor::Map(entries) => {
            let mut sorted: Vec<(Vec<u8>, &Cbor)> = entries
                .iter()
                .map(|(k, v)| (encode(k), v))
                .collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            write_head(out, 5, sorted.len() as u64);
            for (k_bytes, v) in sorted {
                out.extend_from_slice(&k_bytes);
                encode_into(v, out);
            }
        }
        Cbor::Bool(false) => out.push(0xF4),
        Cbor::Bool(true) => out.push(0xF5),
        Cbor::Null => out.push(0xF6),
    }
}

const MAX_DEPTH: usize = 32;

pub fn decode_strict(bytes: &[u8]) -> Result<Cbor> {
    let mut pos = 0usize;
    let val = decode_item(bytes, &mut pos, 0)?;
    ensure!(pos == bytes.len(), "trailing bytes after CBOR root");
    Ok(val)
}

fn read_exact<'a>(bytes: &'a [u8], pos: &mut usize, n: usize) -> Result<&'a [u8]> {
    let end = pos
        .checked_add(n)
        .filter(|&e| e <= bytes.len())
        .ok_or_else(|| anyhow::anyhow!("unexpected EOF in CBOR"))?;
    let slice = &bytes[*pos..end];
    *pos = end;
    Ok(slice)
}

fn read_arg(bytes: &[u8], pos: &mut usize, info: u8) -> Result<u64> {
    match info {
        0..=23 => Ok(u64::from(info)),
        24 => {
            let v = u64::from(read_exact(bytes, pos, 1)?[0]);
            ensure!(v >= 24, "non-minimal 1-byte CBOR integer");
            Ok(v)
        }
        25 => {
            let raw: [u8; 2] = read_exact(bytes, pos, 2)?.try_into().unwrap();
            let v = u64::from(u16::from_be_bytes(raw));
            ensure!(v > u8::MAX as u64, "non-minimal 2-byte CBOR integer");
            Ok(v)
        }
        26 => {
            let raw: [u8; 4] = read_exact(bytes, pos, 4)?.try_into().unwrap();
            let v = u64::from(u32::from_be_bytes(raw));
            ensure!(v > u16::MAX as u64, "non-minimal 4-byte CBOR integer");
            Ok(v)
        }
        27 => {
            let raw: [u8; 8] = read_exact(bytes, pos, 8)?.try_into().unwrap();
            let v = u64::from_be_bytes(raw);
            ensure!(v > u32::MAX as u64, "non-minimal 8-byte CBOR integer");
            Ok(v)
        }
        _ => bail!("unsupported or indefinite CBOR additional info: {info}"),
    }
}

fn decode_item(bytes: &[u8], pos: &mut usize, depth: usize) -> Result<Cbor> {
    ensure!(depth <= MAX_DEPTH, "CBOR nesting depth exceeded");
    let head = read_exact(bytes, pos, 1)?[0];
    let major = head >> 5;
    let info = head & 0x1F;
    match major {
        0 => Ok(Cbor::Uint(read_arg(bytes, pos, info)?)),
        1 => {
            let mag = read_arg(bytes, pos, info)?;
            let val = -1i128 - i128::from(mag);
            let n = i64::try_from(val)
                .map_err(|_| anyhow::anyhow!("CBOR negative int out of i64 range"))?;
            Ok(Cbor::NegInt(n))
        }
        2 => {
            let len = usize::try_from(read_arg(bytes, pos, info)?)?;
            Ok(Cbor::Bytes(read_exact(bytes, pos, len)?.to_vec()))
        }
        3 => {
            let len = usize::try_from(read_arg(bytes, pos, info)?)?;
            let raw = read_exact(bytes, pos, len)?;
            let s = std::str::from_utf8(raw)?.to_owned();
            Ok(Cbor::Text(s))
        }
        4 => {
            let len = usize::try_from(read_arg(bytes, pos, info)?)?;
            ensure!(len <= 4096, "CBOR array too large");
            let mut items = Vec::with_capacity(len);
            for _ in 0..len {
                items.push(decode_item(bytes, pos, depth + 1)?);
            }
            Ok(Cbor::Array(items))
        }
        5 => {
            let len = usize::try_from(read_arg(bytes, pos, info)?)?;
            ensure!(len <= 1024, "CBOR map too large");
            let mut entries = Vec::with_capacity(len);
            let mut prev_key_bytes: Option<&[u8]> = None;
            for _ in 0..len {
                let k_start = *pos;
                let k = decode_item(bytes, pos, depth + 1)?;
                let k_bytes = &bytes[k_start..*pos];
                if let Some(prev) = prev_key_bytes {
                    ensure!(
                        prev < k_bytes,
                        "CBOR map keys must be strictly sorted and unique"
                    );
                }
                prev_key_bytes = Some(k_bytes);
                let v = decode_item(bytes, pos, depth + 1)?;
                entries.push((k, v));
            }
            Ok(Cbor::Map(entries))
        }
        7 => match info {
            20 => Ok(Cbor::Bool(false)),
            21 => Ok(Cbor::Bool(true)),
            22 => Ok(Cbor::Null),
            _ => bail!("unsupported CBOR simple/float value: {info}"),
        },
        _ => bail!("unsupported CBOR major type: {major}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_map_order_matches_rfc8949_bytewise_sorting() {
        // RFC 8949 Section 4.2.1: shorter text keys encode with smaller length byte first:
        // "a" (0x6161) < "z" (0x617a) < "aa" (0x626161) < "v" (0x6176) -> "a", "v", "z", "aa".
        let map = Cbor::map_from_text(vec![
            ("aa", Cbor::Uint(1)),
            ("z", Cbor::Uint(2)),
            ("a", Cbor::Uint(3)),
            ("v", Cbor::Uint(4)),
        ])
        .unwrap();
        let encoded = encode(&map);
        let decoded = decode_strict(&encoded).unwrap();
        assert_eq!(decoded, map);
        let keys: Vec<&str> = decoded
            .as_map()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_text().unwrap())
            .collect();
        assert_eq!(keys, vec!["a", "v", "z", "aa"]);
    }

    #[test]
    fn strict_decoder_rejects_non_canonical_and_ambiguous_inputs() {
        // Non-minimal integer (0x18 0x05 encodes 5 in 2 bytes instead of 0x05)
        assert!(decode_strict(&[0x18, 0x05]).is_err());
        // Indefinite-length map (0xBF ... 0xFF)
        assert!(decode_strict(&[0xBF, 0xFF]).is_err());
        // Duplicate map keys: { "a": 1, "a": 2 }
        assert!(decode_strict(&[0xA2, 0x61, b'a', 0x01, 0x61, b'a', 0x02]).is_err());
        // Unsorted map keys: { "b": 1, "a": 2 }
        assert!(decode_strict(&[0xA2, 0x61, b'b', 0x01, 0x61, b'a', 0x02]).is_err());
        // Trailing garbage byte
        assert!(decode_strict(&[0x01, 0x00]).is_err());
    }
}
