//! Android Key Attestation X.509 certificate chain verification (ASN.1 DER + `ring`).
//!
//! Never trust client-reported `hardware_backed` or `attestation_level` flags!
//! This verifier:
//! 1. Parses each DER X.509 certificate in the chain (leaf -> intermediate(s) -> root).
//! 2. Checks validity window (`notBefore <= now <= notAfter`) on every certificate in the chain.
//! 3. Checks every certificate's serial number against the Google Key Attestation revocation list
//!    (`https://android.googleapis.com/attestation/status`).
//! 4. Verifies that the leaf certificate's SubjectPublicKeyInfo matches the device's P-256 key.
//! 5. Verifies every parent->child signature in the chain using `ring` (ECDSA P-256/P-384 or RSA-SHA256/384).
//! 6. Verifies the root certificate's SubjectPublicKeyInfo SHA-256 matches an official Google
//!    Hardware Attestation Root CA SPKI digest (computed directly from Google's published PEMs).
//! 7. Parses Android Key Attestation extension OID `1.3.6.1.4.1.11129.2.1.17` (`KeyDescription`):
//!    - Checks `attestationChallenge` equals the host's single-use challenge bytes.
//!    - Computes effective security level = `min(attestationSecurityLevel, keymasterSecurityLevel)`.
//!    - Rejects Software (0) keys; derives `"strongbox"` (2) or `"tee"` (1) strictly from the extension.
//!    - Parses `teeEnforced` tag `704` (`RootOfTrust`): requires `deviceLocked == true` and
//!      `verifiedBootState == 0 (Verified)`.
//!    - Parses `softwareEnforced` tag `709` (`AttestationApplicationId`): requires an allowed
//!      Android package ID (`ai.vetro.mind` / `ai.vetro.mind.debug`) and, if configured, a pinned
//!      APK signing certificate SHA-256 digest.

use anyhow::{anyhow, bail, ensure, Context, Result};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use ring::signature::{
    UnparsedPublicKey, ECDSA_P256_SHA256_ASN1, ECDSA_P384_SHA384_ASN1, RSA_PKCS1_2048_8192_SHA256,
    RSA_PKCS1_2048_8192_SHA384,
};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// OID 1.3.6.1.4.1.11129.2.1.17 (Android Key Attestation) DER value bytes.
pub const OID_ANDROID_KEY_ATTESTATION: &[u8] = &[
    0x2B, 0x06, 0x01, 0x04, 0x01, 0xD6, 0x79, 0x02, 0x01, 0x11,
];

/// Common signature algorithm OIDs (DER value bytes).
const OID_ECDSA_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02];
const OID_ECDSA_SHA384: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03];
const OID_RSA_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0B];
const OID_RSA_SHA384: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0C];

/// Exact SHA-256 digests of the SubjectPublicKeyInfo DER from Google's official Android Hardware
/// Attestation Root CA PEMs published at:
/// - https://android.googleapis.com/attestation/root
/// - https://developer.android.com/privacy-and-security/security-key-attestation#root_certificate
///
/// Verified directly against the official PEMs:
/// - RSA-4096 roots (2016 serial 00e8fa196314d2fa18, 2019 serial 00d50ff25ba3f2d6b3,
///   2021 serial 00c36b7c44b9ae1831, 2022 serial 00f1c172a699eaf51d) all share the first SPKI hash.
/// - ECDSA P-384 root (2025 serial 0084a9d0297b0eb58ae7ff0e80de760605) has the second SPKI hash.
/// - ML-DSA-87 root (2026 serial 6b53efb8bcc31cdcfe05278e79e102281f39487b) has the third SPKI hash.
pub const GOOGLE_ATTESTATION_ROOT_SPKI_SHA256: &[&str] = &[
    // Google Hardware Attestation Root RSA-4096 (2016 / 2019 / 2021 / 2022 re-signed roots)
    "feb2ea7551ee316ed4bb443c8293b884dbfdea40b603ee3e4f4a897e4580fbae",
    // Google Hardware Attestation Root ECDSA P-384 (2025..2035)
    "3ee44512a1af2beb39c889490c60ea3f82e43f5d5a5532f5ab9419f676cd07ec",
    // Google Hardware Attestation Root ML-DSA-87 (2026..2036)
    "448683040b314116a2de8d318812da1d14ee2102a661859d8a8750ab1e4234c1",
];

/// Default allowed Android package IDs for Vetro Mind (release + debug suffix from build.gradle.kts).
pub const DEFAULT_ALLOWED_ANDROID_PACKAGES: &[&str] = &["ai.vetro.mind", "ai.vetro.mind.debug"];

/// Policy controlling X.509 attestation verification.
pub struct AttestationPolicy<'a> {
    pub allowed_root_spki_hashes: &'a [&'a str],
    pub allowed_packages: &'a [&'a str],
    /// Optional SHA-256 digests (lowercase hex) of allowed APK signing certificates.
    /// When empty, package_name check still runs; when non-empty, a matching digest is required.
    pub allowed_apk_sig_sha256: &'a [&'a str],
    /// Revoked/suspended certificate serial numbers (lowercase hex without leading zeros, or decimal).
    pub revoked_serials: &'a HashSet<String>,
    /// Current wall-clock time in epoch milliseconds for certificate `notBefore`..`notAfter` checks.
    pub now_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedAttestation {
    pub attestation_level: String, // "strongbox" | "tee"
    pub hardware_backed: bool,
    pub attestation_version: i64,
    pub keymaster_version: i64,
    pub root_spki_sha256: String,
    pub leaf_serial_hex: String,
    pub package_names: Vec<String>,
    pub verified_boot_locked: bool,
    pub verified_boot_state: i64, // 0 = Verified
}

#[derive(Debug, Clone)]
struct DerTlv<'a> {
    tag_class: u8,     // 0=universal, 1=application, 2=context-specific, 3=private
    constructed: bool,
    tag_number: u32,
    raw_first_byte: u8,
    full: &'a [u8],
    value: &'a [u8],
}

fn read_tlv<'a>(data: &'a [u8], pos: &mut usize) -> Result<DerTlv<'a>> {
    let start = *pos;
    ensure!(start < data.len(), "unexpected EOF reading DER tag");
    let first = data[start];
    *pos += 1;
    let tag_class = first >> 6;
    let constructed = (first & 0x20) != 0;
    let low = first & 0x1F;
    let tag_number = if low < 31 {
        u32::from(low)
    } else {
        let mut acc: u32 = 0;
        let mut count = 0usize;
        loop {
            ensure!(*pos < data.len(), "unexpected EOF reading DER high tag");
            let b = data[*pos];
            *pos += 1;
            count += 1;
            ensure!(count <= 5, "DER high tag number overflow");
            acc = (acc << 7) | u32::from(b & 0x7F);
            if (b & 0x80) == 0 {
                break;
            }
        }
        acc
    };

    ensure!(*pos < data.len(), "unexpected EOF reading DER length");
    let len_byte = data[*pos];
    *pos += 1;
    let len = if (len_byte & 0x80) == 0 {
        usize::from(len_byte)
    } else {
        let count = usize::from(len_byte & 0x7F);
        ensure!((1..=4).contains(&count), "invalid DER length octet count");
        ensure!(*pos + count <= data.len(), "unexpected EOF reading DER length bytes");
        let mut l = 0usize;
        for i in 0..count {
            l = (l << 8) | usize::from(data[*pos + i]);
        }
        *pos += count;
        l
    };
    ensure!(*pos + len <= data.len(), "DER value truncated");
    let value = &data[*pos..*pos + len];
    *pos += len;
    let full = &data[start..*pos];
    Ok(DerTlv {
        tag_class,
        constructed,
        tag_number,
        raw_first_byte: first,
        full,
        value,
    })
}

fn read_all_children<'a>(bytes: &'a [u8]) -> Result<Vec<DerTlv<'a>>> {
    let mut pos = 0;
    let mut out = Vec::new();
    while pos < bytes.len() {
        out.push(read_tlv(bytes, &mut pos)?);
    }
    Ok(out)
}

fn der_int(tlv: &DerTlv<'_>) -> Result<i64> {
    ensure!(
        tlv.raw_first_byte == 0x02 || tlv.raw_first_byte == 0x0A,
        "expected INTEGER/ENUMERATED, got 0x{:02x}",
        tlv.raw_first_byte
    );
    ensure!(!tlv.value.is_empty() && tlv.value.len() <= 8, "DER integer out of i64 range");
    let mut acc: i64 = if (tlv.value[0] & 0x80) != 0 { -1 } else { 0 };
    for &b in tlv.value {
        acc = (acc << 8) | i64::from(b);
    }
    Ok(acc)
}

fn der_bool(tlv: &DerTlv<'_>) -> Result<bool> {
    ensure!(
        tlv.raw_first_byte == 0x01 && tlv.value.len() == 1,
        "expected BOOLEAN"
    );
    Ok(tlv.value[0] != 0)
}

fn parse_asn1_time_ms(tlv: &DerTlv<'_>) -> Result<i64> {
    let s = std::str::from_utf8(tlv.value).map_err(|_| anyhow!("некорректная кодировка времени X.509"))?;
    let (year, rest) = match tlv.raw_first_byte {
        0x17 => {
            // UTCTime: YYMMDDHHMMSSZ (RFC 5280: >=50 => 19xx, <50 => 20xx)
            ensure!(s.len() == 13 && s.ends_with('Z'), "некорректный UTCTime: {s}");
            let yy: i32 = s[0..2].parse().map_err(|_| anyhow!("некорректный год UTCTime"))?;
            let year = if yy >= 50 { 1900 + yy } else { 2000 + yy };
            (year, &s[2..12])
        }
        0x18 => {
            // GeneralizedTime: YYYYMMDDHHMMSSZ
            ensure!(s.len() == 15 && s.ends_with('Z'), "некорректный GeneralizedTime: {s}");
            let year: i32 = s[0..4].parse().map_err(|_| anyhow!("некорректный год GeneralizedTime"))?;
            (year, &s[4..14])
        }
        other => bail!("ожидался UTCTime или GeneralizedTime, получен тег 0x{other:02x}"),
    };
    let month: u32 = rest[0..2].parse()?;
    let day: u32 = rest[2..4].parse()?;
    let hour: u32 = rest[4..6].parse()?;
    let min: u32 = rest[6..8].parse()?;
    let sec: u32 = rest[8..10].parse()?;
    let date = NaiveDate::from_ymd_opt(year, month, day)
        .ok_or_else(|| anyhow!("некорректная дата в сертификате X.509"))?;
    let time = NaiveTime::from_hms_opt(hour, min, sec)
        .ok_or_else(|| anyhow!("некорректное время в сертификате X.509"))?;
    let dt = Utc.from_utc_datetime(&NaiveDateTime::new(date, time));
    Ok(dt.timestamp_millis())
}

/// Converts raw positive ASN.1 INTEGER serial bytes to:
/// - canonical lowercase hex without leading zero bytes (Google attestation/status hex format)
/// - padded lowercase hex (exact raw bytes)
/// - optional decimal string (for serials <= u128::MAX)
fn serial_representations(raw: &[u8]) -> (String, String, Option<String>) {
    let raw_hex = hex::encode(raw);
    let stripped = raw.iter().copied().skip_while(|&b| b == 0).collect::<Vec<u8>>();
    let canonical_hex = if stripped.is_empty() {
        "0".to_owned()
    } else {
        let h = hex::encode(&stripped);
        h.trim_start_matches('0').to_owned()
    };
    let dec = if stripped.len() <= 16 {
        let mut acc = 0u128;
        for b in &stripped {
            acc = (acc << 8) | u128::from(*b);
        }
        Some(acc.to_string())
    } else {
        None
    };
    (canonical_hex, raw_hex, dec)
}

/// Parses Google's official Key Attestation Revocation Status JSON
/// (`https://android.googleapis.com/attestation/status`) into a set of revoked/suspended serials.
pub fn parse_google_revocation_status_json(raw: &str) -> Result<HashSet<String>> {
    let v: serde_json::Value = serde_json::from_str(raw)?;
    let entries = v["entries"]
        .as_object()
        .ok_or_else(|| anyhow!("в статусе отзыва Google отсутствует объект entries"))?;
    let mut out = HashSet::with_capacity(entries.len());
    for (serial, meta) in entries {
        let status = meta["status"].as_str().unwrap_or_default();
        if status.eq_ignore_ascii_case("REVOKED") || status.eq_ignore_ascii_case("SUSPENDED") {
            let norm = serial.trim().to_ascii_lowercase();
            let trimmed = norm.trim_start_matches('0');
            out.insert(norm.clone());
            if !trimmed.is_empty() {
                out.insert(trimmed.to_owned());
            }
        }
    }
    Ok(out)
}

const OID_BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1D, 0x13];
const OID_KEY_USAGE: &[u8] = &[0x55, 0x1D, 0x0F];

fn extension<'a>(cert: &ParsedCert<'a>, oid: &[u8]) -> Option<&'a [u8]> {
    cert.extensions.iter().find(|(o, _)| *o == oid).map(|(_, v)| *v)
}

/// An issuer must say it is a certificate authority. Without this any genuine hardware key could
/// sign a made-up "leaf" carrying whatever attestation its holder likes.
fn ensure_issuer(cert: &ParsedCert<'_>, cas_below: usize) -> Result<()> {
    let constraints = extension(cert, OID_BASIC_CONSTRAINTS).context("у сертификата-издателя нет basicConstraints")?;
    let mut pos = 0;
    let sequence = read_tlv(constraints, &mut pos)?;
    let fields = read_all_children(sequence.value)?;
    ensure!(
        fields.first().is_some_and(|f| f.raw_first_byte == 0x01 && f.value != [0]),
        "сертификат в цепочке не является удостоверяющим (CA=false)"
    );
    if let Some(limit) = fields.get(1) {
        ensure!(der_int(limit)? >= cas_below as i64, "превышена pathLenConstraint в цепочке аттестации");
    }
    // Without keyUsage a CA is unrestricted (RFC 5280); when present it must allow signing certificates.
    let Some(usage) = extension(cert, OID_KEY_USAGE) else { return Ok(()) };
    let mut pos = 0;
    let bits = read_tlv(usage, &mut pos)?;
    // BIT STRING: the unused-bit count, then keyCertSign as the sixth bit of the first byte.
    ensure!(
        bits.raw_first_byte == 0x03 && bits.value.len() >= 2 && bits.value[1] & 0x04 != 0,
        "сертификату в цепочке не разрешено подписывать сертификаты"
    );
    Ok(())
}

struct ParsedCert<'a> {
    serial_raw: &'a [u8],
    not_before_ms: i64,
    not_after_ms: i64,
    tbs_der: &'a [u8],
    sig_alg_oid: &'a [u8],
    signature: &'a [u8],
    spki_der: &'a [u8],
    spki_pubkey_bits: &'a [u8],
    extensions: Vec<(&'a [u8], &'a [u8])>,
    issuer_der: &'a [u8],
    subject_der: &'a [u8],
}

fn parse_x509<'a>(der: &'a [u8]) -> Result<ParsedCert<'a>> {
    let mut pos = 0;
    let cert = read_tlv(der, &mut pos)?;
    ensure!(pos == der.len() && cert.raw_first_byte == 0x30, "certificate must be a single DER SEQUENCE");
    let fields = read_all_children(cert.value)?;
    ensure!(fields.len() == 3, "X.509 certificate must have 3 fields");
    let tbs = &fields[0];
    ensure!(tbs.raw_first_byte == 0x30, "tbsCertificate must be SEQUENCE");

    // signatureAlgorithm SEQUENCE { OID, ... }
    ensure!(fields[1].raw_first_byte == 0x30, "signatureAlgorithm must be SEQUENCE");
    let sig_alg_children = read_all_children(fields[1].value)?;
    ensure!(!sig_alg_children.is_empty() && sig_alg_children[0].raw_first_byte == 0x06, "missing sigAlg OID");
    let sig_alg_oid = sig_alg_children[0].value;

    // signatureValue BIT STRING (first byte = unused bits = 0)
    ensure!(
        fields[2].raw_first_byte == 0x03 && !fields[2].value.is_empty() && fields[2].value[0] == 0,
        "invalid signature BIT STRING"
    );
    let signature = &fields[2].value[1..];

    // Parse tbsCertificate fields: optional [0] version, serial, sig, issuer, validity, subject, spki, optional extensions [3]
    let tbs_fields = read_all_children(tbs.value)?;
    let mut idx = 0usize;
    if tbs_fields.first().is_some_and(|t| t.raw_first_byte == 0xA0) {
        idx += 1;
    }
    // serial(0), sig(1), issuer(2), validity(3), subject(4), spki(5)
    ensure!(tbs_fields.len() > idx + 5, "tbsCertificate missing mandatory fields");
    ensure!(tbs_fields[idx].raw_first_byte == 0x02, "serialNumber must be INTEGER");
    let serial_raw = tbs_fields[idx].value;

    // validity SEQUENCE { notBefore, notAfter }
    ensure!(tbs_fields[idx + 3].raw_first_byte == 0x30, "validity must be SEQUENCE");
    let validity_children = read_all_children(tbs_fields[idx + 3].value)?;
    ensure!(validity_children.len() == 2, "validity must contain notBefore and notAfter");
    let not_before_ms = parse_asn1_time_ms(&validity_children[0])?;
    let not_after_ms = parse_asn1_time_ms(&validity_children[1])?;

    let spki = &tbs_fields[idx + 5];
    ensure!(spki.raw_first_byte == 0x30, "SPKI must be SEQUENCE");
    let spki_children = read_all_children(spki.value)?;
    ensure!(
        spki_children.len() == 2
            && spki_children[1].raw_first_byte == 0x03
            && !spki_children[1].value.is_empty()
            && spki_children[1].value[0] == 0,
        "invalid SPKI public key BIT STRING"
    );
    let spki_pubkey_bits = &spki_children[1].value[1..];

    let mut extensions = Vec::new();
    for field in &tbs_fields[idx + 6..] {
        if field.raw_first_byte == 0xA3 {
            let mut epos = 0;
            let seq = read_tlv(field.value, &mut epos)?;
            ensure!(seq.raw_first_byte == 0x30, "extensions must be SEQUENCE");
            for ext in read_all_children(seq.value)? {
                ensure!(ext.raw_first_byte == 0x30, "extension must be SEQUENCE");
                let parts = read_all_children(ext.value)?;
                ensure!(parts.len() >= 2 && parts[0].raw_first_byte == 0x06, "invalid extension");
                let oid = parts[0].value;
                let octets = parts.last().unwrap();
                ensure!(octets.raw_first_byte == 0x04, "extension extnValue must be OCTET STRING");
                extensions.push((oid, octets.value));
            }
        }
    }

    Ok(ParsedCert {
        serial_raw,
        not_before_ms,
        not_after_ms,
        tbs_der: tbs.full,
        sig_alg_oid,
        signature,
        spki_der: spki.full,
        spki_pubkey_bits,
        extensions,
        issuer_der: tbs_fields[idx + 2].full,
        subject_der: tbs_fields[idx + 4].full,
    })
}

fn verify_cert_signature(child: &ParsedCert<'_>, issuer: &ParsedCert<'_>) -> Result<()> {
    let alg: &'static dyn ring::signature::VerificationAlgorithm = match child.sig_alg_oid {
        OID_ECDSA_SHA256 => &ECDSA_P256_SHA256_ASN1,
        OID_ECDSA_SHA384 => &ECDSA_P384_SHA384_ASN1,
        OID_RSA_SHA256 => &RSA_PKCS1_2048_8192_SHA256,
        OID_RSA_SHA384 => &RSA_PKCS1_2048_8192_SHA384,
        _ => bail!("неподдерживаемый алгоритм подписи сертификата аттестации"),
    };
    let verifier = UnparsedPublicKey::new(alg, issuer.spki_pubkey_bits);
    verifier
        .verify(child.tbs_der, child.signature)
        .map_err(|_| anyhow!("подпись сертификата в цепочке аттестации недействительна"))
}

struct ParsedKeyDescription {
    attestation_version: i64,
    attestation_sec: i64,
    keymaster_version: i64,
    keymaster_sec: i64,
    challenge: Vec<u8>,
    verified_boot_locked: Option<bool>,
    verified_boot_state: Option<i64>,
    package_names: Vec<String>,
    apk_sig_sha256: Vec<String>,
}

fn parse_root_of_trust(bytes: &[u8]) -> Result<(bool, i64)> {
    let mut pos = 0;
    let seq = read_tlv(bytes, &mut pos)?;
    ensure!(seq.raw_first_byte == 0x30, "RootOfTrust must be SEQUENCE");
    let fields = read_all_children(seq.value)?;
    ensure!(fields.len() >= 3, "RootOfTrust missing mandatory fields");
    ensure!(fields[0].raw_first_byte == 0x04, "RootOfTrust.verifiedBootKey must be OCTET STRING");
    let locked = der_bool(&fields[1])?;
    let state = der_int(&fields[2])?;
    Ok((locked, state))
}

fn parse_attestation_application_id(bytes: &[u8]) -> Result<(Vec<String>, Vec<String>)> {
    // Tag 709 holds an OCTET STRING whose value is DER AttestationApplicationId SEQUENCE.
    let mut pos = 0;
    let oct = read_tlv(bytes, &mut pos)?;
    ensure!(oct.raw_first_byte == 0x04, "attestationApplicationId must be OCTET STRING");
    let mut inner_pos = 0;
    let seq = read_tlv(oct.value, &mut inner_pos)?;
    ensure!(seq.raw_first_byte == 0x30, "AttestationApplicationId must be SEQUENCE");
    let fields = read_all_children(seq.value)?;
    ensure!(fields.len() >= 2, "AttestationApplicationId missing packageInfos/signatureDigests");
    ensure!(fields[0].raw_first_byte == 0x31, "packageInfos must be SET");
    ensure!(fields[1].raw_first_byte == 0x31, "signatureDigests must be SET");

    let mut packages = Vec::new();
    for pkg_info in read_all_children(fields[0].value)? {
        ensure!(pkg_info.raw_first_byte == 0x30, "AttestationPackageInfo must be SEQUENCE");
        let parts = read_all_children(pkg_info.value)?;
        ensure!(parts.len() >= 2 && parts[0].raw_first_byte == 0x04, "invalid AttestationPackageInfo");
        let name = String::from_utf8(parts[0].value.to_vec())
            .map_err(|_| anyhow!("некорректная UTF-8 строка packageName в аттестации"))?;
        packages.push(name);
    }

    let mut digests = Vec::new();
    for dig in read_all_children(fields[1].value)? {
        ensure!(dig.raw_first_byte == 0x04, "signatureDigest must be OCTET STRING");
        digests.push(hex::encode(dig.value));
    }
    Ok((packages, digests))
}

fn parse_key_attestation_extension(ext_value: &[u8]) -> Result<ParsedKeyDescription> {
    let mut pos = 0;
    let seq = read_tlv(ext_value, &mut pos)?;
    ensure!(seq.raw_first_byte == 0x30, "KeyDescription must be SEQUENCE");
    let fields = read_all_children(seq.value)?;
    ensure!(fields.len() >= 8, "KeyDescription missing mandatory fields (need softwareEnforced & teeEnforced)");
    let attestation_version = der_int(&fields[0])?;
    let attestation_sec = der_int(&fields[1])?;
    let keymaster_version = der_int(&fields[2])?;
    let keymaster_sec = der_int(&fields[3])?;
    ensure!(fields[4].raw_first_byte == 0x04, "attestationChallenge must be OCTET STRING");
    let challenge = fields[4].value.to_vec();

    // fields[6] = softwareEnforced AuthorizationList (SEQUENCE of context-specific explicit tags)
    // fields[7] = teeEnforced AuthorizationList (SEQUENCE of context-specific explicit tags)
    ensure!(fields[6].raw_first_byte == 0x30, "softwareEnforced must be SEQUENCE");
    ensure!(fields[7].raw_first_byte == 0x30, "teeEnforced must be SEQUENCE");

    let mut package_names = Vec::new();
    let mut apk_sig_sha256 = Vec::new();
    for entry in read_all_children(fields[6].value)? {
        if entry.tag_class == 2 && entry.constructed && entry.tag_number == 709 {
            let (pkgs, digs) = parse_attestation_application_id(entry.value)?;
            package_names = pkgs;
            apk_sig_sha256 = digs;
        }
    }

    let mut verified_boot_locked = None;
    let mut verified_boot_state = None;
    for entry in read_all_children(fields[7].value)? {
        if entry.tag_class == 2 && entry.constructed && entry.tag_number == 704 {
            let (locked, state) = parse_root_of_trust(entry.value)?;
            verified_boot_locked = Some(locked);
            verified_boot_state = Some(state);
        }
    }

    Ok(ParsedKeyDescription {
        attestation_version,
        attestation_sec,
        keymaster_version,
        keymaster_sec,
        challenge,
        verified_boot_locked,
        verified_boot_state,
        package_names,
        apk_sig_sha256,
    })
}

/// Verifies an Android Key Attestation X.509 chain against `expected_challenge`,
/// `expected_leaf_pubkey`, and full `AttestationPolicy`.
pub fn verify_android_attestation_chain_with_policy(
    chain_der: &[Vec<u8>],
    expected_challenge: &[u8],
    expected_leaf_pubkey: &[u8],
    policy: &AttestationPolicy<'_>,
) -> Result<VerifiedAttestation> {
    ensure!(
        chain_der.len() >= 2 && chain_der.len() <= 8,
        "цепочка аттестации должна содержать от 2 до 8 сертификатов"
    );
    ensure!(!expected_challenge.is_empty(), "пустой attestation challenge");

    let mut parsed = Vec::with_capacity(chain_der.len());
    for raw in chain_der {
        parsed.push(parse_x509(raw)?);
    }

    // 1. Check validity period & revocation status on EVERY certificate in the chain.
    for (idx, cert) in parsed.iter().enumerate() {
        ensure!(
            policy.now_ms >= cert.not_before_ms && policy.now_ms <= cert.not_after_ms,
            "сертификат #{idx} в цепочке аттестации просрочен или ещё не вступил в силу"
        );
        let (canonical_hex, raw_hex, dec) = serial_representations(cert.serial_raw);
        let revoked = policy.revoked_serials.contains(&canonical_hex)
            || policy.revoked_serials.contains(&raw_hex)
            || dec.as_ref().is_some_and(|d| policy.revoked_serials.contains(d));
        ensure!(
            !revoked,
            "сертификат #{idx} в цепочке аттестации отозван (serial={canonical_hex})"
        );
    }

    // 2. Leaf public key MUST match the submitted device P-256 public key.
    let expected_point = super::protocol::extract_p256_uncompressed_point(expected_leaf_pubkey)?;
    let leaf_point = super::protocol::extract_p256_uncompressed_point(parsed[0].spki_der)?;
    ensure!(
        leaf_point == expected_point,
        "публичный ключ в сертификате аттестации не совпадает с ключом устройства"
    );

    // 3. Verify every signature up the chain (leaf signed by parent ... up to root).
    for i in 0..parsed.len() - 1 {
        ensure!(
            parsed[i].issuer_der == parsed[i + 1].subject_der,
            "издатель сертификата #{i} не совпадает с субъектом следующего"
        );
        ensure_issuer(&parsed[i + 1], i)?;
        verify_cert_signature(&parsed[i], &parsed[i + 1])?;
    }
    ensure!(
        parsed[1..].iter().all(|c| extension(c, OID_ANDROID_KEY_ATTESTATION).is_none()),
        "расширение аттестации найдено не в конечном сертификате"
    );
    let root = parsed.last().unwrap();
    verify_cert_signature(root, root)?;

    // 4. Root SPKI SHA-256 must match a trusted hardware attestation root anchor.
    let root_spki_sha256 = hex::encode(Sha256::digest(root.spki_der));
    ensure!(
        policy
            .allowed_root_spki_hashes
            .iter()
            .any(|h| h.eq_ignore_ascii_case(&root_spki_sha256)),
        "корневой сертификат аттестации не входит в список доверенных корней ({root_spki_sha256})"
    );

    // 5. Parse Android Key Attestation extension from the leaf certificate.
    let ext_bytes = parsed[0]
        .extensions
        .iter()
        .find(|(oid, _)| *oid == OID_ANDROID_KEY_ATTESTATION)
        .map(|(_, v)| *v)
        .ok_or_else(|| anyhow!("в сертификате отсутствует расширение Android Key Attestation"))?;

    let desc = parse_key_attestation_extension(ext_bytes)?;
    ensure!(
        desc.challenge.as_slice() == expected_challenge,
        "не совпал attestation challenge в сертификате"
    );

    let effective_level = desc.attestation_sec.min(desc.keymaster_sec);
    let attestation_level = match effective_level {
        2 => "strongbox".to_owned(),
        1 => "tee".to_owned(),
        0 => bail!("программный ключ (SecurityLevel=Software) отклонён для защищённого режима"),
        other => bail!("неизвестный уровень защищённости аттестации: {other}"),
    };

    // 6. Verified Boot / RootOfTrust check (teeEnforced tag 704).
    let locked = desc
        .verified_boot_locked
        .ok_or_else(|| anyhow!("в аттестации отсутствует RootOfTrust (verified boot)"))?;
    let boot_state = desc
        .verified_boot_state
        .ok_or_else(|| anyhow!("в аттестации отсутствует состояние Verified Boot"))?;
    ensure!(
        locked,
        "загрузчик Android разблокирован (deviceLocked=false): защищённый режим запрещён"
    );
    ensure!(
        boot_state == 0,
        "устройство не прошло Verified Boot (state={boot_state}, требуется 0=Verified)"
    );

    // 7. AttestationApplicationId check (softwareEnforced tag 709): prevents keys from foreign apps.
    ensure!(
        !desc.package_names.is_empty(),
        "в аттестации отсутствует attestationApplicationId (приложение-владелец ключа)"
    );
    if !policy.allowed_packages.is_empty() {
        let pkg_ok = desc
            .package_names
            .iter()
            .any(|p| policy.allowed_packages.iter().any(|allowed| p == allowed));
        ensure!(
            pkg_ok,
            "ключ создан сторонним приложением ({:?}), ожидается {:?}",
            desc.package_names,
            policy.allowed_packages
        );
    }
    if !policy.allowed_apk_sig_sha256.is_empty() {
        let sig_ok = desc.apk_sig_sha256.iter().any(|d| {
            policy
                .allowed_apk_sig_sha256
                .iter()
                .any(|allowed| d.eq_ignore_ascii_case(allowed))
        });
        ensure!(
            sig_ok,
            "подпись APK приложения не совпадает с доверенным отпечатком"
        );
    }

    let (leaf_serial_hex, _, _) = serial_representations(parsed[0].serial_raw);
    Ok(VerifiedAttestation {
        attestation_level,
        hardware_backed: true,
        attestation_version: desc.attestation_version,
        keymaster_version: desc.keymaster_version,
        root_spki_sha256,
        leaf_serial_hex,
        package_names: desc.package_names,
        verified_boot_locked: locked,
        verified_boot_state: boot_state,
    })
}

/// Builds a minimal valid DER X.509 v3 certificate signed by `issuer_kp` (used by unit tests
/// to construct synthetic StrongBox/TEE/Software attestation chains without external tools).
#[cfg(test)]
pub(crate) mod test_certs {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{EcdsaKeyPair, KeyPair};

    fn der_wrap(tag: u8, body: &[u8]) -> Vec<u8> {
        der_wrap_tag(&[tag], body)
    }

    fn der_wrap_tag(tag_bytes: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = tag_bytes.to_vec();
        let len = body.len();
        if len < 0x80 {
            out.push(len as u8);
        } else if len <= 0xFF {
            out.push(0x81);
            out.push(len as u8);
        } else {
            out.push(0x82);
            out.push((len >> 8) as u8);
            out.push((len & 0xFF) as u8);
        }
        out.extend_from_slice(body);
        out
    }

    fn der_int_u8(v: u8) -> Vec<u8> {
        der_wrap(0x02, &[v])
    }

    fn der_enum_u8(v: u8) -> Vec<u8> {
        der_wrap(0x0A, &[v])
    }

    fn der_bool_val(v: bool) -> Vec<u8> {
        der_wrap(0x01, &[if v { 0xFF } else { 0x00 }])
    }

    fn der_oid(val: &[u8]) -> Vec<u8> {
        der_wrap(0x06, val)
    }

    fn der_bit_string(bytes: &[u8]) -> Vec<u8> {
        let mut b = Vec::with_capacity(bytes.len() + 1);
        b.push(0);
        b.extend_from_slice(bytes);
        der_wrap(0x03, &b)
    }

    fn der_sig_alg_ecdsa_sha256() -> Vec<u8> {
        der_wrap(0x30, &der_oid(OID_ECDSA_SHA256))
    }

    fn der_cn(name: &str) -> Vec<u8> {
        let mut attr = Vec::new();
        attr.extend_from_slice(&der_oid(&[0x55, 0x04, 0x03]));
        attr.extend_from_slice(&der_wrap(0x0C, name.as_bytes()));
        der_wrap(0x30, &der_wrap(0x31, &der_wrap(0x30, &attr)))
    }

    fn der_validity_range(not_before: &[u8], not_after: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&der_wrap(0x17, not_before));
        v.extend_from_slice(&der_wrap(0x17, not_after));
        der_wrap(0x30, &v)
    }

    pub struct AttestationExtOpts<'a> {
        pub sec_level: u8,
        pub challenge: &'a [u8],
        pub package_name: &'a str,
        pub apk_sig_sha256: &'a [u8],
        pub device_locked: bool,
        pub verified_boot_state: u8,
    }

    pub fn build_android_attestation_ext_full(opts: &AttestationExtOpts<'_>) -> Vec<u8> {
        // softwareEnforced: [709] (tag bytes: 0xBF, 0x85, 0x45) -> OCTET STRING -> AttestationApplicationId
        let mut pkg_info = Vec::new();
        pkg_info.extend_from_slice(&der_wrap(0x04, opts.package_name.as_bytes()));
        pkg_info.extend_from_slice(&der_int_u8(9));
        let pkg_set = der_wrap(0x31, &der_wrap(0x30, &pkg_info));
        let dig_set = der_wrap(0x31, &der_wrap(0x04, opts.apk_sig_sha256));
        let mut app_id_seq = Vec::new();
        app_id_seq.extend_from_slice(&pkg_set);
        app_id_seq.extend_from_slice(&dig_set);
        let app_id_oct = der_wrap(0x04, &der_wrap(0x30, &app_id_seq));
        let sw_enforced = der_wrap(0x30, &der_wrap_tag(&[0xBF, 0x85, 0x45], &app_id_oct));

        // teeEnforced: [704] (tag bytes: 0xBF, 0x85, 0x40) -> RootOfTrust SEQUENCE
        let mut rot = Vec::new();
        rot.extend_from_slice(&der_wrap(0x04, &[0x11; 32]));
        rot.extend_from_slice(&der_bool_val(opts.device_locked));
        rot.extend_from_slice(&der_enum_u8(opts.verified_boot_state));
        let tee_enforced = der_wrap(0x30, &der_wrap_tag(&[0xBF, 0x85, 0x40], &der_wrap(0x30, &rot)));

        let mut seq = Vec::new();
        seq.extend_from_slice(&der_int_u8(4));
        seq.extend_from_slice(&der_enum_u8(opts.sec_level));
        seq.extend_from_slice(&der_int_u8(41));
        seq.extend_from_slice(&der_enum_u8(opts.sec_level));
        seq.extend_from_slice(&der_wrap(0x04, opts.challenge));
        seq.extend_from_slice(&der_wrap(0x04, &[]));
        seq.extend_from_slice(&sw_enforced);
        seq.extend_from_slice(&tee_enforced);
        let key_desc = der_wrap(0x30, &seq);
        let mut ext = Vec::new();
        ext.extend_from_slice(&der_oid(OID_ANDROID_KEY_ATTESTATION));
        ext.extend_from_slice(&der_wrap(0x04, &key_desc));
        der_wrap(0x30, &ext)
    }

    pub fn build_cert_full(
        serial_bytes: &[u8],
        not_before: &[u8],
        not_after: &[u8],
        subject_name: &str,
        issuer_name: &str,
        subject_spki: &[u8],
        issuer_kp: &EcdsaKeyPair,
        extra_ext: Option<Vec<u8>>,
    ) -> Vec<u8> {
        let mut tbs = Vec::new();
        tbs.extend_from_slice(&der_wrap(0xA0, &der_int_u8(2))); // v3
        tbs.extend_from_slice(&der_wrap(0x02, serial_bytes));
        tbs.extend_from_slice(&der_sig_alg_ecdsa_sha256());
        tbs.extend_from_slice(&der_cn(issuer_name));
        tbs.extend_from_slice(&der_validity_range(not_before, not_after));
        tbs.extend_from_slice(&der_cn(subject_name));
        tbs.extend_from_slice(subject_spki);
        if let Some(ext) = extra_ext {
            tbs.extend_from_slice(&der_wrap(0xA3, &der_wrap(0x30, &ext)));
        }
        let tbs_der = der_wrap(0x30, &tbs);
        let sig = issuer_kp
            .sign(&SystemRandom::new(), &tbs_der)
            .unwrap()
            .as_ref()
            .to_vec();
        let mut cert = Vec::new();
        cert.extend_from_slice(&tbs_der);
        cert.extend_from_slice(&der_sig_alg_ecdsa_sha256());
        cert.extend_from_slice(&der_bit_string(&sig));
        der_wrap(0x30, &cert)
    }

    /// basicConstraints (CA=true) and keyUsage (keyCertSign) for an issuing certificate.
    pub fn ca_extensions() -> Vec<u8> {
        let extension = |oid: &[u8], value: Vec<u8>| {
            let mut body = der_oid(oid);
            body.extend_from_slice(&der_wrap(0x04, &value));
            der_wrap(0x30, &body)
        };
        let mut out = extension(OID_BASIC_CONSTRAINTS, der_wrap(0x30, &der_bool_val(true)));
        out.extend_from_slice(&extension(OID_KEY_USAGE, der_wrap(0x03, &[0x02, 0x04])));
        out
    }

    pub fn make_attested_chain_custom(
        leaf_kp: &EcdsaKeyPair,
        root_kp: &EcdsaKeyPair,
        opts: &AttestationExtOpts<'_>,
        leaf_serial: &[u8],
        not_before: &[u8],
        not_after: &[u8],
    ) -> (Vec<Vec<u8>>, String) {
        let leaf_spki =
            super::super::protocol::spki_from_uncompressed_p256(leaf_kp.public_key().as_ref()).unwrap();
        let root_spki =
            super::super::protocol::spki_from_uncompressed_p256(root_kp.public_key().as_ref()).unwrap();
        let root_hash = hex::encode(Sha256::digest(&root_spki));
        let root_cert = build_cert_full(
            &[0x01],
            b"240101000000Z",
            b"360101000000Z",
            "Test Root",
            "Test Root",
            &root_spki,
            root_kp,
            Some(ca_extensions()),
        );
        let leaf_cert = build_cert_full(
            leaf_serial,
            not_before,
            not_after,
            "Android Keystore Key",
            "Test Root",
            &leaf_spki,
            root_kp,
            Some(build_android_attestation_ext_full(opts)),
        );
        (vec![leaf_cert, root_cert], root_hash)
    }

    pub fn make_attested_chain(
        leaf_kp: &EcdsaKeyPair,
        root_kp: &EcdsaKeyPair,
        sec_level: u8,
        challenge: &[u8],
    ) -> (Vec<Vec<u8>>, String) {
        make_attested_chain_custom(
            leaf_kp,
            root_kp,
            &AttestationExtOpts {
                sec_level,
                challenge,
                package_name: "ai.vetro.mind",
                apk_sig_sha256: &[0xAB; 32],
                device_locked: true,
                verified_boot_state: 0,
            },
            &[0x02],
            b"250101000000Z",
            b"350101000000Z",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};

    fn gen_p256() -> EcdsaKeyPair {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap()
    }

    #[test]
    fn verifies_strongbox_tee_and_rejects_software_expired_revoked_unlocked_or_foreign_app() {
        let root = gen_p256();
        let leaf = gen_p256();
        let leaf_spki = super::super::protocol::spki_from_uncompressed_p256(leaf.public_key().as_ref()).unwrap();
        let challenge = b"vetro-attestation-challenge-32b!";
        let now_2026 = 1_780_000_000_000i64; // mid-2026
        let empty_revoked = HashSet::new();

        // 1) StrongBox (2) passes when root, validity, Verified Boot, and package match.
        let (chain_sb, root_hash) = test_certs::make_attested_chain(&leaf, &root, 2, challenge);
        let policy = AttestationPolicy {
            allowed_root_spki_hashes: &[&root_hash],
            allowed_packages: DEFAULT_ALLOWED_ANDROID_PACKAGES,
            allowed_apk_sig_sha256: &[],
            revoked_serials: &empty_revoked,
            now_ms: now_2026,
        };
        let ok = verify_android_attestation_chain_with_policy(&chain_sb, challenge, &leaf_spki, &policy).unwrap();
        assert_eq!(ok.attestation_level, "strongbox");
        assert!(ok.hardware_backed);
        assert!(ok.verified_boot_locked);
        assert_eq!(ok.verified_boot_state, 0);
        assert_eq!(ok.package_names, vec!["ai.vetro.mind"]);

        // 2) TEE (1) passes.
        let (chain_tee, _) = test_certs::make_attested_chain(&leaf, &root, 1, challenge);
        let ok_tee = verify_android_attestation_chain_with_policy(&chain_tee, challenge, &leaf_spki, &policy).unwrap();
        assert_eq!(ok_tee.attestation_level, "tee");

        // 3) Software (0) MUST be rejected.
        let (chain_sw, _) = test_certs::make_attested_chain(&leaf, &root, 0, challenge);
        assert!(verify_android_attestation_chain_with_policy(&chain_sw, challenge, &leaf_spki, &policy).is_err());

        // 4) Wrong challenge MUST be rejected.
        assert!(verify_android_attestation_chain_with_policy(&chain_sb, b"other", &leaf_spki, &policy).is_err());

        // 5) Untrusted root MUST be rejected.
        let prod_policy = AttestationPolicy {
            allowed_root_spki_hashes: GOOGLE_ATTESTATION_ROOT_SPKI_SHA256,
            ..policy
        };
        assert!(verify_android_attestation_chain_with_policy(&chain_sb, challenge, &leaf_spki, &prod_policy).is_err());

        // 6) Expired certificate MUST be rejected.
        let (chain_expired, _) = test_certs::make_attested_chain_custom(
            &leaf,
            &root,
            &test_certs::AttestationExtOpts {
                sec_level: 2,
                challenge,
                package_name: "ai.vetro.mind",
                apk_sig_sha256: &[0xAB; 32],
                device_locked: true,
                verified_boot_state: 0,
            },
            &[0x03],
            b"240101000000Z",
            b"250101000000Z",
        );
        assert!(verify_android_attestation_chain_with_policy(&chain_expired, challenge, &leaf_spki, &policy).is_err());

        // 7) Revoked certificate serial MUST be rejected (Google status JSON format).
        let revoked_json = r#"{"entries":{"deadbeef":{"status":"REVOKED","reason":"KEY_COMPROMISE"}}}"#;
        let revoked_set = parse_google_revocation_status_json(revoked_json).unwrap();
        let (chain_revoked, _) = test_certs::make_attested_chain_custom(
            &leaf,
            &root,
            &test_certs::AttestationExtOpts {
                sec_level: 2,
                challenge,
                package_name: "ai.vetro.mind",
                apk_sig_sha256: &[0xAB; 32],
                device_locked: true,
                verified_boot_state: 0,
            },
            &[0x00, 0xDE, 0xAD, 0xBE, 0xEF],
            b"250101000000Z",
            b"350101000000Z",
        );
        let rev_policy = AttestationPolicy {
            revoked_serials: &revoked_set,
            ..policy
        };
        assert!(verify_android_attestation_chain_with_policy(&chain_revoked, challenge, &leaf_spki, &rev_policy).is_err());

        // 8) Unlocked bootloader (deviceLocked=false) MUST be rejected.
        let (chain_unlocked, _) = test_certs::make_attested_chain_custom(
            &leaf,
            &root,
            &test_certs::AttestationExtOpts {
                sec_level: 2,
                challenge,
                package_name: "ai.vetro.mind",
                apk_sig_sha256: &[0xAB; 32],
                device_locked: false,
                verified_boot_state: 0,
            },
            &[0x04],
            b"250101000000Z",
            b"350101000000Z",
        );
        assert!(verify_android_attestation_chain_with_policy(&chain_unlocked, challenge, &leaf_spki, &policy).is_err());

        // 9) Unverified boot state (state=2) MUST be rejected.
        let (chain_unverified, _) = test_certs::make_attested_chain_custom(
            &leaf,
            &root,
            &test_certs::AttestationExtOpts {
                sec_level: 2,
                challenge,
                package_name: "ai.vetro.mind",
                apk_sig_sha256: &[0xAB; 32],
                device_locked: true,
                verified_boot_state: 2,
            },
            &[0x05],
            b"250101000000Z",
            b"350101000000Z",
        );
        assert!(verify_android_attestation_chain_with_policy(&chain_unverified, challenge, &leaf_spki, &policy).is_err());

        // 10) Foreign Android app package MUST be rejected!
        let (chain_foreign, _) = test_certs::make_attested_chain_custom(
            &leaf,
            &root,
            &test_certs::AttestationExtOpts {
                sec_level: 2,
                challenge,
                package_name: "com.evil.stealer",
                apk_sig_sha256: &[0xAB; 32],
                device_locked: true,
                verified_boot_state: 0,
            },
            &[0x06],
            b"250101000000Z",
            b"350101000000Z",
        );
        assert!(verify_android_attestation_chain_with_policy(&chain_foreign, challenge, &leaf_spki, &policy).is_err());

        // 11) APK signature digest pinning rejects mismatched signer.
        let wrong_sig = hex::encode([0xCDu8; 32]);
        let pinned_policy = AttestationPolicy {
            allowed_apk_sig_sha256: &[&wrong_sig],
            ..policy
        };
        assert!(verify_android_attestation_chain_with_policy(&chain_sb, challenge, &leaf_spki, &pinned_policy).is_err());
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn a_hardware_leaf_cannot_vouch_for_a_forged_leaf() {
        use super::test_certs::*;
        use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
        let key = || {
            let rng = ring::rand::SystemRandom::new();
            let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
            EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap()
        };
        let spki = |k: &EcdsaKeyPair| super::super::protocol::spki_from_uncompressed_p256(k.public_key().as_ref()).unwrap();
        let (root, genuine, forged) = (key(), key(), key());
        let cert = |subject: &str, issuer: &str, public: &[u8], signer: &EcdsaKeyPair, ext: Option<Vec<u8>>| {
            build_cert_full(&[0x05], b"250101000000Z", b"350101000000Z", subject, issuer, public, signer, ext)
        };
        let attestation = build_android_attestation_ext_full(&AttestationExtOpts {
            sec_level: 2,
            challenge: b"c",
            package_name: "ai.vetro.mind",
            apk_sig_sha256: &[0xAB; 32],
            device_locked: true,
            verified_boot_state: 0,
        });
        let chain = vec![
            cert("Forged", "Genuine Leaf", &spki(&forged), &genuine, Some(attestation)),
            cert("Genuine Leaf", "Root", &spki(&genuine), &root, None),
            cert("Root", "Root", &spki(&root), &root, Some(ca_extensions())),
        ];
        let root_hash = hex::encode(Sha256::digest(spki(&root)));
        let revoked = HashSet::new();
        let policy = AttestationPolicy {
            allowed_root_spki_hashes: &[&root_hash],
            allowed_packages: DEFAULT_ALLOWED_ANDROID_PACKAGES,
            allowed_apk_sig_sha256: &[],
            revoked_serials: &revoked,
            now_ms: 1_780_000_000_000,
        };
        let error = verify_android_attestation_chain_with_policy(&chain, b"c", &spki(&forged), &policy)
            .err()
            .expect("forged chain accepted");
        assert!(format!("{error:#}").contains("basicConstraints"), "{error:#}");
    }
}
