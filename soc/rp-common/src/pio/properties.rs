use super::{GpioPending, PioBlockV1 as Block, PioCore, PioVersion, Tick, V0, V1};
use crate::{pio::link::step_due_linked, write_kind::WriteKind};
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
    let due = p.each_ref().map(|b| b.next_due() == Some(tick));
    let mut pending = [[GpioPending::new(); 4]; 3];
    let mut set = [0u8; 3];
    let mut clear = [0u8; 3];
    for n in order {
        let (i, j) = (n / 4, n % 4);
        if p[i].sm_next_due[j] != tick.0 {
            continue;
        }
        let targets = [i, (i + 2) % 3, (i + 1) % 3];
        p[i].cycle.neighbours = [p[targets[1]].irq_flags, p[targets[2]].irq_flags];
        p[i].last_gpio_in = pins[i];
        p[i].step_sm(j, &mut pending[i][j], pins[i]);
        let port = std::mem::take(&mut p[i].cycle);
        for (lane, t) in targets.into_iter().enumerate() {
            set[t] |= (port.effects >> (8 * lane)) as u8;
            clear[t] |= (port.effects >> (24 + 8 * lane)) as u8;
        }
    }
    for i in 0..3 {
        for (j, output) in pending[i].iter().enumerate() {
            if !due[i] {
                break;
            }
            let held = p[i].sm[j].held();
            p[i].commit_gpio(&held);
            p[i].commit_gpio(output);
        }
        p[i].irq_flags = (p[i].irq_flags & !clear[i]) | set[i];
    }
}

#[derive(Clone, Debug)]
struct Machine {
    words: [u16; 8],
    kinds: [u8; 8],
    exec: u32,
    shift: u32,
    pins: u32,
    divider: u32,
}

fn machine() -> impl Strategy<Value = Machine> {
    (
        any::<[u16; 8]>(),
        proptest::array::uniform8(0u8..5),
        any::<[u32; 2]>(),
        any::<u32>(),
        0u32..3,
        0x100u32..0x500,
    )
        .prop_map(
            |(words, kinds, [exec, shift], pins, side, divider)| Machine {
                words,
                kinds,
                exec,
                shift,
                pins: (pins & 0xfffff) | (1 << 20) | (1 << 26) | (side << 29),
                divider,
            },
        )
}

/// Machines that mostly wait for transmit data, run delays or set pins, with
/// data and forced instructions arriving between their steps.
fn waiting_machines<V: PioVersion + Clone>(
    machines: [Machine; 4],
    enabled: u32,
    events: Vec<(u8, u32)>,
) -> Result<(), TestCaseError> {
    let mut b = PioCore::<V>::default();
    for (i, m) in machines.into_iter().enumerate() {
        let start = 8 * i as u32;
        for (j, (word, kind)) in m.words.into_iter().zip(m.kinds).enumerate() {
            b.instr_mem[8 * i + j] = match kind {
                0 | 1 => 0x6000 | (word & 0x1fff),
                2 => 0x80a0 | (word & 0x1f40),
                3 => 0xe000 | (word & 0x1fff),
                _ => (word & 0x1f00) | start as u16,
            };
        }
        let base = 0xc8 + i as u32 * 24;
        let wrap = ((start + 7) << 12) | (start << 7);
        for (offset, value) in [
            (0, m.divider << 8),
            (4, (m.exec & 0x60fe_0000) | wrap),
            (8, m.shift & 0x3e0a_0000),
            (20, m.pins),
            (16, start),
        ] {
            b.write_reg(base + offset, value, WriteKind::Normal, Tick(0));
        }
    }
    b.set_ctrl(enabled, Tick(0));
    let mut reference = b.clone();
    for (kind, data) in events {
        let tick = b.next_due().unwrap();
        prop_assert_eq!(reference.next_due(), Some(tick));
        b.step(tick, data);
        reference.step_reference(tick, data);
        for b in [&mut b, &mut reference] {
            let sm = data & 3;
            match kind {
                0 => b.write_reg(0x10 + 4 * sm, data, WriteKind::Normal, tick),
                1 => {
                    let forced = 0xe000 | ((data >> 8) & 0x1fff);
                    b.write_reg(0xd8 + 24 * sm, forced, WriteKind::Normal, tick);
                }
                _ => {}
            }
        }
        prop_assert_eq!(
            postcard::to_allocvec(&b).unwrap(),
            postcard::to_allocvec(&reference).unwrap()
        );
    }
    Ok(())
}

proptest! {
    #[test]
    fn waiting_machines_match_reference(
        machines in proptest::array::uniform4(machine()),
        enabled in 1u32..16,
        events in proptest::collection::vec((0u8..12, any::<u32>()), 1..200),
    ) {
        waiting_machines::<V0>(machines.clone(), enabled, events.clone())?;
        waiting_machines::<V1>(machines, enabled, events)?;
    }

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

// RP2040 §3.5.6.1, RP2350 §11.5.6.1 and SMx_EXECCTRL.
// SM0 writes zero every cycle. SM1 overlays one until OUT's enable drops.
#[test]
fn sticky_overlay() {
    fn check<V: PioVersion>() {
        let mut b = PioCore::<V>::new();
        let control = (1 << 19) | (1 << 18) | (1 << 17);
        for (reg, value) in [
            (0xcc, 0),
            (0xdc, 1 << 26),
            (0xe4, control | (3 << 12)),
            (0xe8, 1 << 19),
            (0xf4, 1 << 20),
        ] {
            b.write_reg(reg, value, WriteKind::Normal, Tick(0));
        }
        assert_eq!(b.read_reg(0xe4) & 0xfe0000, control);
        b.instr_mem[..4].copy_from_slice(&[0xe000, 0x6002, 0xa042, 0x6002]);
        b.sm[1].pc = 1;
        b.sm[1].osr = 0b0111;
        b.set_ctrl(3, Tick(0));
        b.step(Tick(1), 0);
        assert_eq!(b.gpio_out(), 1);
        let saved = postcard::to_allocvec(&b).unwrap();
        let mut b: PioCore<V> = postcard::from_bytes(&saved).unwrap();
        b.restore_caches();
        b.step(Tick(2), 0);
        assert_eq!(b.gpio_out(), 1);
        b.step(Tick(3), 0);
        assert_eq!(b.gpio_out(), 0);
    }
    check::<V0>();
    check::<V1>();
}

// RP2040 §3.5.6.1, RP2350 §11.5.6.1 and CTRL.SM_RESTART.
#[test]
fn sticky_set_and_forced_priority() {
    let mut b = Block::new();
    let mut write = |reg, value| b.write_reg(reg, value, WriteKind::Normal, Tick(0));
    write(0xdc, 1 << 26);
    write(0xf4, 1 << 26);
    write(0xe4, 1 << 17);
    write(0xf0, 0xe001);
    write(0xd8, 0xe000);
    write(0xd8, 0xe081);
    assert_eq!(b.gpio_out() & b.gpio_oe(), 1);
    b.sm_restart(1);
    b.write_reg(0xd8, 0xe000, WriteKind::Normal, Tick(0));
    assert_eq!(b.gpio_out(), 0);
}
