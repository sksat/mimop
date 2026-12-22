use essiun_cortex_m::mainline::pmsav7::{Access, Access::*, Pmsa};
use proptest::prelude::*;

type M = Pmsa<16>;
const RW: u32 = 0x0300000f;
const EDGES: [u32; 7] = [
    0,
    0x40000000,
    0x60000000,
    0xa0000000,
    0xe0000000,
    0xe0100000,
    u32::MAX,
];

#[derive(Default)]
struct Model {
    ctrl: u32,
    selected: usize,
    regions: [(u32, u32); 16],
}

impl Model {
    fn write(&mut self, m: &mut M, reg: u32, value: u32) {
        m.write(reg, value).unwrap();
        match reg {
            4 => self.ctrl = value,
            8 => self.selected = value as usize,
            12 | 20 | 28 | 36 => {
                if value & 16 != 0 {
                    self.selected = (value & 15) as usize;
                }
                self.regions[self.selected].0 = value & !31;
            }
            16 | 24 | 32 | 40 => self.regions[self.selected].1 = value,
            _ => unreachable!(),
        }
    }

    // DDI 0403E B3.5. Compare address prefixes, then use the next three
    // address bits as the subregion index. Later matches override earlier ones.
    fn byte(&self, a: u32, k: Access, p: bool, negative: bool) -> bool {
        if a >= 0xe0000000 && k == Execute {
            return false;
        }
        if (0xe0000000..0xe0100000).contains(&a) {
            return true;
        }
        let background = k != Execute || matches!(a >> 29, 0 | 1 | 3 | 4);
        if self.ctrl & 1 == 0 || negative && self.ctrl & 2 == 0 {
            return background;
        }
        let mut allowed = p && self.ctrl & 4 != 0 && background;
        for &(base, r) in &self.regions {
            if r & 1 == 0 {
                continue;
            }
            let bits = 1 + (r >> 1 & 31);
            if bits < 32 && base >> bits != a >> bits {
                continue;
            }
            let index = (a >> (bits - 3)) & 7;
            if bits >= 8 && (r >> 8) & (1 << index) != 0 {
                continue;
            }
            // AP table encoded as user R/W and privileged R/W.
            let rights = [0, 12, 13, 15, 0, 4, 5, 5][(r >> 24 & 7) as usize];
            let bit = 2 * u32::from(p) + u32::from(k == Write);
            allowed = rights & (1 << bit) != 0 && (k != Execute || r & (1 << 28) == 0);
        }
        allowed
    }

    fn check(&self, m: &M, a: u32, n: u32, k: Access, p: bool, neg: bool) {
        let expected = (0..n).all(|i| a.checked_add(i).is_some_and(|b| self.byte(b, k, p, neg)));
        for _ in 0..2 {
            assert_eq!(
                m.permits(a, n, k, p, neg),
                expected,
                "{a:#x}+{n} {k:?} privileged={p} negative={neg} {m:?}"
            );
        }
        assert_eq!(m.clone().permits(a, n, k, p, neg), expected);
    }
}

type Operation = (u8, u32, u32, u32, bool, bool);
fn operation() -> impl Strategy<Value = Operation> {
    (
        0u8..12,
        any::<u32>(),
        any::<u32>(),
        prop_oneof![Just(1u32), Just(2), Just(4), 1u32..=64],
        any::<bool>(),
        any::<bool>(),
    )
}

proptest! {
    #[test]
    fn register_and_access_trace(trace in prop::collection::vec(operation(), 32..96)) {
        replay(trace);
    }
}

fn replay(trace: Vec<Operation>) {
    let mut m = M::default();
    let mut model = Model::default();
    model.write(&mut m, 16, 0x0300003f);
    model.write(&mut m, 4, 1);
    for (op, x, y, n, p, neg) in trace {
        let alias = (y % 4) * 8;
        match op {
            0 => model.write(&mut m, 4, [0, 1, 3, 4, 5, 7][x as usize % 6]),
            1 => model.write(&mut m, 8, x % 16),
            2 | 3 => model.write(&mut m, 12 + alias, x),
            4 | 5 => {
                let ap = [0, 1, 2, 3, 5, 6, 7][x as usize % 7];
                let size = 4 + (y >> 2) % 28;
                model.write(
                    &mut m,
                    16 + alias,
                    (x & 0x1000ff01) | (ap << 24) | (size << 1) | u32::from(op == 5),
                );
            }
            _ => {
                let k = [Read, Write, Execute][op as usize % 3];
                let (base, r) = model.regions[if y & 1 == 0 {
                    model.selected
                } else {
                    (y >> 1 & 15) as usize
                }];
                let size = 1u64 << (1 + (r >> 1 & 31));
                let start = u64::from(base) / size * size;
                let end = (start + size) as u32;
                let a = match y >> 5 & 3 {
                    0 => x,
                    1 => EDGES[x as usize % EDGES.len()],
                    _ => (start + size * u64::from(x % 9) / 8) as u32,
                };
                for b in [
                    a,
                    a.wrapping_sub(1),
                    a.wrapping_add(1),
                    a.wrapping_sub(32),
                    a.wrapping_add(32),
                    start as u32,
                    end.wrapping_sub(1),
                    end,
                ] {
                    model.check(&m, b, n, k, p, neg);
                }
            }
        }
    }
}

#[test]
fn revocation_through_each_alias() {
    for alias in [0, 8, 16, 24] {
        for (reg, value) in [
            (12, 0x100),
            (12, 0x110),
            (16, 15),
            (16, RW | 1 << 28),
            (16, RW | 1 << 12),
            (16, RW - 1),
            (16, 0x03000009),
        ] {
            let mut m = M::default();
            m.write(16, RW).unwrap();
            m.write(4, 1).unwrap();
            assert!(m.permits(128, 2, Execute, true, false));
            m.write(reg + alias, value).unwrap();
            assert!(!m.permits(128, 2, Execute, true, false));
        }
    }
    for (before, after, neg) in [(5, 1, false), (1, 3, true), (0, 1, false)] {
        let mut m = M::default();
        m.write(4, before).unwrap();
        assert!(m.permits(0, 4, Read, true, neg));
        m.write(4, after).unwrap();
        assert!(!m.permits(0, 4, Read, true, neg));
    }
}

#[test]
fn higher_region_begins_after_disabled_subregions() {
    let mut m = M::default();
    m.write(16, 0x0300003f).unwrap();
    m.write(12, 0x111).unwrap();
    m.write(16, 0x0f0f).unwrap();
    m.write(4, 1).unwrap();
    assert!(m.permits(0, 4, Read, false, false));
    assert!(m.permits(383, 1, Read, false, false));
    assert!(!m.permits(383, 2, Read, false, false));
    assert!(!m.permits(384, 1, Read, false, false));
    assert!(m.permits(512, 1, Read, false, false));
    m.write(16, 0x06000f0f).unwrap();
    assert!(m.permits(380, 8, Read, false, false));
    assert!(!m.permits(380, 8, Write, false, false));
    assert!(m.permits(u32::MAX - 31, 32, Write, false, false));
    assert!(m.permits(u32::MAX, 1, Write, false, false));
    assert!(!m.permits(u32::MAX, 2, Write, false, false));
}

#[test]
fn warm_permissions_are_context_specific() {
    let mut m = M::default();
    m.write(16, 0x1500000f).unwrap();
    m.write(4, 1).unwrap();
    assert!(m.permits(0, 4, Read, true, false));
    assert!(!m.permits(0, 4, Read, false, false));
    assert!(!m.permits(0, 4, Write, true, false));
    assert!(!m.permits(0, 4, Execute, true, false));
    assert!(m.permits(0, 4, Read, false, true));
    assert!(!m.permits(0, 4, Read, false, false));
    // A user grant also permits privileged reads under every supported AP.
    m.write(16, 0x0600000f).unwrap();
    assert!(m.permits(0, 4, Read, false, false));
    assert!(m.permits(0, 4, Read, true, false));
    assert!(!m.permits(0, 4, Write, true, false));
}

#[test]
fn default_map_and_ppb_edges() {
    let mut m = M::default();
    let mut model = Model::default();
    for attr in [0, 63, 0x0300003f] {
        model.write(&mut m, 16, attr);
        for ctrl in [0, 1, 3, 5, 7] {
            model.write(&mut m, 4, ctrl);
            for edge in EDGES {
                for kind in [Read, Write, Execute] {
                    for p in [false, true] {
                        for neg in [false, true] {
                            for (a, n) in [
                                (edge.wrapping_sub(32), 32),
                                (edge.wrapping_sub(1), 2),
                                (edge, 1),
                            ] {
                                model.check(&m, a, n, kind, p, neg);
                            }
                        }
                    }
                }
            }
        }
    }
}
