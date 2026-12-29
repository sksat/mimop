use super::{block::PioBlock, instruction::*};
use mimop_core::time::Tick;

fn hash(h: u64, bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(h, |h, b| (h ^ u64::from(*b)).wrapping_mul(1099511628211))
}
#[test]
fn frozen_v0() {
    let mut p = PioBlock::new();
    p.instr_mem[0] = 0xe027;
    p.fifo[2].set_join(true, false);
    p.fifo[2].tx_push(0xdeadbeef);
    p.irq_flags = 0xa5;
    p.set_ctrl(3, Tick(12));
    p.step(Tick(12), 123);
    let state = hash(0, &postcard::to_allocvec(&p).unwrap());
    let mut h = 0;
    for optional in [false, true] {
        for count in 0..=5 - u8::from(optional) {
            for raw in 0..=u16::MAX {
                let d = decode(raw, SideSetConfig { count, optional });
                h = hash(h, &postcard::to_allocvec(&d).unwrap());
            }
        }
    }
    assert_eq!((state, h), (13053538638783161371, 15623737753203269840));
}
