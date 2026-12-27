//! Svc/FprimeProtocol framing. Offsets are exclusive, so the final UART
//! byte of a frame has index `end - 1`.

const START: [u8; 4] = 0xdeadbeef_u32.to_be_bytes();
// Far above firmware packet sizes, but a damaged length must not hide the stream.
const MAX_PAYLOAD: usize = 1024 * 1024;

#[derive(Debug)]
pub struct Frame<'a> {
    pub payload: &'a [u8],
    pub end: usize,
}

#[derive(Debug)]
pub struct Capture<'a> {
    pub frames: Vec<Frame<'a>>,
    pub tail: &'a [u8],
}

pub fn encode(payload: &[u8]) -> Vec<u8> {
    assert!(payload.len() <= MAX_PAYLOAD);
    let mut bytes = Vec::with_capacity(payload.len() + 12);
    bytes.extend(START);
    bytes.extend((payload.len() as u32).to_be_bytes());
    bytes.extend(payload);
    bytes.extend(crc32fast::hash(&bytes).to_be_bytes());
    bytes
}

pub fn decode(stream: &[u8]) -> Result<Capture<'_>, String> {
    let mut frames = Vec::new();
    let mut offset = 0;
    while offset < stream.len() {
        let bytes = &stream[offset..];
        let n = bytes.len().min(4);
        if bytes[..n] != START[..n] {
            return Err(format!("offset {offset}: invalid start word"));
        }
        if bytes.len() < 4 {
            break;
        }
        // Even a partial length must admit at least one valid completion.
        let mut length = [0; 4];
        let n = (bytes.len() - 4).min(4);
        length[..n].copy_from_slice(&bytes[4..4 + n]);
        let len = u32::from_be_bytes(length) as usize;
        if len > MAX_PAYLOAD {
            return Err(format!(
                "offset {offset}: payload length at least {len} exceeds {MAX_PAYLOAD}"
            ));
        }
        let body = 8 + len;
        if bytes.len() < body {
            break;
        }
        let crc = crc32fast::hash(&bytes[..body]).to_be_bytes();
        let n = (bytes.len() - body).min(4);
        if bytes[body..body + n] != crc[..n] {
            return Err(format!("offset {offset}: bad CRC at {}", offset + body));
        }
        if n < 4 {
            break;
        }
        offset += body + 4;
        frames.push(Frame {
            payload: &bytes[8..body],
            end: offset,
        });
    }
    Ok(Capture {
        frames,
        tail: &stream[offset..],
    })
}
