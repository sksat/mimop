pub(super) fn crc(data: &[u8]) -> u32 {
    let mut v = !0u32;
    for &b in data {
        v ^= u32::from(b);
        for _ in 0..8 {
            v = (v >> 1) ^ if v & 1 != 0 { 0xedb88320 } else { 0 }
        }
    }
    !v
}

fn word(data: &[u8], i: usize) -> u16 {
    u16::from_be_bytes([data[i], data[i + 1]])
}

fn sum(data: &[u8]) -> u32 {
    data.chunks(2)
        .map(|p| u32::from(u16::from_be_bytes([p[0], *p.get(1).unwrap_or(&0)])))
        .sum()
}

fn fold(mut s: u32) -> u16 {
    while s > 65535 {
        s = (s & 65535) + (s >> 16)
    }
    !(s as u16)
}

pub(super) const HEADER: u32 = 8;
pub(super) const PAYLOAD: u32 = 128;
const BYPASS: u32 = 64;

// RM0433 §58.5.6 pp.2831–2835 Tables 553–554. None checks, Some(CIC) inserts.
pub(super) fn offload(frame: &mut [u8], cic: Option<u32>) -> u32 {
    if frame.len() < 14 || cic == Some(0) {
        return 0;
    }
    let mut start = 14;
    while start + 4 <= frame.len()
        && start < 22
        && matches!(word(frame, start - 2), 0x8100 | 0x88a8)
    {
        start += 4;
    }
    let kind = match word(frame, start - 2) {
        0x0800 => 16,
        0x86dd => 32,
        _ => return 0,
    };
    let ip = &mut frame[start..];
    let (mut h, end, mut proto, address_sum) = if kind == 16 {
        if ip.len() < 20 || ip[0] >> 4 != 4 {
            return kind | HEADER;
        }
        let h = usize::from(ip[0] & 15) * 4;
        if h < 20 || h > ip.len() {
            return kind | HEADER;
        }
        if cic.is_some() {
            ip[10..12].fill(0);
            let c = fold(sum(&ip[..h]));
            ip[10..12].copy_from_slice(&c.to_be_bytes());
        } else if fold(sum(&ip[..h])) != 0 {
            return kind | HEADER;
        }
        if word(ip, 6) & 0x3fff != 0 {
            return kind | BYPASS;
        }
        (h, usize::from(word(ip, 2)), ip[9], sum(&ip[12..20]))
    } else {
        if ip.len() < 40 || ip[0] >> 4 != 6 {
            return kind | HEADER;
        }
        (40, 40 + usize::from(word(ip, 4)), ip[6], sum(&ip[8..40]))
    };
    if cic == Some(1) {
        return kind;
    }
    while kind == 32 && matches!(proto, 0 | 43 | 60) {
        if h + 4 > ip.len() {
            return kind | HEADER;
        }
        if (proto == 0 && h != 40) || (proto == 43 && (cic.is_some() || ip[h + 3] != 0)) {
            return kind | BYPASS;
        }
        let len = 8 * (usize::from(ip[h + 1]) + 1);
        proto = ip[h];
        h += len;
        if h > ip.len() || h > end {
            return kind | HEADER;
        }
    }
    let (pt, field, min) = match proto {
        17 => (1, 6, 8),
        6 => (2, 16, 20),
        1 if kind == 16 => (3, 2, 4),
        58 if kind == 32 => (3, 2, 4),
        2 if kind == 16 => return kind | BYPASS | 4,
        _ => return kind | BYPASS,
    };
    let mut status = kind | pt;
    let limit = end.min(ip.len());
    if limit < h + min {
        return status | PAYLOAD;
    }
    if end > ip.len() {
        status |= PAYLOAD;
    }
    let body = &mut ip[h..limit];
    if proto == 17 && usize::from(word(body, 4)) != end - h {
        status |= PAYLOAD;
    }
    if proto == 6 && !(20..=body.len()).contains(&(usize::from(body[12] >> 4) * 4)) {
        status |= PAYLOAD;
    }
    if cic.is_none() && proto == 17 && word(body, 6) == 0 && kind == 16 {
        return status | BYPASS;
    }
    let pseudo = if proto == 1 || cic == Some(2) {
        0
    } else {
        address_sum + u32::from(proto) + (end - h) as u32
    };
    if cic == Some(3) {
        body[field..field + 2].fill(0);
    }
    let mut value = fold(pseudo + sum(body));
    if cic.is_some() {
        if proto == 17 && value == 0 {
            value = 65535;
        }
        body[field..field + 2].copy_from_slice(&value.to_be_bytes());
    } else if value != 0 {
        status |= PAYLOAD;
    }
    status
}
