use super::*;
use cipher::{BlockCipherEncrypt, KeyInit};

fn oracle(size: u32, key: &[u8], x: u128) -> u128 {
    let mut b = x.to_be_bytes().into();
    match size {
        0 => aes::Aes128::new_from_slice(key)
            .unwrap()
            .encrypt_block(&mut b),
        1 => aes::Aes192::new_from_slice(key)
            .unwrap()
            .encrypt_block(&mut b),
        _ => aes::Aes256::new_from_slice(key)
            .unwrap()
            .encrypt_block(&mut b),
    }
    u128::from_be_bytes(b.into())
}

fn format_word(dt: u32, v: u32) -> u32 {
    match dt {
        0 => v,
        1 => v.rotate_right(16),
        2 => v.swap_bytes(),
        _ => v.reverse_bits(),
    }
}
impl Cryp {
    fn put(&mut self, o: u32, v: u32) {
        self.write_at(o, v, 0).unwrap()
    }
    fn load(&mut self, o: u32, x: u128) {
        for i in 0..4 {
            self.put(o + i * 4, (x >> (96 - i * 32)) as u32)
        }
    }
    fn load_din(&mut self, x: u128) {
        for i in 0..4 {
            self.put(DIN, (x >> (96 - i * 32)) as u32)
        }
    }
    fn cycle(&mut self, n: u64) {
        assert_eq!(self.deadline(), Some(n));
        let bytes = postcard::to_allocvec(self).unwrap();
        *self = postcard::from_bytes(&bytes).unwrap();
        self.finish(n);
    }
    fn block(&mut self, cr: u32, x: u128, n: u64) -> u128 {
        self.put(0, cr | EN);
        let dt = cr >> 6 & 3;
        for i in 0..4 {
            let v = (x >> (96 - 32 * i)) as u32;
            self.put(
                8,
                if cr & 0xb0038 == 0x80008 || cr >> 16 & 3 == 3 {
                    v
                } else {
                    format_word(dt, v)
                },
            )
        }
        self.cycle(n);
        let mut y = 0;
        while self.read_at(4, 0) & 4 != 0 {
            y = y << 32 | format_word(dt, self.read_at(12, 0)) as u128
        }
        y
    }
    fn resume(&mut self) {
        self.put(0, self.cr & !EN);
        let mut copy = Cryp::default();
        copy.clock(0, 1);
        copy.put(0, self.cr);
        for i in (0x40..0x90).step_by(4) {
            copy.put(i, self.read_at(i, 0))
        }
        for (i, key) in self.key.into_iter().enumerate() {
            copy.put(KEY + 4 * i as u32, key)
        }
        copy.put(CR, self.cr | EN);
        *self = copy;
    }
}
#[test]
fn fips197_and_prepared_decryption() {
    let x = 0x00112233445566778899aabbccddeeff;
    for (size, y) in [
        0x69c4e0d86a7b0430d8cdb78070b4c55a,
        0xdda97ca4864cdfe06eaf70a0ec0d7191,
        0x8ea2b7ca516745bfeafc49904b496089,
    ]
    .into_iter()
    .enumerate()
    {
        let mut c = Cryp::default();
        c.clock(0, 1);
        for i in 0..4 + 2 * size {
            let o = 0x30 - 8 * size + 4 * i;
            c.put(o as u32, 0x00010203 + i as u32 * 0x04040404);
            assert_eq!(c.read_at(o as u32, 0), 0)
        }
        let cr = (size as u32) << 8;
        let n = 14 + 2 * size as u64;
        assert_eq!(c.block(cr | 32, x, n), y);
        assert_ne!(c.block(cr | 36, y, n), x);
        c.put(0, cr | 56 | EN);
        c.cycle(n - 2);
        assert_eq!(c.cr & EN, 0);
        assert_eq!(c.block(cr | 36, y, n), x);
    }
}
#[test]
fn sp800_38a_cbc_and_ctr() {
    let mut c = Cryp::default();
    c.clock(0, 1);
    c.load(0x30, 0x2b7e151628aed2a6abf7158809cf4f3c);
    c.load(0x40, 0x000102030405060708090a0b0c0d0e0f);
    let x = 0x6bc1bee22e409f96e93d7e117393172a;
    assert_eq!(c.block(40, x, 14), 0x7649abac8119b246cee98e9b12e9197d);
    c.load(0x40, 0xf0f1f2f3f4f5f6f7f8f9fafbfcfdfeff);
    assert_eq!(c.block(48, x, 14), 0x874d6191b620e3261bef6864990db6ce);
    c.put(0x4c, u32::MAX);
    c.block(48, x, 14);
    assert_eq!(c.read_at(0x4c, 0), 0);
    assert_eq!(c.read_at(0x48, 0), 0xf8f9fafb);
    c.put(CR, EN | 56);
    c.cycle(12);
    c.load(IV, 0x000102030405060708090a0b0c0d0e0f);
    assert_eq!(c.block(44, 0x7649abac8119b246cee98e9b12e9197d, 14), x);
    assert_eq!(
        c.block(44, 0x5086cb9b507219ee95db113a917678b2, 14),
        0xae2d8a571e03ac9c9eb76fac45af8e51
    );
}
#[test]
fn des_and_ede() {
    for mode in 0..4 {
        let mut c = Cryp::default();
        c.clock(0, 1);
        for i in [0x28, 0x30, 0x38] {
            c.put(i, 0x13345779);
            c.put(i + 4, 0x9bbcdff1)
        }
        c.put(0, EN | mode << 3);
        c.put(8, 0x01234567);
        c.put(8, 0x89abcdef);
        c.cycle(if mode < 2 { 48 } else { 16 });
        assert_eq!(c.read_at(12, 0), 0x85e81354);
        assert_eq!(c.read_at(12, 0), 0x0f0ab405);
    }
}
#[test]
fn fifo_service_and_disabled_drain() {
    let mut c = Cryp::default();
    c.clock(0, 1);
    c.put(20, 3);
    for i in 0..=8 {
        assert_eq!(c.read_at(4, 0), u32::from(i == 0) + 2 * u32::from(i < 8));
        assert_eq!(c.read_at(24, 0), u32::from(i < 4));
        assert!(!c.irq());
        if i < 8 {
            c.put(8, i)
        }
    }
    for i in 0..8 {
        assert_eq!(c.read_at(8, 0), i)
    }
    c.put(0, EN | 32);
    assert!(c.irq());
    for _ in 0..4 {
        c.put(8, 0)
    }
    c.put(0x30, 1);
    c.put(0x40, 1);
    c.put(0, 0);
    assert_eq!(c.cr, 32);
    c.cycle(14);
    assert_eq!(c.read_at(0x40, 0), 0);
    assert!(c.irq());
    assert_eq!(c.read_at(12, 0), 0x66e94bd4);
    c.put(0, FLUSH);
    assert!(!c.irq())
}

// Independent polynomial product with explicit reduction modulo x^128+x^7+x^2+x+1.
fn multiply(a: u128, b: u128) -> u128 {
    let mut p = [false; 256];
    for i in 0..128 {
        if a >> (127 - i) & 1 != 0 {
            for j in 0..128 {
                p[i + j] ^= b >> (127 - j) & 1 != 0
            }
        }
    }
    for i in (128..255).rev() {
        if p[i] {
            for j in [0, 1, 2, 7] {
                p[i - 128 + j] ^= true
            }
        }
    }
    p[..128].iter().fold(0, |n, &v| n << 1 | v as u128)
}
#[test]
fn mcgrew_viega_and_sp800_38c_example_one() {
    let mut c = Cryp::default();
    c.clock(0, 1);
    c.load(0x40, 2);
    c.put(0, 0x88000);
    c.cycle(24);
    assert_eq!(c.read_at(0x6c, 0), 3);
    assert_eq!(c.block(0xa0000, 0, 14), 0x0388dace60b6a392f328c2b971b2fe78);
    assert_eq!(
        c.block(0xb0000, 128, 14),
        0xab6e47d42cec13bdf53a67b21257bddf
    );
    c.load(0x30, 0x404142434445464748494a4b4c4d4e4f);
    let ctr = 0x07101112131415160000000000000000;
    c.load(0x40, ctr + 1);
    c.block(0x80008, 0x4f101112131415160000000000000004, 12);
    c.block(0x90008, 0x00080001020304050607000000000000, 14);
    assert_eq!(c.block(0xa0008, 0x20212223 << 96, 25) >> 96, 0x7162015b);
    assert_eq!(c.block(0xb0008, ctr, 14) >> 96, 0x4dac255d)
}
#[test]
fn authenticated_streams() {
    let mut seed = 17u128;
    let mut random = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        seed.rotate_right(55)
    };
    for size in 0..3 {
        for dt in 0..4 {
            for ccm in [false, true] {
                for decrypt in [false, true] {
                    for workaround in [false, true] {
                        for tail in 0..16 {
                            check_stream(size, dt, ccm, decrypt, workaround, tail, &mut random);
                        }
                    }
                }
            }
        }
    }
}
fn check_stream(
    size: u32,
    dt: u32,
    ccm: bool,
    decrypt: bool,
    workaround: bool,
    tail: u32,
    random: &mut impl FnMut() -> u128,
) {
    let mut c = Cryp::default();
    c.clock(0, 1);
    let key: [u8; 32] = std::array::from_fn(|_| random() as u8);
    let key = &key[..16 + size as usize * 8];
    for (i, w) in key.chunks_exact(4).enumerate() {
        c.put(
            (64 - key.len() + 4 * i) as u32,
            u32::from_be_bytes(w.try_into().unwrap()),
        )
    }
    let aes = |x| oracle(size, key, x);
    let cr = 0x80000 | size << 8 | dt << 6 | (u32::from(ccm) * 8) | (u32::from(decrypt) * 4);
    let n = 14 + 2 * size as u64;
    let ctr = random() & !0xffffffff;
    let mut counter = ctr + if ccm { 1 } else { 2 };
    c.load(64, counter);
    let b0 = random();
    let mut mac = if ccm {
        c.block(cr, b0, n - 2);
        aes(b0)
    } else {
        c.put(0, cr | EN);
        c.cycle(2 * n - 4);
        0
    };
    let auth = |v| if ccm { aes(v) } else { multiply(v, aes(0)) };
    let aad = random() % 4;
    for _ in 0..aad {
        c.resume();
        let x = random();
        c.block(cr | 1 << 16, x, if ccm { n } else { 10 });
        mac = auth(mac ^ x)
    }
    let full = if tail == 0 { 0 } else { random() % 4 };
    for i in 0..full + u128::from(tail > 0) {
        c.resume();
        let pad = if i == full { 16 - tail } else { 0 };
        let mask = u128::MAX << (8 * pad);
        let x = random() & mask;
        let y = x ^ aes(counter);
        let text = if ccm == decrypt { y & mask } else { x };
        if workaround && ccm == decrypt && pad != 0 {
            // RM0433 §35.4.8 and HAL CRYP_Workaround retain the payload phase in CTR.
            c.put(CR, cr | 2 << 16);
            let saved_mac =
                std::array::from_fn::<_, 4, _>(|j| c.read_at(CONTEXT + 4 * j as u32, 0));
            let iv = c.read_at(0x6c, 0).wrapping_sub(u32::from(!ccm));
            assert_eq!(iv, counter as u32);
            c.put(0x4c, iv);
            let ctr_mode = (cr & 0x3c4) | 48 | 2 << 16;
            c.put(CR, ctr_mode);
            assert_eq!(c.block(ctr_mode, x, n), y);
            let mut intermediate = text;
            if ccm {
                for (j, word) in saved_mac.into_iter().enumerate() {
                    let change = word ^ c.read_at(CONTEXT + 4 * j as u32, 0);
                    intermediate ^= u128::from(format_word(dt, change)) << (96 - 32 * j)
                }
            }
            c.put(CR, cr | 2 << 16 | EN);
            c.block(cr | if ccm { 1 << 16 } else { 3 << 16 }, intermediate, n);
            if !ccm && dt != 0 {
                assert!(c.write_at(8, 0, 0).is_err());
                return;
            }
        } else {
            assert_eq!(
                c.block(cr | 2 << 16 | pad << 20, x, if ccm { 2 * n - 3 } else { n }),
                y
            );
        }
        mac = auth(mac ^ text);
        counter += 1;
    }
    let footer = if ccm {
        ctr
    } else {
        (aad << 71) | (full * 128 + tail as u128 * 8)
    };
    let tag = if ccm {
        mac ^ aes(ctr)
    } else {
        auth(mac ^ footer) ^ aes(ctr + 1)
    };
    c.put(CR, c.cr & !EN);
    assert_eq!(c.block((cr & !DECRYPT) | 3 << 16, footer, n), tag);
}
#[test]
fn gcm_counter_wrap_and_interleaved_messages() {
    let mut device = Cryp::default();
    device.clock(0, 1);
    let mut saved = [[0u32; 20]; 2];
    for (i, ctx) in saved.iter_mut().enumerate() {
        device.load(64, if i == 0 { 2 } else { 0x1234ffffffff });
        device.put(CR, 0x88000);
        device.cycle(24);
        for (j, word) in ctx.iter_mut().enumerate() {
            *word = device.read_at(64 + 4 * j as u32, 0)
        }
    }
    assert_eq!(saved[1][3], 0);
    assert_eq!(saved[1][2], 0x1234);
    for round in 0..3 {
        for (i, ctx) in saved.iter_mut().enumerate() {
            device.put(CR, 0x80000);
            for (j, &word) in ctx.iter().enumerate() {
                device.put(64 + 4 * j as u32, word)
            }
            device.put(CR, 0x88000);
            let ctr = if i == 0 {
                2 + round
            } else {
                0x123400000000 | u128::from((round as u32).wrapping_sub(1))
            };
            assert_eq!(device.block(0xa0000, 0, 14), oracle(0, &[0; 16], ctr));
            device.put(CR, 0xa0000);
            for (j, word) in ctx.iter_mut().enumerate() {
                *word = device.read_at(64 + 4 * j as u32, 0)
            }
        }
    }
}
#[test]
fn output_levels_and_request_thresholds() {
    let mut c = Cryp::default();
    c.clock(0, 1);
    c.put(CR, EN | 32);
    c.put(DMACR, 3);
    for _ in 0..8 {
        c.put(DIN, 0)
    }
    c.finish(14);
    c.finish(28);
    for i in 0..=8 {
        assert_eq!(
            c.read_at(SR, 28),
            3 + 4 * u32::from(i < 8) + 8 * u32::from(i == 0)
        );
        assert_eq!(c.request(false, 4), i <= 4);
        assert_eq!(c.request(false, 1), i < 8);
        c.read_at(DOUT, 28);
    }
}
#[test]
fn ccm_b0_waits_in_the_fifo_until_enabled() {
    let mut c = Cryp::default();
    c.clock(0, 1);
    c.put(CR, 0x80088);
    c.put(DMACR, 1);
    assert!(!c.request(true, 1));
    let b0 = 0x4f101112131415160000000000000004u128;
    c.load_din(b0);
    // embassy-stm32 0.6.0 polls IFEM here. RM0433 §35.4.15 step f enables first.
    assert_eq!(c.read_at(SR, 0) & IFEM, 0);
    assert_eq!(c.deadline(), None);
    c.put(CR, 0x88088);
    c.cycle(12);
    assert_eq!(c.context[0], oracle(0, &[0; 16], b0));
}

#[test]
fn tdea_distinct_keys_and_cbc_feedback() {
    let mut c = Cryp::default();
    c.clock(0, 1);
    c.load(0x28, 0x0123456789abcdef23456789abcdef01);
    c.put(0x38, 0x456789ab);
    c.put(0x3c, 0xcdef0123);
    let mut crypt = |mode, u: u64| {
        c.put(CR, mode | EN);
        c.put(DIN, (u >> 32) as u32);
        c.put(DIN, u as u32);
        c.cycle(48);
        (u64::from(c.read_at(DOUT, 0)) << 32) | u64::from(c.read_at(DOUT, 0))
    };
    assert_eq!(crypt(0, 0x6bc1bee22e409f96), 0x714772f339841d34);
    assert_eq!(crypt(DECRYPT, 0x714772f339841d34), 0x6bc1bee22e409f96);
    c.put(IV, 0x12345678);
    c.put(IV + 4, 0x90abcdef);
    c.put(CR, EN | 8 | DECRYPT);
    for (x, y) in [
        (0x9d50047a85efb205u64, 0x6bc1bee22e409f96u64),
        (0x9668df9856fd6f64, 0xae2d8a571e03ac9c),
    ] {
        c.put(DIN, (x >> 32) as u32);
        c.put(DIN, x as u32);
        c.cycle(48);
        assert_eq!(c.read_at(DOUT, 0), (y >> 32) as u32);
        assert_eq!(c.read_at(DOUT, 0), y as u32);
    }
}
#[test]
fn invalid_phase_transitions() {
    let mut c = Cryp::default();
    c.clock(0, 1);
    c.put(CR, 0x88000);
    c.cycle(24);
    c.block(0xa0000, 0, 14);
    assert!(c.write_at(CR, 0x98000, 0).is_err());
    c.block(0xb0080, 0, 14);
    c.put(CR, 0xb8000);
    assert!(c.write_at(DIN, 0, 0).is_err());
}

#[test]
fn primitive_oracles() {
    for size in 0..3 {
        let bytes: Vec<u8> = (0..16 + 8 * size as u8)
            .map(|i| i.wrapping_mul(71))
            .collect();
        let words: Vec<_> = bytes
            .chunks_exact(4)
            .map(|b| u32::from_be_bytes(b.try_into().unwrap()))
            .collect();
        let mut x = 0x5180abcdeffedcba123456789abcdef0;
        for _ in 0..32 {
            let y = oracle(size, &bytes, x);
            assert_eq!(crypto::aes::block(&words, x, false), y);
            let mut prepared = words.clone();
            crypto::aes::prepare(&mut prepared);
            assert_eq!(crypto::aes::block(&prepared, y, true), x);
            assert_eq!(crypto::ghash::multiply(x, y), multiply(x, y));
            x = y;
        }
    }
}

#[test]
fn ctr_context_writes_do_not_suppress_next_gcm_init() {
    let mut c = Cryp::default();
    c.clock(0, 1);
    c.put(CR, 6 << 3);
    for o in (CONTEXT..=LAST).step_by(4) {
        c.put(o, 0)
    }
    c.put(CR, EN | 6 << 3);
    c.put(CR, 6 << 3);
    c.put(CR, EN | MODE_HIGH);
    assert!(c.busy());
}
