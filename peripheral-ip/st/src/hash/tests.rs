use super::*;
use hmac::{Hmac, KeyInit, Mac};
use proptest::prelude::*;
use sha2::Digest;

fn config(a: u32, t: u32) -> u32 {
    4 | (a & 1) << 7 | (a & 2) << 17 | t << 4
}
fn digest(a: u32, data: &[u8], key: Option<&[u8]>) -> Vec<u8> {
    macro_rules! oracle {
        ($d:ty) => {
            if let Some(k) = key {
                let mut m = Hmac::<$d>::new_from_slice(k).unwrap();
                m.update(data);
                m.finalize().into_bytes().to_vec()
            } else {
                <$d>::digest(data).to_vec()
            }
        };
    }
    match a {
        0 => oracle!(sha1::Sha1),
        1 => oracle!(md5::Md5),
        2 => oracle!(sha2::Sha224),
        _ => oracle!(sha2::Sha256),
    }
}
fn resume(h: &mut Hash) {
    let mut other = Hash::default();
    for i in [32, 8, 0] {
        other.write(i, h.read(i)).unwrap()
    }
    other.write(0, h.read(0) | 4).unwrap();
    for i in (248..=460).step_by(4) {
        other.write(i, h.read(i)).unwrap()
    }
    *h = other;
}
fn feed(h: &mut Hash, t: u32, data: &[u8], bits: usize, dma: bool) {
    h.write(8, bits as u32 & 31).unwrap();
    for (i, b) in data.chunks(4).enumerate() {
        let mut buf = [0xff; 4];
        buf[..b.len()].copy_from_slice(b);
        let x = u32::from_be_bytes(buf);
        h.write(
            4,
            match t {
                0 => x,
                1 => x.rotate_right(16),
                2 => x.swap_bytes(),
                _ => x.reverse_bits(),
            },
        )
        .unwrap();
        assert!(h.valid(0, 0));
        *h = postcard::from_bytes(&postcard::to_allocvec(h).unwrap()).unwrap();
        if dma && i + 1 == data.len().div_ceil(4) {
            h.dma_complete().unwrap();
            return;
        }
        if h.read(36) & 8 != 0 {
            h.finish();
            resume(h)
        }
    }
    h.write(8, 256).unwrap();
}
fn result(h: &mut Hash, expected: &[u8]) {
    check_banks(h, expected);
    assert_eq!(h.read(36) & 3, 3);
}
fn check_banks(h: &mut Hash, expected: &[u8]) {
    for i in 0..8 {
        let word = h.read(784 + i * 4);
        if i < 5 {
            assert_eq!(word, h.read(12 + i * 4))
        }
        assert_eq!(
            word,
            expected
                .get(i as usize * 4..i as usize * 4 + 4)
                .map_or(0, |b| u32::from_be_bytes(b.try_into().unwrap()))
        );
    }
}
#[test]
fn vectors() {
    // FIPS 180-4, RFC 1321, and HMAC cases 1 and 6 of RFC 2202 and RFC 4231.
    for (a, abc, short, long) in [
        (
            0,
            "a9993e364706816aba3e25717850c26c9cd0d89d",
            "b617318655057264e28bc0b6fb378c8ef146be00",
            "aa4ae5e15272d00e95705637ce8a3b55ed402112",
        ),
        (
            1,
            "900150983cd24fb0d6963f7d28e17f72",
            "9294727a3638bb1c13f48ef8158bfc9d",
            "6b1ab7fe4bd7bf8f0b62e6ce61b9d0cd",
        ),
        (
            2,
            "23097d223405d8228642a477bda255b32aadbce4bda0b3f7e36c9da7",
            "896fb1128abbdf196832107cd49df33f47b4b1169912ba4f53684b22",
            "95e9a0db962095adaebe9b2d6f0dbce2d499f112f2d2b7273fa6870e",
        ),
        (
            3,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7",
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54",
        ),
    ] {
        let k1 = &[11; 20][..if a == 1 { 16 } else { 20 }];
        let k6 = &[0xaa; 131][..if a < 2 { 80 } else { 131 }];
        for (data, key, hex) in [
            (b"abc".as_slice(), None, abc),
            (b"Hi There", Some(k1), short),
            (
                b"Test Using Larger Than Block-Size Key - Hash Key First",
                Some(k6),
                long,
            ),
        ] {
            let mut h = Hash::default();
            let mode = match key {
                None => 0,
                Some(k) if k.len() > 64 => MODE | LONG,
                _ => MODE,
            };
            h.write(0, config(a, 2) | mode).unwrap();
            for s in key.into_iter().chain([data]).chain(key) {
                feed(&mut h, 2, s, s.len() * 8, false);
                h.finish();
            }
            let expected: Vec<_> = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect();
            result(&mut h, &expected);
        }
    }
}
proptest! {
    #[test]
    fn oracles(
        data in prop::collection::vec(any::<u8>(),0..350),
        a in 0..4u32, t in 0..4u32,
        key in prop_oneof![Just(None), Just(Some(vec![0xaa;64])),
            prop::collection::vec(any::<u8>(),0..150).prop_map(Some)],
        dma in any::<bool>(),
    ) {
        let key = key.as_deref();
        let mut h = Hash::default();
        let mut cr = config(a,t);
        if let Some(k) = key {
            cr |= MODE;
            if k.len() > 64 { cr |= LONG }
        }
        h.write(0,cr).unwrap();
        for s in key.into_iter().chain([data.as_slice()]).chain(key) {
            if dma { h.write(0,cr & !4 | DMA).unwrap() }
            feed(&mut h,t,s,s.len()*8,dma);
            assert!(h.valid(0,0));
            h = postcard::from_bytes(&postcard::to_allocvec(&h).unwrap()).unwrap();
            h.finish();
            if h.read(36)&2 == 0 { resume(&mut h) }
        }
        result(&mut h,&digest(a,&data,key));
    }
}

#[test]
fn bit_padding() {
    for bits in [0usize, 1, 31, 32, 33, 440, 447, 448, 511, 512, 513] {
        let data: Vec<_> = (0..bits.div_ceil(8)).map(|i| i as u8 ^ 0xb5).collect();
        for a in 0..4 {
            let mut padded = vec![0; (bits + 65).div_ceil(512) * 64];
            for i in 0..=bits {
                if i == bits || data[i / 8] & (128 >> (i % 8)) != 0 {
                    padded[i / 8] |= 128 >> (i % 8)
                }
            }
            let l = padded.len();
            padded[l - 8..].copy_from_slice(&if a == 1 {
                (bits as u64).to_le_bytes()
            } else {
                (bits as u64).to_be_bytes()
            });
            let mut state = crypto::initial(a);
            for b in padded.chunks_exact(64) {
                crypto::compress(a, &mut state, b.try_into().unwrap())
            }
            let expected: Vec<_> = state[..[5, 4, 7, 8][a as usize]]
                .iter()
                .flat_map(|v| {
                    if a == 1 {
                        v.to_le_bytes()
                    } else {
                        v.to_be_bytes()
                    }
                })
                .collect();
            for t in 0..4 {
                for dma in [true, false] {
                    let mut h = Hash::default();
                    h.write(0, config(a, t) | if dma { 8 } else { 0 }).unwrap();
                    feed(&mut h, t, &data, bits, dma);
                    result(&mut h, &expected);
                }
            }
        }
    }
}
#[test]
fn flags() {
    let mut h = Hash::default();
    assert_eq!(h.read(248), 2);
    h.write(32, 3).unwrap();
    assert!(h.irq());
    for i in 0..16 {
        h.write(4, i).unwrap();
        assert_eq!(h.read(0), 4096 + i * 256);
        assert_eq!(h.read(248), 0)
    }
    assert!(!h.irq());
    h.write(4, 16).unwrap();
    assert_eq!(h.read(36), 8);
    assert_eq!(h.remaining(0) / UNIT, 66);
    h.finish();
    resume(&mut h);
    h.write(8, 1).unwrap();
    h.write(8, 256).unwrap();
    assert_eq!(h.read(8), 1);
    assert_eq!(h.remaining(0) / UNIT, 66);
    h.finish();
    let first = h.read(12);
    h.write(36, 2).unwrap();
    assert_eq!(h.read(36), 2);
    h.write(36, 0).unwrap();
    assert!(!h.irq());
    assert_eq!(h.read(12), first);
}
#[test]
fn digest_survives_dcis_clear_until_init() {
    let mut h = Hash::default();
    h.write(0, config(3, 2)).unwrap();
    h.write(8, 256).unwrap();
    h.finish();
    let expected = sha2::Sha256::digest([]);
    result(&mut h, &expected);
    h.write(36, 0).unwrap();
    assert_eq!(h.read(36) & 2, 0);
    check_banks(&mut h, &expected);
    h.write(0, config(3, 2)).unwrap();
    check_banks(&mut h, &[0; 32]);
}
#[test]
fn dma_suspend() {
    for n in 1..16 {
        let mut h = Hash::default();
        h.write(0, 4 | DMA | MULTI).unwrap();
        for _ in 0..n {
            h.write(4, 0x62626262).unwrap()
        }
        assert_eq!(h.read(0) >> 8 & 15, n);
        h.write(0, MULTI).unwrap();
        assert_eq!(h.read(36), 1);
        resume(&mut h);
        h.write(0, DMA | MULTI).unwrap();
        for _ in n..16 {
            h.write(4, 0x62626262).unwrap()
        }
        h.dma_complete().unwrap();
        assert_eq!(h.read(36), 12);
        h.finish();
        assert_eq!(h.read(36), 5);
        resume(&mut h);
        h.write(8, 256).unwrap();
        result(&mut h, &digest(0, &[98; 64], None))
    }
}
#[test]
fn abort_and_latch() {
    for a in 0..4 {
        let mut h = Hash::default();
        h.write(0, config(a, 0)).unwrap();
        h.write(0, config(3 - a, 0) & !4 | MODE | LONG).unwrap();
        feed(&mut h, 0, &[1; 56], 448, false);
        assert_eq!(h.remaining(0) / UNIT, if a == 0 { 132 } else { 100 });
        result(&mut h, &digest(a, &[1; 56], None));
        h.write(0, 4).unwrap();
        h.write(8, 256).unwrap();
        h.write(0, 4).unwrap();
        assert_eq!(h.read(36), 1);
        assert_eq!(h.read(784), 0)
    }
}
#[test]
fn corrupt_state() {
    let mut h = Hash::default();
    assert!(h.valid(0, 0));
    h.words = 17;
    assert!(!h.valid(0, 0));
    h.words = 0;
    h.work_left = 1;
    assert!(!h.valid(0, 0));
    h.work_left = 0;
    h.state[0] = 0;
    assert!(!h.valid(0, 0))
}
#[test]
fn multipart_deadline() {
    let mut h = Hash::default();
    h.clock(0, 1);
    h.write(0, DMA | MULTI | 4).unwrap();
    for _ in 0..16 {
        h.write(4, 0).unwrap()
    }
    h.dma_complete().unwrap();
    h.write_at(8, 256, 20).unwrap();
    assert_eq!(h.deadline(), Some(132));
    result(&mut h, &digest(0, &[0; 64], None))
}
#[test]
fn fractional_clock() {
    let mut h = Hash::default();
    h.clock(0, 2);
    h.write(8, 256).unwrap();
    h.clock(1, 0);
    h.clock(10, 4);
    assert_eq!(h.deadline(), Some(272));
}
#[test]
fn manual_dma_padding_after_busy() {
    let mut h = Hash::default();
    h.write(0, DMA | MULTI | 4).unwrap();
    h.write(8, 24).unwrap();
    for _ in 0..32 {
        h.write(4, 0x61616161).unwrap()
    }
    h.dma_complete().unwrap();
    h.finish();
    h.write(8, 256).unwrap();
    assert_eq!(h.remaining(0) / UNIT, 66);
    result(&mut h, &digest(0, &[97; 127], None));
}
#[test]
fn manual_dma_key_block() {
    let mut h = Hash::default();
    h.write(0, 4 | MODE | DMA | MULTI).unwrap();
    for _ in 0..16 {
        h.write(4, 0).unwrap()
    }
    h.dma_complete().unwrap();
    h.finish();
    h.write(8, 256).unwrap();
    h.finish();
    assert_eq!(h.read(36), 5)
}
