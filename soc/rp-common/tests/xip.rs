//! RP2350 §4.4.1.1–3 and RP2040 §2.6.3.2.
use mimop_rp_common::xip::XipCache;

#[test]
fn pin_replaces_tag_and_preserves_physical_bytes() {
    let mut c = XipCache::default();
    c.maintain(7, None);
    c.store(0, [42; 8], None);
    c.maintain(0x4007, None);
    assert_eq!(c.lookup(0, None), None);
    assert_eq!(c.lookup(0x4000, None), Some([42; 8]));
    assert_eq!(c.maintain(0x4003, None), None);
    c.maintain(0x4002, None);
    assert_eq!(c.lookup(0x4000, None), None);
    assert_eq!(c.ram()[0], 42);
}

#[test]
fn random_access_matches_two_way_reference() {
    let mut c = XipCache::default();
    c.exact = true;
    let mut tags = [None; 2048];
    let mut data = [[0; 8]; 2048];
    let mut dirty = [false; 2048];
    let mut hits = 0;
    let mut seed = 1u32;
    let mut rng = 1u32;
    for i in 0..50000 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let addr = (seed >> 16) & !7;
        let set = (addr as usize >> 3) % 1024;
        let hit = [set, set + 1024]
            .into_iter()
            .find(|&j| tags[j] == Some(addr));
        assert_eq!(c.lookup(addr, None), hit.map(|j| data[j]));
        c.record(hit.is_some());
        let slot = if let Some(j) = hit {
            hits += 1;
            j
        } else {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            let j = set + 1024 * (rng as usize & 1);
            let writeback = dirty[j].then(|| (tags[j].unwrap(), data[j]));
            assert_eq!(c.fill(addr, [i as u8; 8], None, true), writeback);
            tags[j] = Some(addr);
            data[j] = [i as u8; 8];
            dirty[j] = false;
            j
        };
        match seed & 7 {
            0 => {
                c.maintain(addr | 2, None);
                tags[slot] = None;
                dirty[slot] = false;
            }
            1 => {
                assert_eq!(
                    c.maintain(addr | 3, None),
                    dirty[slot].then_some((addr, data[slot]))
                );
                dirty[slot] = false;
            }
            2..=4 => {
                data[slot] = [seed as u8; 8];
                dirty[slot] = true;
                assert!(c.store(addr, data[slot], None));
            }
            _ => {}
        }
        assert_eq!(c.counter(12, false), hits);
        assert_eq!(c.counter(16, false), i + 1);
        if i == 24000 {
            c = postcard::from_bytes(&postcard::to_allocvec(&c).unwrap()).unwrap();
        }
    }
}
