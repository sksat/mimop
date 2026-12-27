//! Deterministic Ethernet peer for the H743 firmware tests.
use std::net::Ipv6Addr;

const HOST: [u8; 6] = [2, 0, 0, 0, 0, 2];
const V4: [u8; 4] = [192, 168, 1, 1];
const V6: [u8; 16] = Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 2).octets();
const ALL: [u8; 16] = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 1).octets();
pub const EMBASSY: Peer<4> = Peer {
    mac: [2, 0, 0, 0, 0, 1],
    ip: [192, 168, 1, 2],
};

pub struct Peer<const N: usize> {
    mac: [u8; 6],
    ip: [u8; N],
}

fn word(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}
fn checksum(data: &[u8]) -> u16 {
    let mut sum = 0u32;
    for pair in data.chunks(2) {
        sum += u16::from_be_bytes([pair[0], pair.get(1).copied().unwrap_or(0)]) as u32;
    }
    while sum > 65535 {
        sum = (sum & 65535) + (sum >> 16);
    }
    !(sum as u16)
}
fn transport(src: &[u8], dst: &[u8], proto: u8, data: &[u8]) -> u16 {
    checksum(
        &[
            src,
            dst,
            &[0, proto],
            &(data.len() as u16).to_be_bytes(),
            data,
        ]
        .concat(),
    )
}

pub fn arp_request() -> Vec<u8> {
    [
        &[255; 6][..],
        &HOST,
        &[8, 6, 0, 1, 8, 0, 6, 4, 0, 1],
        &HOST,
        &V4,
        &[0; 6],
        &EMBASSY.ip,
    ]
    .concat()
}
pub fn check_arp(frame: &[u8]) {
    assert_eq!(frame.len(), 60);
    assert_eq!(
        frame[..42],
        [
            &HOST[..],
            &EMBASSY.mac,
            &[8, 6, 0, 1, 8, 0, 6, 4, 0, 2],
            &EMBASSY.mac,
            &EMBASSY.ip,
            &HOST,
            &V4
        ]
        .concat()
    );
}
impl<const N: usize> Peer<N> {
    fn host(&self) -> &'static [u8] {
        if N == 4 { &V4 } else { &V6 }
    }
    fn packet(&self, proto: u8, mut body: Vec<u8>) -> Vec<u8> {
        let pos = if proto == 17 { 6 } else { 2 };
        let check = transport(self.host(), &self.ip, proto, &body);
        body[pos..pos + 2].copy_from_slice(&if check == 0 { 65535 } else { check }.to_be_bytes());
        let len = body.len() as u16;
        let mut frame = [self.mac, HOST].concat();
        if N == 4 {
            frame.extend([8, 0, 0x45, 0]);
            frame.extend((len + 20).to_be_bytes());
            frame.extend([0, 0, 0, 0, 64, proto, 0, 0]);
            frame.extend(V4);
            frame.extend(self.ip);
            let check = checksum(&frame[14..]);
            frame[24..26].copy_from_slice(&check.to_be_bytes());
        } else {
            frame.extend([0x86, 0xdd, 0x60, 0, 0, 0]);
            frame.extend(len.to_be_bytes());
            frame.extend([proto, 255]);
            frame.extend(V6);
            frame.extend(self.ip);
        }
        frame.extend(body);
        frame
    }
    fn check<'a>(&self, frame: &'a [u8], dst_mac: &[u8], dst: &[u8], proto: u8) -> &'a [u8] {
        assert_eq!(&frame[..6], dst_mac);
        assert_eq!(frame[6..12], self.mac);
        let (offset, len) = if N == 4 {
            assert_eq!(&frame[12..15], &[8, 0, 0x45]);
            assert_eq!(checksum(&frame[14..34]), 0);
            assert_eq!(frame[23], proto);
            (34, word(&frame[16..]) as usize - 20)
        } else {
            assert_eq!(&frame[12..14], &[0x86, 0xdd]);
            assert_eq!(frame[14] >> 4, 6);
            assert_eq!(frame[20], proto);
            (54, word(&frame[18..]) as usize)
        };
        assert_eq!(frame.len(), 60.max(offset + len));
        assert_eq!(frame[offset - 2 * N..offset - N], self.ip);
        assert_eq!(&frame[offset - N..offset], dst);
        let body = &frame[offset..offset + len];
        assert_eq!(transport(&self.ip, dst, proto, body), 0);
        if proto == 17 {
            assert_eq!(word(&body[4..]) as usize, len);
            assert_ne!(word(&body[6..]), 0);
        } else {
            assert_eq!(frame[21], 255);
        }
        body
    }
    pub fn echo_request(&self, data: &[u8]) -> Vec<u8> {
        self.packet(
            17,
            [
                &[0x12, 0x34, 0, 7][..],
                &((data.len() + 8) as u16).to_be_bytes(),
                &[0, 0],
                data,
            ]
            .concat(),
        )
    }
    pub fn check_echo(&self, frame: &[u8], data: &[u8]) {
        let body = self.check(frame, &HOST, self.host(), 17);
        assert_eq!(&body[..4], &[0, 7, 0x12, 0x34]);
        assert_eq!(&body[8..], data);
    }
}
fn source(frame: &[u8]) -> Peer<16> {
    let peer = Peer {
        mac: frame[6..12].try_into().unwrap(),
        ip: frame[22..38].try_into().unwrap(),
    };
    assert!(Ipv6Addr::from(peer.ip).is_unicast_link_local());
    peer
}
pub fn check_broadcast(frame: &[u8]) -> Peer<16> {
    let peer = source(frame);
    let udp = peer.check(frame, &[0x33, 0x33, 0, 0, 0, 1], &ALL, 17);
    assert_eq!(udp.len(), 53);
    assert_eq!(word(udp), 997);
    assert_eq!(word(&udp[2..]), 8888);
    assert_eq!(udp[8..12], 1u32.to_le_bytes());
    assert_eq!(udp[12..18], peer.mac);
    peer
}
fn solicited(ip: [u8; 16]) -> Peer<16> {
    let [a, b, c] = [ip[13], ip[14], ip[15]];
    Peer {
        mac: [0x33, 0x33, 255, a, b, c],
        ip: [255, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 255, a, b, c],
    }
}
impl Peer<16> {
    pub fn solicitation(&self) -> Vec<u8> {
        solicited(self.ip).packet(
            58,
            [&[135, 0, 0, 0, 0, 0, 0, 0][..], &self.ip, &[1, 1], &HOST].concat(),
        )
    }
    pub fn check_advertisement(&self, frame: &[u8]) {
        let body = self.check(frame, &HOST, &V6, 58);
        assert_eq!(&body[..2], &[136, 0]);
        assert_ne!(body[4] & 64, 0);
        assert_eq!(body[8..24], self.ip);
        assert_eq!(&body[24..26], &[2, 1]);
        assert_eq!(body[26..], self.mac);
    }
}
pub fn answer_solicitation(frame: &[u8]) -> Vec<u8> {
    let peer = source(frame);
    let dst = solicited(V6);
    let body = peer.check(frame, &dst.mac, &dst.ip, 58);
    assert_eq!(&body[..2], &[135, 0]);
    assert_eq!(body[8..24], V6);
    assert_eq!(&body[24..26], &[1, 1]);
    assert_eq!(body[26..], peer.mac);
    peer.packet(
        58,
        [&[136, 0, 0, 0, 0x60, 0, 0, 0][..], &V6, &[2, 1], &HOST].concat(),
    )
}

pub fn arp_reply() -> Vec<u8> {
    [
        &EMBASSY.mac[..],
        &HOST,
        &[8, 6, 0, 1, 8, 0, 6, 4, 0, 2],
        &HOST,
        &V4,
        &EMBASSY.mac,
        &EMBASSY.ip,
    ]
    .concat()
}

pub fn check_ping(frame: &[u8], n: u8) {
    let udp = EMBASSY.check(frame, &HOST, &V4, 17);
    assert_eq!(word(udp), 4000);
    assert_eq!(word(&udp[2..]), 4001);
    assert_eq!(&udp[8..], format!("ping {n}").as_bytes());
}
