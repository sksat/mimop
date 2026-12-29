//! Three-block PIO ring. All due state machines observe the same IRQ sample.
use super::{
    block::PioBlockV1 as Block,
    irq::IrqPort,
    registers::{SM_INSTR, SM_STRIDE, SM0_BASE},
    v1::Sample,
};
use crate::write_kind::WriteKind;
use mimop_core::time::Tick;

fn neighbours(i: usize) -> [usize; 3] {
    [i, (i + 2) % 3, (i + 1) % 3]
}

fn sample(blocks: &[&mut Block; 3], i: usize) -> Sample {
    let [own, prev, next] = neighbours(i).map(|j| u32::from(blocks[j].irq_flags));
    Sample::new(own | (prev << 8) | (next << 16))
}

#[cold]
fn commit(blocks: [&mut Block; 3], effects: [u64; 3]) {
    // Each half contains three bytes in own, previous, next order.
    for (i, b) in blocks.into_iter().enumerate() {
        let [own, prev, next] = neighbours(i);
        let merged = effects[own] | (effects[next] >> 8) | (effects[prev] >> 16);
        b.irq_flags = (b.irq_flags & !((merged >> 24) as u8)) | merged as u8;
    }
}

pub fn step_due_linked(blocks: [&mut Block; 3], tick: Tick, pins: [u32; 3]) {
    let mut effects = [0; 3];
    for i in 0..3 {
        if blocks[i].is_due(tick) {
            let mut port = sample(&blocks, i);
            blocks[i].step_port(tick, pins[i], &mut port);
            effects[i] = port.effects;
        }
    }
    if effects[0] | effects[1] | effects[2] != 0 {
        commit(blocks, effects);
    }
}

pub fn write_linked(
    blocks: [&mut Block; 3],
    index: usize,
    offset: u32,
    value: u32,
    kind: WriteKind,
    tick: Tick,
) {
    if offset == 0 {
        let ctrl = kind.apply(blocks[index].ctrl(), value);
        let [_, prev, next] = neighbours(index);
        for (i, shift) in [(prev, 16), (next, 20)] {
            let mask = (ctrl >> shift) & 15;
            if mask == 0 {
                continue;
            }
            let mut enable = blocks[i].ctrl();
            if ctrl & (1 << 25) != 0 {
                enable &= !mask;
            } else if ctrl & (1 << 24) != 0 {
                enable |= mask;
            }
            if ctrl & (1 << 26) != 0 {
                enable |= mask << 8;
            }
            blocks[i].set_ctrl(enable, tick);
        }
    }
    if (SM0_BASE..SM0_BASE + 4 * SM_STRIDE).contains(&offset)
        && (offset - SM0_BASE) % SM_STRIDE == SM_INSTR
    {
        let mut port = sample(&blocks, index);
        blocks[index].force(((offset - SM0_BASE) / SM_STRIDE) as usize, value, &mut port);
        if port.effects != 0 {
            let mut effects = [0; 3];
            effects[index] = port.effects;
            commit(blocks, effects);
        }
    } else {
        blocks[index].write_reg(offset, value, kind, tick);
    }
}
