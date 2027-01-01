//! Three-block PIO ring. All due state machines observe the same IRQ sample.
use super::{
    block::PioBlockV1 as Block,
    registers::{CTRL, SM_INSTR, SM_STRIDE, SM0_BASE},
};
use crate::write_kind::WriteKind;
use mimop::time::Tick;

const NEXTPREV_SM_ENABLE: u32 = 1 << 24;
const NEXTPREV_SM_DISABLE: u32 = 1 << 25;
const NEXTPREV_CLKDIV_RESTART: u32 = 1 << 26;
const PREV_PIO_MASK_LSB: u32 = 16;
const NEXT_PIO_MASK_LSB: u32 = 20;
const CLKDIV_RESTART_LSB: u32 = 8;

fn neighbours(i: usize) -> [usize; 3] {
    [i, (i + 2) % 3, (i + 1) % 3]
}

fn sample_neighbours(blocks: &mut [&mut Block; 3], i: usize) {
    let [_, prev, next] = neighbours(i);
    debug_assert_eq!(blocks[i].cycle, Default::default());
    blocks[i].sample_links(blocks[prev].irq_flags, blocks[next].irq_flags);
}

#[cold]
#[inline(never)]
fn commit(blocks: [&mut Block; 3], effects: [u64; 3]) {
    // Each 24-bit field contains three bytes in own, previous, next order.
    for (i, b) in blocks.into_iter().enumerate() {
        let [own, prev, next] = neighbours(i);
        let [p, n] = b.ext.disconnected;
        let merged = effects[own]
            | ((effects[next] >> 8) & !u64::from_ne_bytes([n; 8]))
            | ((effects[prev] >> 16) & !u64::from_ne_bytes([p; 8]));
        b.irq_flags = (b.irq_flags & !((merged >> 24) as u8)) | merged as u8;
    }
}

/// Step due blocks together so all machines observe the pre-cycle flags.
#[inline]
pub fn step_due_linked(blocks: [&mut Block; 3], tick: Tick, pins: [u32; 3]) {
    step::<false>(blocks, tick, pins[0], pins[1], pins[2]);
}

/// Step the ring and report whether a FIFO request rose during this tick.
#[inline]
pub fn step_due_linked_with_dreq(blocks: [&mut Block; 3], tick: Tick, pins: [u32; 3]) -> bool {
    step::<true>(blocks, tick, pins[0], pins[1], pins[2])
}

/// All three blocks see GPIO0..31 when GPIOBASE is clear.
#[inline(always)]
pub fn step_shared<const WATCH_DMA: bool>(blocks: [&mut Block; 3], tick: Tick, pins: u32) -> bool {
    step::<WATCH_DMA>(blocks, tick, pins, pins, pins)
}

// Inlined so that the usual single due block costs one call per tick.
#[inline(always)]
fn step<const WATCH_DMA: bool>(
    [a, b, c]: [&mut Block; 3],
    tick: Tick,
    pa: u32,
    pb: u32,
    pc: u32,
) -> bool {
    let mut wake = false;
    let mut effects = [0; 3];
    if a.next_due_or_max() == tick.0 {
        wake |= a.step_due::<WATCH_DMA>(tick, pa, c, b, &mut effects[0]);
    }
    if b.next_due_or_max() == tick.0 {
        wake |= b.step_due::<WATCH_DMA>(tick, pb, a, c, &mut effects[1]);
    }
    if c.next_due_or_max() == tick.0 {
        wake |= c.step_due::<WATCH_DMA>(tick, pc, b, a, &mut effects[2]);
    }
    if effects[0] | effects[1] | effects[2] != 0 {
        commit([a, b, c], effects);
    }
    wake
}

impl Block {
    #[inline(never)]
    fn step_due<const WATCH_DMA: bool>(
        &mut self,
        tick: Tick,
        pins: u32,
        prev: &Block,
        next: &Block,
        effects: &mut u64,
    ) -> bool {
        debug_assert_eq!(self.cycle, Default::default());
        // An idle block has the sentinel deadline.
        if self.active_sm_count == 0 {
            return false;
        }
        // A sole enabled machine owns the deadline. Its fast operations touch
        // neither IRQ flags nor FIFO levels.
        let sole = self
            .single_fast
            .then(|| self.ctrl().trailing_zeros() as usize);
        if let Some(i) = sole
            && self.step_single_fast(i, pins)
        {
            return false;
        }
        let before = if WATCH_DMA { self.dreq_mask() } else { 0 };
        self.sample_links(prev.irq_flags, next.irq_flags);
        *effects = match sole {
            Some(i) => self.run_sole(i, pins),
            None => self.step_several(tick, pins),
        };
        WATCH_DMA && self.dreq_mask() & !before != 0
    }
}

/// SM_INSTR samples pins independently of scheduled SM clock edges.
pub fn is_sm_instr(offset: u32) -> bool {
    (SM0_BASE..SM0_BASE + 4 * SM_STRIDE).contains(&offset)
        && (offset - SM0_BASE) % SM_STRIDE == SM_INSTR
}

impl Block {
    /// Cache the fabric isolation gates outside the SM clock path.
    pub fn set_isolation(&mut self, hidden: u64, disconnected: [bool; 2]) {
        self.ext.hidden = hidden;
        self.ext.disconnected = disconnected.map(|off| 0u8.wrapping_sub(off as u8));
        self.last_gpio_in &= !(hidden >> self.gpiobase()) as u32;
    }
    pub fn filtered_inputs(&self) -> bool {
        self.ext.hidden != 0
    }
    pub fn pin_window(&self, pins: u64) -> u32 {
        ((pins & !self.ext.hidden) >> self.gpiobase()) as u32
    }
    fn sample_links(&mut self, prev: u8, next: u8) {
        let [p, n] = self.ext.disconnected;
        self.cycle.neighbours = [prev & !p, next & !n];
    }
    /// Supply the current GPIO window for a forced instruction.
    pub fn sample_forced_pins(&mut self, pins: u32) {
        self.last_gpio_in = pins;
    }
}

/// Apply a bus write including synchronous neighbour operations at the write tick.
pub fn write_linked(
    mut blocks: [&mut Block; 3],
    index: usize,
    offset: u32,
    value: u32,
    kind: WriteKind,
    tick: Tick,
) {
    if offset == CTRL {
        let ctrl = kind.apply(blocks[index].ctrl(), value);
        let [_, prev, next] = neighbours(index);
        for (i, shift) in [(prev, PREV_PIO_MASK_LSB), (next, NEXT_PIO_MASK_LSB)] {
            let mask = (ctrl >> shift) & 15;
            if mask == 0 || blocks[index].ext.disconnected[usize::from(i == next)] != 0 {
                continue;
            }
            let mut enable = blocks[i].ctrl();
            if ctrl & NEXTPREV_SM_DISABLE != 0 {
                enable &= !mask;
            } else if ctrl & NEXTPREV_SM_ENABLE != 0 {
                enable |= mask;
            }
            if ctrl & NEXTPREV_CLKDIV_RESTART != 0 {
                enable |= mask << CLKDIV_RESTART_LSB;
            }
            blocks[i].set_ctrl(enable, tick);
        }
    }
    if is_sm_instr(offset) {
        sample_neighbours(&mut blocks, index);
        let pending = blocks[index].force(((offset - SM0_BASE) / SM_STRIDE) as usize, value, tick);
        if pending != 0 {
            let mut effects = [0; 3];
            effects[index] = pending;
            commit(blocks, effects);
        }
    } else {
        blocks[index].write_reg(offset, value, kind, tick);
    }
}
