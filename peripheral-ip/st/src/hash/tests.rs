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
    assert_eq!(h.read(36) & 3, 3);
}
#[test]
fn vectors() {
    for (data, key, first) in [
        (b"abc".as_slice(), None, 0xa9993e36),
        (b"Hi There", Some(&[11; 20][..]), 0xb6173186),
    ] {
        let mut h = Hash::default();
        h.write(0, 0x24 | if key.is_some() { 64 } else { 0 })
            .unwrap();
        for s in key.into_iter().chain([data]).chain(key) {
            feed(&mut h, 2, s, s.len() * 8, false);
            h.finish()
        }
        assert_eq!(h.read(12), first);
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
    h.write(36, 2).unwrap();
    assert_eq!(h.read(36), 2);
    h.write(36, 0).unwrap();
    assert!(!h.irq());
    assert_eq!(h.read(12), 0);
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
