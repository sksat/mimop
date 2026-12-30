use mimop::bus::BusAccessor;

/// Apply one MMIO operation or return the number of ticks to advance.
pub fn operations<'a, B: BusAccessor<()> + 'a>(
    bases: Vec<u32>,
    gates: &'a [u32],
    resets: &'a [u32],
) -> impl FnMut(&mut B) -> u64 + 'a {
    let mut seed = 0x91bc_002du32;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    move |bus| {
        match random() % 64 {
            0 => {
                let a = gates[random() as usize % gates.len()];
                let _ = bus.write32(&(), a, random() | random());
            }
            1 => {
                let a = resets[random() as usize % resets.len()];
                let _ = bus.write32(&(), a, random() & random());
                let _ = bus.write32(&(), a, 0);
            }
            2..=16 => {
                return u64::from(random() % 512);
            }
            _ => {
                let a = bases[random() as usize % bases.len()] + (random() % 16) * 4;
                if random() & 3 == 0 {
                    let _ = bus.read32(&(), a);
                } else {
                    let v = if random() & 1 == 0 {
                        random() & 255
                    } else {
                        random()
                    };
                    let _ = bus.write32(&(), a, v);
                }
            }
        }
        0
    }
}
