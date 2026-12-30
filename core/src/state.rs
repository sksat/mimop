//! Versioned, checksummed emulator state envelopes.

use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

const MAGIC: &[u8; 8] = b"MIMOPSAV";
const VERSION: u16 = 2;
const CODEC_POSTCARD: u8 = 1;
const CODEC_ZSTD: u8 = 2;
const MAX_PAYLOAD: usize = 256 * 1024 * 1024;

/// Raw postcard supports browser deflate; zstd preserves the CLI file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum StateCodec {
    Postcard = CODEC_POSTCARD,
    Zstd = CODEC_ZSTD,
}

/// Parsed envelope metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateHeader {
    pub id: String,
    pub variant: Vec<u8>,
    pub schema_version: u32,
    pub envelope_version: u16,
    pub codec_id: u8,
    pub payload_len: u64,
    pub decompressed_len: u64,
    pub mimop_version: String,
    /// SHA-256 of the firmware image file bytes passed to the loader. This is provenance only:
    /// restore does not check it because the payload contains flash and RAM. Distinct files that
    /// load identical memory have different fingerprints.
    pub firmware_fingerprint: Option<[u8; 32]>,
}

/// Metadata that identifies a saved state and records its firmware provenance.
pub struct StateMeta<'a> {
    pub id: &'a str,
    pub variant: &'a [u8],
    pub schema_version: u32,
    /// SHA-256 of the firmware image file bytes passed to the loader; see [`StateHeader`].
    pub firmware_fingerprint: Option<[u8; 32]>,
}

/// Failure to encode or validate a saved emulator state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    BadMagic,
    UnknownEnvelopeVersion(u16),
    UnknownCodec(u8),
    IdMismatch { expected: String, actual: String },
    SchemaMismatch { expected: u32, actual: u32 },
    ChecksumMismatch,
    Truncated,
    TrailingBytes,
    PayloadTooLarge,
    InvalidHeader,
    Codec(String),
    InvalidState(String),
    Unsupported(String),
    UnknownComponent(String),
    DuplicateComponent(String),
    ComponentVersion(String, u32),
    ComponentData(String, String),
    ComponentTooLarge(String),
}

impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadMagic => write!(f, "not a mimop state file (invalid magic)"),
            Self::UnknownEnvelopeVersion(version) => write!(
                f,
                "state envelope version {version} is not supported (expected {VERSION})"
            ),
            Self::UnknownCodec(codec) => write!(f, "state codec {codec} is not supported"),
            Self::IdMismatch { expected, actual } => write!(
                f,
                "state file was saved for board '{actual}' but this board is '{expected}'"
            ),
            Self::SchemaMismatch { expected, actual } => write!(
                f,
                "state schema version {actual} is not supported (expected {expected})"
            ),
            Self::ChecksumMismatch => write!(f, "state file is corrupted (checksum mismatch)"),
            Self::Truncated => write!(f, "state file is truncated"),
            Self::TrailingBytes => write!(f, "state file contains trailing bytes"),
            Self::PayloadTooLarge => write!(f, "state payload is too large"),
            Self::InvalidHeader => write!(f, "state file has an invalid header"),
            Self::Codec(reason) => write!(f, "state payload could not be decoded: {reason}"),
            Self::InvalidState(reason) => write!(f, "state data is invalid: {reason}"),
            Self::UnknownComponent(id) => write!(f, "unknown component '{id}'"),
            Self::DuplicateComponent(id) => write!(f, "duplicate component id '{id}'"),
            Self::ComponentVersion(id, v) => {
                write!(f, "unsupported state version {v} for component '{id}'")
            }
            Self::ComponentData(id, e) => write!(f, "invalid state for component '{id}': {e}"),
            Self::ComponentTooLarge(id) => {
                write!(f, "state of component '{id}' exceeds the size limit")
            }
            Self::Unsupported(reason) => write!(f, "state save/restore is not supported: {reason}"),
        }
    }
}

impl std::error::Error for StateError {}

// Postcard discards serde custom error messages. Retain the structured error
// for the enclosing encode/decode only. Nested calls restore the outer slot.
#[derive(Default)]
struct CodecContext {
    error: Option<StateError>,
    ids: std::collections::BTreeSet<String>,
}
thread_local! {
    static CODEC: std::cell::RefCell<Option<CodecContext>> = const {std::cell::RefCell::new(None)};
}
impl StateError {
    #[doc(hidden)]
    pub fn during_codec(self) -> Self {
        CODEC.with_borrow_mut(|slot| {
            if let Some(c) = slot {
                c.error = Some(self.clone())
            }
        });
        self
    }
}
/// Claim an instance id once per board snapshot, across all controllers.
#[doc(hidden)]
pub fn claim_component(id: &str) -> Result<(), StateError> {
    if id.is_empty() || id.len() > 255 {
        return Err(StateError::InvalidState(
            "component id must be 1..=255 bytes".into(),
        ));
    }
    CODEC.with_borrow_mut(|slot| {
        if let Some(c) = slot
            && !c.ids.insert(id.into())
        {
            return Err(StateError::DuplicateComponent(id.into()));
        }
        Ok(())
    })
}
fn with_codec<T>(f: impl FnOnce() -> postcard::Result<T>) -> Result<T, StateError> {
    struct Guard(Option<CodecContext>);
    impl Drop for Guard {
        fn drop(&mut self) {
            CODEC.replace(self.0.take());
        }
    }
    let _guard = Guard(CODEC.replace(Some(CodecContext::default())));
    f().map_err(|e| {
        CODEC
            .take()
            .and_then(|c| c.error)
            .unwrap_or_else(|| StateError::Codec(e.to_string()))
    })
}

/// Serde support for fixed arrays with const generic lengths.
pub mod array {
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

    pub fn serialize<T: Serialize, S: Serializer, const N: usize>(
        array: &[T; N],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        array.as_slice().serialize(serializer)
    }

    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>, const N: usize>(
        deserializer: D,
    ) -> Result<[T; N], D::Error> {
        Vec::<T>::deserialize(deserializer)?
            .try_into()
            .map_err(|v: Vec<T>| {
                D::Error::custom(format!("expected {N} elements, got {}", v.len()))
            })
    }
}

/// Canonical serialization of register maps without changing runtime lookup cost.
pub mod sorted_u32_map {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::{BTreeMap, HashMap};

    pub fn serialize<S: Serializer>(
        map: &HashMap<u32, u32>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        map.iter()
            .map(|(&k, &v)| (k, v))
            .collect::<BTreeMap<_, _>>()
            .serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<HashMap<u32, u32>, D::Error> {
        Ok(BTreeMap::<u32, u32>::deserialize(deserializer)?
            .into_iter()
            .collect())
    }
}

/// Save and atomically restore an emulator instance.
pub trait SaveState {
    /// Save architectural state. Software breakpoints are excluded from the file.
    fn save_state(&self) -> Result<Vec<u8>, StateError> {
        self.save_state_with(StateCodec::Zstd)
    }
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError>;
    /// On error, the target remains unchanged.
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError>;
}

/// Checks saved invariants and restores derived runtime values after decoding.
pub trait RestoreState {
    fn validate_restored(&self) -> Result<(), StateError>;
    fn rebuild_caches(&mut self);
}

/// SHA-256 of the exact firmware image bytes passed to a board loader.
pub fn firmware_fingerprint(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Canonical postcard bytes used for chip variant metadata.
pub fn variant_bytes<T: Serialize>(variant: &T) -> Result<Vec<u8>, StateError> {
    postcard::to_allocvec(variant).map_err(|e| StateError::Codec(e.to_string()))
}

/// Encode a versioned postcard payload with a CRC32 envelope.
pub fn encode_state<T: Serialize>(meta: StateMeta<'_>, value: &T) -> Result<Vec<u8>, StateError> {
    encode_state_with(meta, value, StateCodec::Zstd)
}

/// Let URL sharing skip zstd work while retaining the same canonical payload.
pub fn encode_state_with<T: Serialize>(
    meta: StateMeta<'_>,
    value: &T,
    codec: StateCodec,
) -> Result<Vec<u8>, StateError> {
    let payload = with_codec(|| postcard::to_allocvec(value))?;
    let decompressed_len = payload.len();
    let stored = match codec {
        StateCodec::Postcard => payload,
        StateCodec::Zstd => ruzstd::encoding::compress_to_vec(
            payload.as_slice(),
            ruzstd::encoding::CompressionLevel::Fastest,
        ),
    };
    let version = env!("CARGO_PKG_VERSION");
    if decompressed_len > MAX_PAYLOAD
        || stored.len() > MAX_PAYLOAD
        || meta.id.len() > u16::MAX as usize
        || meta.variant.len() > u16::MAX as usize
        || version.len() > u16::MAX as usize
    {
        return Err(StateError::PayloadTooLarge);
    }
    let mut out = Vec::with_capacity(64 + meta.id.len() + meta.variant.len() + stored.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.push(codec as u8);
    out.extend_from_slice(&meta.schema_version.to_le_bytes());
    out.extend_from_slice(&(meta.id.len() as u16).to_le_bytes());
    out.extend_from_slice(meta.id.as_bytes());
    out.extend_from_slice(&(meta.variant.len() as u16).to_le_bytes());
    out.extend_from_slice(meta.variant);
    out.extend_from_slice(&(version.len() as u16).to_le_bytes());
    out.extend_from_slice(version.as_bytes());
    match meta.firmware_fingerprint {
        Some(hash) => {
            out.push(1);
            out.extend_from_slice(&hash);
        }
        None => out.push(0),
    }
    out.extend_from_slice(&(stored.len() as u64).to_le_bytes());
    out.extend_from_slice(&(decompressed_len as u64).to_le_bytes());
    out.extend_from_slice(&stored);
    let crc = crc32fast::hash(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    Ok(out)
}

fn take<'a>(bytes: &'a [u8], pos: &mut usize, len: usize) -> Result<&'a [u8], StateError> {
    let end = pos.checked_add(len).ok_or(StateError::Truncated)?;
    let part = bytes.get(*pos..end).ok_or(StateError::Truncated)?;
    *pos = end;
    Ok(part)
}

fn parse_header(bytes: &[u8]) -> Result<(StateHeader, &[u8]), StateError> {
    let mut pos = 0;
    if take(bytes, &mut pos, 8)? != MAGIC {
        return Err(StateError::BadMagic);
    }
    let version = u16::from_le_bytes(take(bytes, &mut pos, 2)?.try_into().unwrap());
    if version != VERSION {
        return Err(StateError::UnknownEnvelopeVersion(version));
    }
    let codec = take(bytes, &mut pos, 1)?[0];
    if codec != CODEC_POSTCARD && codec != CODEC_ZSTD {
        return Err(StateError::UnknownCodec(codec));
    }
    let schema_version = u32::from_le_bytes(take(bytes, &mut pos, 4)?.try_into().unwrap());
    let id_len = u16::from_le_bytes(take(bytes, &mut pos, 2)?.try_into().unwrap()) as usize;
    let id = std::str::from_utf8(take(bytes, &mut pos, id_len)?)
        .map_err(|_| StateError::InvalidHeader)?
        .to_owned();
    let variant_len = u16::from_le_bytes(take(bytes, &mut pos, 2)?.try_into().unwrap()) as usize;
    let variant = take(bytes, &mut pos, variant_len)?.to_vec();
    let version_len = u16::from_le_bytes(take(bytes, &mut pos, 2)?.try_into().unwrap()) as usize;
    let mimop_version = std::str::from_utf8(take(bytes, &mut pos, version_len)?)
        .map_err(|_| StateError::InvalidHeader)?
        .to_owned();
    let firmware_fingerprint = match take(bytes, &mut pos, 1)?[0] {
        0 => None,
        1 => Some(take(bytes, &mut pos, 32)?.try_into().unwrap()),
        _ => return Err(StateError::InvalidHeader),
    };
    let payload_len = u64::from_le_bytes(take(bytes, &mut pos, 8)?.try_into().unwrap());
    let decompressed_len = u64::from_le_bytes(take(bytes, &mut pos, 8)?.try_into().unwrap());
    if payload_len > MAX_PAYLOAD as u64 || decompressed_len > MAX_PAYLOAD as u64 {
        return Err(StateError::PayloadTooLarge);
    }
    if codec == CODEC_POSTCARD && payload_len != decompressed_len {
        return Err(StateError::InvalidHeader);
    }
    let payload = take(bytes, &mut pos, payload_len as usize)?;
    let crc_offset = pos;
    let crc = u32::from_le_bytes(take(bytes, &mut pos, 4)?.try_into().unwrap());
    if pos != bytes.len() {
        return Err(StateError::TrailingBytes);
    }
    if crc32fast::hash(&bytes[..crc_offset]) != crc {
        return Err(StateError::ChecksumMismatch);
    }
    Ok((
        StateHeader {
            id,
            variant,
            schema_version,
            envelope_version: version,
            codec_id: codec,
            payload_len,
            decompressed_len,
            mimop_version,
            firmware_fingerprint,
        },
        payload,
    ))
}

/// Validate magic, version, codec, lengths, and CRC without decoding the payload.
pub fn peek_state_header(bytes: &[u8]) -> Result<StateHeader, StateError> {
    parse_header(bytes).map(|(header, _)| header)
}

/// Return the canonical uncompressed postcard payload after envelope validation.
#[doc(hidden)]
pub fn state_payload_bytes(bytes: &[u8]) -> Result<Vec<u8>, StateError> {
    use std::io::Read;
    let (header, stored) = parse_header(bytes)?;
    if header.codec_id == CODEC_POSTCARD {
        return Ok(stored.to_vec());
    }
    // ruzstd allocates its window at frame initialization; its encoder uses at least 128 KiB.
    let mut decoder = ruzstd::decoding::StreamingDecoder::new_with_max_window_size(
        stored,
        header.decompressed_len.max(128 * 1024),
    )
    .map_err(|e| StateError::Codec(e.to_string()))?;
    if decoder.decoder.content_size() > header.decompressed_len {
        return Err(StateError::InvalidHeader);
    }
    let mut buf = Vec::with_capacity((header.decompressed_len as usize).min(1024 * 1024));
    decoder
        .by_ref()
        .take(header.decompressed_len + 1)
        .read_to_end(&mut buf)
        .map_err(|e| StateError::Codec(e.to_string()))?;
    if buf.len() as u64 != header.decompressed_len {
        return Err(StateError::InvalidHeader);
    }
    if !decoder.get_ref().is_empty() {
        return Err(StateError::TrailingBytes);
    }
    Ok(buf)
}

/// Validate an envelope and decode its postcard payload.
pub fn decode_state<T: DeserializeOwned>(
    bytes: &[u8],
    expected_id: &str,
    expected_schema_version: u32,
) -> Result<(StateHeader, T), StateError> {
    let header = peek_state_header(bytes)?;
    if header.id != expected_id {
        return Err(StateError::IdMismatch {
            expected: expected_id.into(),
            actual: header.id,
        });
    }
    if header.schema_version != expected_schema_version {
        return Err(StateError::SchemaMismatch {
            expected: expected_schema_version,
            actual: header.schema_version,
        });
    }
    let inflated = state_payload_bytes(bytes)?;
    let payload = inflated.as_slice();
    let (value, unused) = with_codec(|| postcard::take_from_bytes(payload))?;
    if !unused.is_empty() {
        return Err(StateError::TrailingBytes);
    }
    Ok((header, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postcard_codec_round_trips_with_canonical_payload() {
        let raw = encode_state_with(meta(), &vec![1u8, 2, 3], StateCodec::Postcard).unwrap();
        let compressed = encode_state(meta(), &vec![1u8, 2, 3]).unwrap();
        assert_eq!(peek_state_header(&raw).unwrap().codec_id, 1);
        assert_eq!(decode(&raw).unwrap().1, vec![1, 2, 3]);
        assert_eq!(
            state_payload_bytes(&raw).unwrap(),
            state_payload_bytes(&compressed).unwrap()
        );
    }

    fn meta() -> StateMeta<'static> {
        StateMeta {
            id: "rp2040",
            variant: b"B2",
            schema_version: 1,
            firmware_fingerprint: Some([7; 32]),
        }
    }
    fn sample() -> Vec<u8> {
        encode_state(meta(), &vec![1u8, 2, 3]).unwrap()
    }
    fn decode(bytes: &[u8]) -> Result<(StateHeader, Vec<u8>), StateError> {
        decode_state(bytes, "rp2040", 1)
    }
    fn recalc(bytes: &mut [u8]) {
        let n = bytes.len() - 4;
        let crc = crc32fast::hash(&bytes[..n]);
        bytes[n..].copy_from_slice(&crc.to_le_bytes());
    }
    fn payload_offset(bytes: &[u8]) -> usize {
        bytes.len() - peek_state_header(bytes).unwrap().payload_len as usize - 4
    }

    #[test]
    fn round_trip_and_header() {
        let bytes = sample();
        let (header, value) = decode(&bytes).unwrap();
        assert_eq!(value, vec![1, 2, 3]);
        assert_eq!(header.id, "rp2040");
        assert_eq!(header.variant, b"B2");
        assert_eq!(header.firmware_fingerprint, Some([7; 32]));
        assert_eq!(header.mimop_version, env!("CARGO_PKG_VERSION"));
        assert_eq!(header.codec_id, CODEC_ZSTD);
        assert_eq!(header.decompressed_len, 4);
        assert_eq!(peek_state_header(&bytes).unwrap(), header);
        assert_eq!(sample(), bytes);
        let mut other_build = bytes.clone();
        let version_at = other_build
            .windows(env!("CARGO_PKG_VERSION").len())
            .position(|window| window == env!("CARGO_PKG_VERSION").as_bytes())
            .unwrap();
        other_build[version_at] = b'9';
        recalc(&mut other_build);
        assert_eq!(decode(&other_build).unwrap().1, value);
    }
    #[test]
    fn register_maps_have_canonical_bytes() {
        use serde::Serialize;
        use std::collections::HashMap;
        #[derive(Serialize)]
        struct Registers(#[serde(with = "sorted_u32_map")] HashMap<u32, u32>);
        let first = Registers(HashMap::from([(9, 90), (1, 10), (4, 40)]));
        let second = Registers(HashMap::from([(4, 40), (9, 90), (1, 10)]));
        assert_eq!(
            postcard::to_allocvec(&first).unwrap(),
            postcard::to_allocvec(&second).unwrap()
        );
    }
    #[test]
    fn payload_remainder_is_rejected_even_with_valid_checksum() {
        let mut bytes = sample();
        let start = payload_offset(&bytes);
        let mut payload = postcard::to_allocvec(&vec![1u8, 2, 3]).unwrap();
        payload.push(0);
        let stored = ruzstd::encoding::compress_to_vec(
            payload.as_slice(),
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        bytes.splice(start..bytes.len() - 4, stored.iter().copied());
        bytes[start - 16..start - 8].copy_from_slice(&(stored.len() as u64).to_le_bytes());
        bytes[start - 8..start].copy_from_slice(&(payload.len() as u64).to_le_bytes());
        recalc(&mut bytes);
        assert_eq!(decode(&bytes).unwrap_err(), StateError::TrailingBytes);
    }
    #[test]
    fn errors_have_user_facing_messages() {
        for error in [
            StateError::BadMagic,
            StateError::ChecksumMismatch,
            StateError::TrailingBytes,
            StateError::IdMismatch {
                expected: "pico".into(),
                actual: "uno".into(),
            },
            StateError::SchemaMismatch {
                expected: 1,
                actual: 2,
            },
            StateError::InvalidState("bad GPIO".into()),
        ] {
            let message = error.to_string();
            assert!(!message.is_empty());
            assert!(
                message.contains("state") || message.contains("pico"),
                "{message}"
            );
        }
    }
    #[test]
    fn envelope_errors() {
        let bytes = sample();
        let mut bad = bytes.clone();
        bad[0] ^= 1;
        assert_eq!(decode(&bad).unwrap_err(), StateError::BadMagic);
        let mut bad = bytes.clone();
        bad[8] = 1;
        assert_eq!(
            decode(&bad).unwrap_err(),
            StateError::UnknownEnvelopeVersion(1)
        );
        let mut bad = bytes.clone();
        bad[10] = 3;
        assert_eq!(decode(&bad).unwrap_err(), StateError::UnknownCodec(3));
        assert!(matches!(
            decode_state::<Vec<u8>>(&bytes, "other", 1),
            Err(StateError::IdMismatch { .. })
        ));
        assert!(matches!(
            decode_state::<Vec<u8>>(&bytes, "rp2040", 2),
            Err(StateError::SchemaMismatch { .. })
        ));
        let mut bad = bytes.clone();
        bad[20] ^= 1;
        assert_eq!(decode(&bad).unwrap_err(), StateError::ChecksumMismatch);
        assert_eq!(
            decode(&bytes[..bytes.len() - 1]).unwrap_err(),
            StateError::Truncated
        );
        let mut bad = bytes.clone();
        bad.push(0);
        assert_eq!(decode(&bad).unwrap_err(), StateError::TrailingBytes);
    }
    #[test]
    fn raw_codec_and_corrupt_zstd() {
        let mut bytes = sample();
        let start = payload_offset(&bytes);
        let raw = postcard::to_allocvec(&vec![1u8, 2, 3]).unwrap();
        bytes[10] = CODEC_POSTCARD;
        bytes.splice(start..bytes.len() - 4, raw.clone());
        let stored_len = start - 16;
        bytes[stored_len..stored_len + 8].copy_from_slice(&(raw.len() as u64).to_le_bytes());
        recalc(&mut bytes);
        assert_eq!(decode(&bytes).unwrap().1, vec![1, 2, 3]);
        let mut malformed = bytes.clone();
        malformed[start] = 0xff;
        recalc(&mut malformed);
        assert!(matches!(decode(&malformed), Err(StateError::Codec(_))));
        let mut trailing = bytes.clone();
        trailing.insert(trailing.len() - 4, 0);
        trailing[stored_len..stored_len + 8]
            .copy_from_slice(&((raw.len() + 1) as u64).to_le_bytes());
        trailing[stored_len + 8..stored_len + 16]
            .copy_from_slice(&((raw.len() + 1) as u64).to_le_bytes());
        recalc(&mut trailing);
        assert_eq!(decode(&trailing).unwrap_err(), StateError::TrailingBytes);
        let mut bad = sample();
        let start = payload_offset(&bad);
        bad[start] = 0;
        recalc(&mut bad);
        assert!(matches!(decode(&bad), Err(StateError::Codec(_))));
        let mut bad = sample();
        let start = payload_offset(&bad);
        bad.insert(bad.len() - 4, 0);
        let stored_len = (bad.len() - start - 4) as u64;
        bad[start - 16..start - 8].copy_from_slice(&stored_len.to_le_bytes());
        recalc(&mut bad);
        assert_eq!(decode(&bad).unwrap_err(), StateError::TrailingBytes);
        let mut bad = sample();
        let start = payload_offset(&bad);
        let decoded_len = start - 8;
        bad[decoded_len..decoded_len + 8].copy_from_slice(&2u64.to_le_bytes());
        recalc(&mut bad);
        assert!(decode(&bad).is_err());
    }
}
