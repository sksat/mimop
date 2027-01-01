use crate::{errata::*, sio::Sio};

// RP2350 D.9.1 and §3.1.11 tables 52 and 68. All steppings are affected.
#[test]
fn rotated_low_bits_only_overflow_with_e1() {
    for revision in REGISTRY.revisions {
        for enabled in [false, true] {
            let v = REGISTRY.variant(revision, "QFN60").unwrap();
            let mut config = ErrataConfig::new(v);
            if !enabled {
                config = config.with_override("RP2350-E1", mimop::errata::Override::ForceOff);
            }
            let mut s = Sio::with_errata(REGISTRY.resolve(&config).unwrap());
            for (core, base) in [(0, 0x80), (1, 0xc0)] {
                s.write(core, base, 1);
                s.write(core, base + 0x2c, 1 | (7 << 10));
                assert_eq!(s.debug_read(1 - core, base), 0);
                assert_eq!(s.read(core, base + 0x2c) >> 23, if enabled { 5 } else { 0 });
                s.write(core, base + 4, 512);
                s.write(core, base + 0x30, 1 | (7 << 10));
                assert_eq!(s.read(core, base + 0x2c) >> 23, if enabled { 7 } else { 6 });
                s.write(core, base + 8, 42);
                assert_eq!(s.debug_read(core, base + 0x14), 42);
                assert_eq!(s.read(core, base), 1);
                assert_eq!(s.read(core, base + 0x14), 42);
                assert_eq!(s.read(core, base), 42);
            }
        }
    }
}
