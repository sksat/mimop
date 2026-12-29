use super::{GpioPending, PioBlockV1 as Block, Tick};
use crate::{
    pio::{link::step_due_linked, v1::Sample},
    write_kind::WriteKind,
};
use proptest::prelude::*;

fn block() -> impl Strategy<Value = Block> {
    (
        any::<[u16; 32]>(),
        any::<[[u32; 4]; 4]>(),
        1u32..16,
        any::<u8>(),
    )
        .prop_map(|(words, configs, mask, flags)| {
            let mut b = Block::new();
            b.instr_mem = words;
            b.irq_flags = flags;
            for (i, [exec, shift, pins, data]) in configs.into_iter().enumerate() {
                let base = 0xc8 + i as u32 * 24;
                let pins = (pins & 0xfffff)
                    | (((pins >> 20) % 33) << 20)
                    | (((pins >> 26) % 6) << 26)
                    | (((pins >> 29) % 6) << 29);
                for (offset, value) in [(4, exec), (8, shift), (20, pins)] {
                    b.write_reg(base + offset, value, WriteKind::Normal, Tick(0));
                }
                b.sm[i].pc = (data & 31) as u8;
                b.sm[i].osr = data;
                b.sm[i].isr = !data;
                b.clkdiv[i].frac = (data >> 16) as u8;
                b.fifo[i].tx_push(data);
            }
            b.set_ctrl(mask, Tick(0));
            b
        })
}

// GPIO priority depends on machine number, independent of instruction evaluation order.
fn shuffled(p: &mut [Block; 3], tick: Tick, pins: [u32; 3], keys: [u8; 12]) {
    let mut order: [usize; 12] = std::array::from_fn(|i| i);
    order.sort_by_key(|i| keys[*i]);
    let mut pending = [[GpioPending::new(); 4]; 3];
    let mut set = [0u8; 3];
    let mut clear = [0u8; 3];
    for n in order {
        let (i, j) = (n / 4, n % 4);
        if p[i].sm_next_due[j] != tick.0 {
            continue;
        }
        let targets = [i, (i + 2) % 3, (i + 1) % 3];
        let mut port = Sample::new(u32::from_le_bytes([
            p[i].irq_flags,
            p[targets[1]].irq_flags,
            p[targets[2]].irq_flags,
            0,
        ]));
        p[i].last_gpio_in = pins[i];
        p[i].step_sm(j, &mut pending[i][j], pins[i], &mut port);
        for (lane, t) in targets.into_iter().enumerate() {
            set[t] |= (port.effects >> (8 * lane)) as u8;
            clear[t] |= (port.effects >> (24 + 8 * lane)) as u8;
        }
    }
    for i in 0..3 {
        for output in &pending[i] {
            p[i].commit_gpio(output);
        }
        p[i].irq_flags = (p[i].irq_flags & !clear[i]) | set[i];
    }
}

proptest! {
    #[test]
    fn step_matches_reference(
        mut b in block(),
        pins in any::<[u32;32]>(),
        fast in any::<bool>(),
    ) {
        if fast {
            b.set_ctrl(1, Tick(0));
            b.sm_config[0].side_set = super::SideSetConfig::none();
            b.sm_config[0].wrap_top = b.sm[0].pc;
            b.sm_config[0].wrap_bottom = b.sm[0].pc;
            b.instr_mem[b.sm[0].pc as usize] = 0xe000 | (b.instr_mem[0] & 0xff);
        }
        let mut reference = b.clone();
        for input in pins {
            let tick = b.next_due().unwrap();
            prop_assert_eq!(reference.next_due(), Some(tick));
            b.step(tick, input);
            reference.step_reference(tick, input);
            prop_assert_eq!(
                postcard::to_allocvec(&b).unwrap(),
                postcard::to_allocvec(&reference).unwrap()
            );
        }
    }

    #[test]
    fn linked_order_independent(
        mut p in proptest::array::uniform3(block()),
        keys in any::<[u8;12]>(),
        pins in any::<[u32;3]>(),
    ) {
        let mut oracle = p.clone();
        for t in 1..=12 {
            step_due_linked(p.each_mut(), Tick(t), pins);
            shuffled(&mut oracle, Tick(t), pins, keys);
            prop_assert_eq!(
                postcard::to_allocvec(&p).unwrap(),
                postcard::to_allocvec(&oracle).unwrap()
            );
            prop_assert_eq!(
                p.each_ref().map(Block::next_due),
                oracle.each_ref().map(Block::next_due)
            );
        }
    }
}
