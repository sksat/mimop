use super::{block::PioBlockV1 as Block, link::*};
use crate::write_kind::WriteKind;
use mimop_core::time::Tick;

fn force(p: &mut [Block; 3], i: usize, raw: u32) {
    write_linked(p.each_mut(), i, 0xd8, raw, WriteKind::Normal, Tick(0));
}
#[test]
fn neighbour_control_wraps_rephases_and_prioritizes_disable() {
    let mut p: [Block; 3] = Default::default();
    for b in &mut p {
        b.clkdiv[0].int = 3;
    }
    p[2].set_ctrl(3, Tick(2));
    write_linked(p.each_mut(), 0, 0, 0x5110101, WriteKind::Set, Tick(2));
    assert_eq!(p.each_ref().map(Block::ctrl), [1, 1, 3]);
    assert_eq!(p[2].next_due(), Some(Tick(3)));
    write_linked(p.each_mut(), 0, 0, 0x7220000, WriteKind::Normal, Tick(2));
    assert_eq!(p.each_ref().map(Block::ctrl), [0, 1, 1]);
    assert_eq!(
        p.each_ref().map(Block::next_due),
        [None, Some(Tick(5)), Some(Tick(5))]
    );
}
#[test]
fn forced_irq_wait_samples_neighbours_immediately() {
    let mut p: [Block; 3] = Default::default();
    force(&mut p, 0, 0xc02f);
    assert_eq!(p[2].irq_flags, 128);
    p[0].set_ctrl(1, Tick(0));
    step_due_linked(p.each_mut(), Tick(1), [0; 3]);
    assert!(p[0].sm[0].stall.is_some());
    p[1].write_reg(0xcc, 0x57, WriteKind::Normal, Tick(1));
    force(&mut p, 1, 0xa025);
    assert_eq!(p[1].sm[0].x, u32::MAX);
    force(&mut p, 1, 0x20df);
    assert_eq!(p[2].irq_flags, 0);
    step_due_linked(p.each_mut(), Tick(2), [0; 3]);
    assert!(p[0].sm[0].stall.is_none());
    assert_eq!(p[0].sm[0].pc, 0);
}
#[test]
fn simultaneous_remote_waits_consume_one_sample() {
    let mut p: [Block; 3] = Default::default();
    for (b, raw) in p.iter_mut().zip([0xc01a, 0x20c2, 0x20ca]) {
        b.instr_mem[0] = raw;
        b.set_ctrl(1, Tick(0));
    }
    step_due_linked(p.each_mut(), Tick(1), [0; 3]);
    assert_eq!(p[1].irq_flags, 4);
    assert_eq!(p.each_ref().map(|b| b.sm[0].pc), [1, 0, 0]);
    step_due_linked(p.each_mut(), Tick(2), [0; 3]);
    assert_eq!(p.each_ref().map(|b| b.sm[0].pc), [0, 1, 1]);
    assert_eq!(p[1].irq_flags, 0);
}

#[test]
fn dma_wakes_only_on_a_rising_fifo_request() {
    let mut p: [Block; 3] = Default::default();
    p[1].instr_mem[0] = 0x8020; // PUSH
    p[1].sm_config[0].wrap_top = 0;
    p[1].set_ctrl(1, Tick(0));
    p[2].instr_mem[0] = 0xc008;
    p[2].set_ctrl(1, Tick(0));
    assert!(step_due_linked_with_dreq(p.each_mut(), Tick(1), [0; 3]));
    assert_eq!(p[1].irq_flags, 1);
    assert!(!step_due_linked_with_dreq(p.each_mut(), Tick(2), [0; 3]));
}

#[test]
fn remote_set_wins_over_local_clear_only_on_the_same_cycle() {
    let mut p: [Block; 3] = Default::default();
    p[2].instr_mem[0] = 0xc018;
    p[0].instr_mem[0] = 0xc040;
    p[0].sm_config[0].wrap_top = 0;
    p[0].set_ctrl(1, Tick(0));
    p[2].set_ctrl(1, Tick(0));
    step_due_linked(p.each_mut(), Tick(1), [0; 3]);
    assert_eq!(p[0].irq_flags, 1);
    step_due_linked(p.each_mut(), Tick(2), [0; 3]);
    assert_eq!(p[0].irq_flags, 0);
}

#[test]
fn shared_inputs_reach_only_due_machines_in_each_block() {
    let mut p: [Block; 3] = Default::default();
    for (i, b) in p.iter_mut().enumerate() {
        b.instr_mem[0] = 0xa020; // MOV X, PINS
        b.instr_mem[1] = 1;
        b.set_ctrl(1, Tick(i as u64));
    }
    for tick in 1..=3 {
        step_shared::<false>(p.each_mut(), Tick(tick), 1 << tick);
    }
    assert_eq!(p.each_ref().map(|b| b.sm[0].x), [2, 4, 8]);
}

#[test]
fn disabled_blocks_ignore_the_sentinel_deadline() {
    let mut p: [Block; 3] = Default::default();
    assert!(!step_shared::<true>(p.each_mut(), Tick(u64::MAX), 123));
    assert_eq!(p.each_ref().map(|b| b.last_gpio_in), [0; 3]);
}

#[test]
fn cached_out_wakes_dma_on_autopull_only() {
    let mut p: [Block; 3] = Default::default();
    let b = &mut p[2];
    b.instr_mem[0] = 0x7021; // OUT X,1 side 1
    b.sm_config[0].side_set.count = 1;
    b.sm_config[0].wrap_top = 0;
    b.sm_config[0].autopull = true;
    b.sm_config[0].pull_threshold = 2;
    b.set_ctrl(1, Tick(0));
    for word in 0..4 {
        assert!(b.fifo[0].tx_push(word));
    }
    for tick in 1..=6 {
        assert_eq!(
            step_due_linked_with_dreq(p.each_mut(), Tick(tick), [0; 3]),
            tick % 2 == 1
        );
        assert_eq!(p[2].gpio_out(), 1);
        if tick % 2 == 1 {
            assert!(p[2].fifo[0].tx_push(0));
        }
    }
}
