use super::*;
use proptest::prelude::*;

#[derive(Default, Copy, Clone)]
struct Model {
    enabled: bool,
    quiet: bool,
    chain: usize,
    reload: u32,
    live: u32,
    irq: bool,
}
impl Model {
    fn trigger(&mut self) {
        if self.enabled && self.live == 0 {
            self.live = self.reload;
        }
    }
}

fn compare<const N: usize>(ops: &[(usize, u8, u32, bool, bool)]) {
    let mut dma = DmaControllerN::<N>::new();
    let mut model = [Model::default(); 2];
    let map = reg_map::<N>();
    for (i, ch) in model.iter_mut().enumerate() {
        ch.reload = 1;
        dma.write_reg(i as u32 * 64 + 8, 1, WriteKind::Normal);
    }
    for &(i, op, n, enabled, quiet) in ops {
        let base = i as u32 * 64;
        let m = &mut model[i];
        match op {
            0 | 1 => {
                m.enabled = enabled;
                m.quiet = quiet;
                m.chain = n as usize % 2;
                let ctrl = u32::from(enabled)
                    | (63 << map.treq_shift)
                    | ((m.chain as u32) << map.chain_shift)
                    | if quiet { map.irq_quiet_bit } else { 0 };
                dma.write_reg(
                    base + if op == 0 { 16 } else { 12 },
                    ctrl,
                    WriteKind::Normal,
                );
                if op == 1 {
                    m.trigger()
                }
            }
            2..=5 => {
                dma.write_reg(
                    base + [8, 28, 44, 60][op as usize - 2],
                    n,
                    WriteKind::Normal,
                );
                if op <= 3 {
                    m.reload = n
                }
                if op != 2 {
                    m.trigger()
                }
            }
            6 => {
                dma.write_reg(map.abort_offset - 20, n & 3, WriteKind::Normal);
                for (j, ch) in model.iter_mut().enumerate() {
                    if n & (1 << j) != 0 {
                        ch.trigger()
                    }
                }
            }
            7 => {
                dma.write_reg(base + 60, 0, WriteKind::Normal);
                m.irq |= m.quiet;
            }
            8 => {
                dma.write_reg(INTR, 1 << i, WriteKind::Normal);
                m.irq = false;
            }
            _ => {
                if m.enabled && m.live != 0 {
                    dma.commit_transfer(i);
                    m.live -= 1;
                    if m.live == 0 {
                        m.irq |= !m.quiet;
                        let target = m.chain;
                        if target != i {
                            model[target].trigger()
                        }
                    }
                }
            }
        }
        for (j, ch) in model.iter().enumerate() {
            let start = j as u32 * 64;
            assert_eq!(dma.read_reg(start + 8), ch.live);
            assert_eq!(dma.read_reg(start + 0x804), ch.reload);
            assert_eq!(dma.channel_snapshot(j).busy, ch.live != 0);
            assert_eq!(dma.intr_raw() & (1 << j) != 0, ch.irq);
        }
    }
}
proptest! {
 #[test]
 fn sequences(ops in prop::collection::vec((0..2usize,0..14u8,1..5u32,any::<bool>(),any::<bool>()),1..120)){
 compare::<12>(&ops);compare::<16>(&ops);
 }
}
