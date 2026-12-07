//! Versioned, checksummed emulator state envelopes.

use serde::{Serialize, de::DeserializeOwned};

const MAGIC: &[u8; 8] = b"ESSIUNST";
const VERSION: u16 = 1;
const CODEC_POSTCARD: u8 = 1;
const MAX_PAYLOAD: usize = 256 * 1024 * 1024;

/// Parsed envelope metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateHeader {
    pub id: String,
    pub variant: Vec<u8>,
    pub schema_version: u32,
    pub envelope_version: u16,
    pub codec_id: u8,
    pub payload_len: u64,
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
}

impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadMagic => write!(f, "not an essiun state file (invalid magic)"),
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
            Self::Unsupported(reason) => write!(f, "state save/restore is not supported: {reason}"),
        }
    }
}

impl std::error::Error for StateError {}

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
pub trait SaveState: Sized {
    fn save_state(&self) -> Result<Vec<u8>, StateError>;
    /// On error, the target remains unchanged.
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError>;
}

/// Encode a versioned postcard payload with a CRC32 envelope.
pub fn encode_state<T: Serialize>(
    id: &str,
    variant: &[u8],
    schema_version: u32,
    value: &T,
) -> Result<Vec<u8>, StateError> {
    let payload = postcard::to_allocvec(value).map_err(|e| StateError::Codec(e.to_string()))?;
    if payload.len() > MAX_PAYLOAD
        || id.len() > u16::MAX as usize
        || variant.len() > u16::MAX as usize
    {
        return Err(StateError::PayloadTooLarge);
    }
    let mut out = Vec::with_capacity(
        8 + 2 + 1 + 4 + 2 + id.len() + 2 + variant.len() + 8 + payload.len() + 4,
    );
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.push(CODEC_POSTCARD);
    out.extend_from_slice(&schema_version.to_le_bytes());
    out.extend_from_slice(&(id.len() as u16).to_le_bytes());
    out.extend_from_slice(id.as_bytes());
    out.extend_from_slice(&(variant.len() as u16).to_le_bytes());
    out.extend_from_slice(variant);
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(&payload);
    let crc = crc32fast::hash(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    Ok(out)
}

/// Validate an envelope and decode its postcard payload.
pub fn decode_state<T: DeserializeOwned>(
    bytes: &[u8],
    expected_id: &str,
    expected_schema_version: u32,
) -> Result<(StateHeader, T), StateError> {
    let mut pos = 0;
    fn take<'a>(bytes: &'a [u8], pos: &mut usize, len: usize) -> Result<&'a [u8], StateError> {
        let end = pos.checked_add(len).ok_or(StateError::Truncated)?;
        let part = bytes.get(*pos..end).ok_or(StateError::Truncated)?;
        *pos = end;
        Ok(part)
    }
    if take(bytes, &mut pos, 8)? != MAGIC {
        return Err(StateError::BadMagic);
    }
    let version = u16::from_le_bytes(take(bytes, &mut pos, 2)?.try_into().unwrap());
    if version != VERSION {
        return Err(StateError::UnknownEnvelopeVersion(version));
    }
    let codec = take(bytes, &mut pos, 1)?[0];
    if codec != CODEC_POSTCARD {
        return Err(StateError::UnknownCodec(codec));
    }
    let schema_version = u32::from_le_bytes(take(bytes, &mut pos, 4)?.try_into().unwrap());
    let id_len = u16::from_le_bytes(take(bytes, &mut pos, 2)?.try_into().unwrap()) as usize;
    let id = std::str::from_utf8(take(bytes, &mut pos, id_len)?)
        .map_err(|_| StateError::InvalidHeader)?
        .to_owned();
    let variant_len = u16::from_le_bytes(take(bytes, &mut pos, 2)?.try_into().unwrap()) as usize;
    let variant = take(bytes, &mut pos, variant_len)?.to_vec();
    let len = u64::from_le_bytes(take(bytes, &mut pos, 8)?.try_into().unwrap());
    if len > MAX_PAYLOAD as u64 {
        return Err(StateError::PayloadTooLarge);
    }
    let payload = take(bytes, &mut pos, len as usize)?;
    let crc_offset = pos;
    let crc = u32::from_le_bytes(take(bytes, &mut pos, 4)?.try_into().unwrap());
    if pos != bytes.len() {
        return Err(StateError::TrailingBytes);
    }
    if crc32fast::hash(&bytes[..crc_offset]) != crc {
        return Err(StateError::ChecksumMismatch);
    }
    if id != expected_id {
        return Err(StateError::IdMismatch {
            expected: expected_id.to_owned(),
            actual: id,
        });
    }
    if schema_version != expected_schema_version {
        return Err(StateError::SchemaMismatch {
            expected: expected_schema_version,
            actual: schema_version,
        });
    }
    let (value, unused) =
        postcard::take_from_bytes(payload).map_err(|e| StateError::Codec(e.to_string()))?;
    if !unused.is_empty() {
        return Err(StateError::TrailingBytes);
    }
    Ok((
        StateHeader {
            id,
            variant,
            schema_version,
            envelope_version: version,
            codec_id: codec,
            payload_len: len,
        },
        value,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(serde::Serialize, serde::Deserialize)]
    struct RegisterMap {
        #[serde(with = "sorted_u32_map")]
        registers: HashMap<u32, u32>,
    }

    fn sample() -> Vec<u8> {
        encode_state("rp2040", b"B2", 1, &vec![1u8, 2, 3]).unwrap()
    }
    fn decode(bytes: &[u8]) -> Result<(StateHeader, Vec<u8>), StateError> {
        decode_state(bytes, "rp2040", 1)
    }
    fn recalc(bytes: &mut [u8]) {
        let n = bytes.len() - 4;
        let crc = crc32fast::hash(&bytes[..n]);
        bytes[n..].copy_from_slice(&crc.to_le_bytes());
    }

    #[test]
    fn round_trip_and_errors() {
        let bytes = sample();
        let (header, value) = decode(&bytes).unwrap();
        assert_eq!(value, vec![1, 2, 3]);
        assert_eq!(header.id, "rp2040");
        assert_eq!(header.variant, b"B2");
        assert_eq!(header.schema_version, 1);
        assert_eq!(header.envelope_version, VERSION);
        assert_eq!(header.codec_id, CODEC_POSTCARD);
        assert_eq!(
            header.payload_len as usize,
            bytes.len() - 8 - 2 - 1 - 4 - 2 - 6 - 2 - 2 - 8 - 4
        );
        let mut bad = bytes.clone();
        bad[0] ^= 1;
        assert_eq!(decode(&bad).unwrap_err(), StateError::BadMagic);
        let mut bad = bytes.clone();
        bad[8] = 2;
        assert_eq!(
            decode(&bad).unwrap_err(),
            StateError::UnknownEnvelopeVersion(2)
        );
        let mut bad = bytes.clone();
        bad[10] = 2;
        assert_eq!(decode(&bad).unwrap_err(), StateError::UnknownCodec(2));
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
        let mut bad = bytes.clone();
        let payload_len_at = 8 + 2 + 1 + 4 + 2 + 6 + 2 + 2;
        bad[payload_len_at..payload_len_at + 8]
            .copy_from_slice(&(MAX_PAYLOAD as u64 + 1).to_le_bytes());
        assert_eq!(decode(&bad).unwrap_err(), StateError::PayloadTooLarge);
        let mut bad = bytes.clone();
        bad[payload_len_at + 8] = 0xff;
        recalc(&mut bad);
        assert!(matches!(decode(&bad), Err(StateError::Codec(_))));
        let mut bad = bytes.clone();
        let payload_len =
            u64::from_le_bytes(bad[payload_len_at..payload_len_at + 8].try_into().unwrap());
        bad[payload_len_at..payload_len_at + 8].copy_from_slice(&(payload_len + 1).to_le_bytes());
        bad.insert(bad.len() - 4, 0);
        recalc(&mut bad);
        assert_eq!(decode(&bad).unwrap_err(), StateError::TrailingBytes);
        let mut bad = bytes.clone();
        bad[17] = 0xff;
        assert_eq!(decode(&bad).unwrap_err(), StateError::InvalidHeader);
    }

    #[test]
    fn register_maps_have_canonical_bytes() {
        let mut first = HashMap::new();
        first.insert(20, 2);
        first.insert(1, 3);
        let mut second = HashMap::new();
        second.insert(1, 3);
        second.insert(20, 2);
        let a = encode_state("map", b"", 1, &RegisterMap { registers: first }).unwrap();
        let b = encode_state("map", b"", 1, &RegisterMap { registers: second }).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn payload_remainder_is_rejected_even_with_valid_checksum() {
        let mut bytes = sample();
        let payload_len_at = 8 + 2 + 1 + 4 + 2 + 6 + 2 + 2;
        let len = u64::from_le_bytes(
            bytes[payload_len_at..payload_len_at + 8]
                .try_into()
                .unwrap(),
        );
        bytes[payload_len_at..payload_len_at + 8].copy_from_slice(&(len + 1).to_le_bytes());
        bytes.insert(bytes.len() - 4, 0);
        recalc(&mut bytes);
        assert_eq!(decode(&bytes).unwrap_err(), StateError::TrailingBytes);
    }

    #[test]
    fn errors_have_user_facing_messages() {
        assert_eq!(
            StateError::ChecksumMismatch.to_string(),
            "state file is corrupted (checksum mismatch)"
        );
        assert_eq!(
            StateError::SchemaMismatch {
                expected: 1,
                actual: 2
            }
            .to_string(),
            "state schema version 2 is not supported (expected 1)"
        );
        assert_eq!(
            StateError::IdMismatch {
                expected: "xiao-rp2040".into(),
                actual: "rp-pico".into()
            }
            .to_string(),
            "state file was saved for board 'rp-pico' but this board is 'xiao-rp2040'"
        );
    }
}
