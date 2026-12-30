use mimop_core::bus::MockBus;
use mimop_riscv::DecodeCache;
use mimop_riscv::hazard3::{Hart, Hazard3Config, SleepMode, StepOutcome};

fn hart() -> Hart {
    Hart::new(Hazard3Config::rp2350(0))
}

fn step(h: &mut Hart, bus: &mut MockBus) -> StepOutcome {
    h.step(bus, &(), &mut DecodeCache::new())
}
fn csr(h: &mut Hart, addr: u16, raw: u32) -> u32 {
    let mut bus = MockBus::new(0, 64);
    let word = (u32::from(addr) << 20) | (2 << 15) | (2 << 12) | (10 << 7) | 0x73;
    bus.load(0, &word.to_le_bytes());
    h.set_reg(2, raw);
    h.set_pc(0);
    assert_eq!(step(h, &mut bus), StepOutcome::Retired);
    h.reg(10)
}
fn write_csr(h: &mut Hart, addr: u16, raw: u32) {
    let mut bus = MockBus::new(0, 16);
    let word = (u32::from(addr) << 20) | (2 << 15) | (1 << 12) | 0x73;
    bus.load(0, &word.to_le_bytes());
    h.set_reg(2, raw);
    h.set_pc(0);
    assert_eq!(step(h, &mut bus), StepOutcome::Retired);
}

#[test]
fn force_level_priority_and_boundary() {
    // Hazard3 sw_testcases/irq_force.c: sampling MEINEXT consumes force once.
    let mut h = hart();
    h.set_irq(0, true);
    h.csr_write_debug(0xbe0, 1 << 16);
    assert_eq!(h.csr_read_debug(0xbe4), Some(0));
    h.csr_write_debug(0xbe2, 1 << 16);
    assert_eq!(h.csr_read_debug(0xbe2), Some(1 << 16));
    let mut bus = MockBus::new(0, 64);
    bus.load(0, &0xbe4_11573u32.to_le_bytes()); // csrrw a0, meinext, x2; read clears force
    h.set_reg(2, 0);
    assert_eq!(step(&mut h, &mut bus), StepOutcome::Retired);
    assert_eq!(h.csr_read_debug(0xbe2), Some(0));
    assert_eq!(h.csr_read_debug(0xbe4), Some(0));
    h.set_irq(0, false);
    assert_eq!(h.csr_read_debug(0xbe4), Some(1 << 31));
}

#[test]
fn block_and_unblock() {
    let mut h = hart();
    let mut bus = MockBus::new(0, 64);
    bus.load(0, &0x0000_2033u32.to_le_bytes()); // slt x0, x0, x0
    h.post_unblock();
    assert_eq!(step(&mut h, &mut bus), StepOutcome::Retired);
    assert_eq!(h.sleep_state().mode, SleepMode::Awake);
    h.set_pc(0);
    assert_eq!(step(&mut h, &mut bus), StepOutcome::Retired);
    assert_eq!(step(&mut h, &mut bus), StepOutcome::Sleeping);
    h.post_unblock();
    assert_eq!(h.sleep_state().mode, SleepMode::Awake);
    h.set_pc(4);
    bus.load(4, &0x0010_2033u32.to_le_bytes()); // slt x0, x0, x1
    assert_eq!(step(&mut h, &mut bus), StepOutcome::Retired);
    assert!(h.take_unblock_out());
    assert!(!h.take_unblock_out());
}

#[test]
fn windows_and_priority_order() {
    // Hazard3 sw_testcases/irq_set_all_with_pri.c: priority then IRQ number.
    let mut h = hart();
    h.set_irq(51, true);
    h.set_irq(2, true);
    h.set_irq(3, true);
    assert_eq!(csr(&mut h, 0xbe1, 3), 1 << 19);
    assert_eq!(csr(&mut h, 0xbe1, 4), 0);
    write_csr(&mut h, 0xbe0, (1 << 19) | 3);
    write_csr(&mut h, 0xbe0, 3 << 18);
    assert_eq!(h.csr_read_debug(0xbe4), Some(2 * 4));
    write_csr(&mut h, 0xbe3, 5 << 24); // IRQ 2 priority 5
    write_csr(&mut h, 0xbe3, (5 << 24) | (7 << 28)); // IRQ 3 priority 7
    assert_eq!(h.csr_read_debug(0xbe4), Some(3 * 4));
    write_csr(&mut h, 0xbe3, (7 << 24) | (7 << 28));
    assert_eq!(h.csr_read_debug(0xbe4), Some(2 * 4));
    assert_eq!(csr(&mut h, 0xbe3, 13), 0);
    assert_eq!(csr(&mut h, 0xbe0, 4), 0);
    h.set_irq(2, false);
    h.set_irq(3, false);
    assert_eq!(h.csr_read_debug(0xbe4), Some(51 * 4));
    assert_eq!(csr(&mut h, 0xbe3, 12) >> 28, 0);
}

#[test]
fn non_external_trap_keeps_priority_context() {
    let mut h = hart();
    let mut bus = MockBus::new(0, 64);
    bus.load(0, &0x0000_0073u32.to_le_bytes());
    h.csr_write_debug(0xbe5, (9 << 16) | (3 << 24) | 1);
    assert_eq!(step(&mut h, &mut bus), StepOutcome::Trap { mcause: 11 });
    let ctx = h.csr_read_debug(0xbe5).unwrap();
    assert_eq!((ctx >> 16) & 31, 9);
    assert_eq!((ctx >> 24) & 15, 3);
    assert_eq!(ctx & 1, 0);
}

#[test]
fn block_wakes_on_enabled_irq_and_sleep_depth_is_configurable() {
    let mut h = hart();
    let mut bus = MockBus::new(0, 64);
    bus.load(0, &0x0000_2033u32.to_le_bytes());
    bus.load(4, &0x0000_0013u32.to_le_bytes());
    h.csr_write_debug(0xbf0, 3);
    h.csr_write_debug(0x304, 8);
    assert_eq!(step(&mut h, &mut bus), StepOutcome::Retired);
    assert_eq!(h.sleep_state().mode, SleepMode::Block);
    assert!(!h.sleep_state().deepsleep);
    assert!(!h.sleep_state().powerdown);
    assert_eq!(step(&mut h, &mut bus), StepOutcome::Sleeping);
    h.set_soft_irq(true);
    assert_eq!(step(&mut h, &mut bus), StepOutcome::Retired);
    h.csr_write_debug(0xbf0, 7);
    assert_eq!(h.sleep_state().mode, SleepMode::Awake);
    assert!(!h.sleep_state().deepsleep);
    assert!(!h.sleep_state().powerdown);
    h.set_pc(0);
    assert_eq!(step(&mut h, &mut bus), StepOutcome::Retired);
    assert!(h.sleep_state().deepsleep);
    assert!(h.sleep_state().powerdown);
}

#[test]
fn context_entry_claim_and_return() {
    let mut h = hart();
    let mut bus = MockBus::new(0, 64);
    bus.load(0, &0x0000_0013u32.to_le_bytes());
    bus.load(4, &0x3020_0073u32.to_le_bytes());
    h.csr_write_debug(0xbe0, 3 << 16);
    h.csr_write_debug(0xbe3, (3 << 16) | (7 << 20));
    h.set_irq(0, true);
    h.csr_write_debug(0x304, 0x800);
    h.csr_write_debug(0x300, 8);
    assert_eq!(
        step(&mut h, &mut bus),
        StepOutcome::Trap {
            mcause: 0x8000_000b
        }
    );
    assert_eq!((h.csr_read_debug(0xbe5).unwrap() >> 16) & 31, 4);
    h.set_irq(1, true);
    assert_eq!(h.csr_read_debug(0x344).unwrap() & 0x800, 0x800);
    assert_eq!(csr(&mut h, 0xbe4, 1), 4); // IRQ 1 is selected above IRQ 0
    assert_eq!((h.csr_read_debug(0xbe5).unwrap() >> 16) & 31, 8);
    h.csr_write_debug(0x304, 0x888);
    let saved = h.csr_read_debug(0xbe5).unwrap();
    write_csr(&mut h, 0xbe5, saved | 2);
    assert_eq!(h.csr_read_debug(0x304).unwrap() & 0x88, 0);
    h.csr_write_debug(0x341, 4);
    h.set_pc(4);
    assert_eq!(step(&mut h, &mut bus), StepOutcome::Retired);
    assert_eq!((h.csr_read_debug(0xbe5).unwrap() >> 16) & 31, 0);
}

#[test]
fn higher_priority_preempts_after_context_save() {
    let mut h = hart();
    let mut bus = MockBus::new(0, 128);
    bus.load(0x20, &0x0000_0013u32.to_le_bytes());
    bus.load(0x24, &0x3020_0073u32.to_le_bytes());
    h.csr_write_debug(0x305, 0x20);
    h.csr_write_debug(0xbe0, 7 << 16);
    h.csr_write_debug(0xbe3, (3 << 16) | (3 << 20) | (7 << 24));
    h.csr_write_debug(0x304, 0x800);
    h.csr_write_debug(0x300, 8);
    h.set_irq(0, true);
    assert_eq!(
        step(&mut h, &mut bus),
        StepOutcome::Trap {
            mcause: 0x8000_000b
        }
    );
    let saved = h.csr_read_debug(0xbe5).unwrap();
    assert_eq!((saved >> 16) & 31, 4);
    write_csr(&mut h, 0xbe5, saved); // software context save/restore sequence
    h.set_pc(0x20);
    h.csr_write_debug(0x300, 8);
    h.set_irq(1, true);
    assert_eq!(step(&mut h, &mut bus), StepOutcome::Retired);
    h.set_irq(2, true);
    assert_eq!(
        step(&mut h, &mut bus),
        StepOutcome::Trap {
            mcause: 0x8000_000b
        }
    );
    assert_eq!((h.csr_read_debug(0xbe5).unwrap() >> 16) & 31, 8);
    h.csr_write_debug(0x341, 0x24);
    h.set_pc(0x24);
    assert_eq!(step(&mut h, &mut bus), StepOutcome::Retired);
    assert_eq!((h.csr_read_debug(0xbe5).unwrap() >> 16) & 31, 4);
}

#[test]
fn msleep_and_tw() {
    let mut h = hart();
    assert!(h.csr_write_debug(0xbf0, !0));
    assert_eq!(h.csr_read_debug(0xbf0), Some(7));
    h.csr_write_debug(0x300, 1 << 21);
    h.set_privilege(mimop_riscv::hazard3::Priv::User);
    let mut bus = MockBus::new(0, 16);
    bus.load(0, &0x0000_2033u32.to_le_bytes());
    assert_eq!(step(&mut h, &mut bus), StepOutcome::Trap { mcause: 2 });
}

#[test]
fn timer_soft_save_restore_and_noirq() {
    let mut h = hart();
    assert_eq!(h.csr_read_debug(0xbe4), Some(1 << 31));
    h.csr_write_debug(0x304, 0x88);
    let prior = csr(&mut h, 0xbe5, 2);
    assert_eq!(prior & 0xc, 0xc);
    assert_eq!(h.csr_read_debug(0x304).unwrap() & 0x88, 0);
    write_csr(&mut h, 0xbe5, prior & !2);
    assert_eq!(h.csr_read_debug(0x304).unwrap() & 0x88, 0x88);
    let old = csr(&mut h, 0xbe4, 1);
    assert_eq!(old, 1 << 31);
    assert_eq!((h.csr_read_debug(0xbe5).unwrap() >> 16) & 31, 16);
}

// CSRRW with rd = x0 performs no CSR read (hazard3_decode.v:396), so only a
// real MEINEXT read consumes the forced IRQ it returns.
#[test]
fn meinext_claim_needs_a_read() {
    let mut h = hart();
    write_csr(&mut h, 0xbe0, 1 << 21);
    write_csr(&mut h, 0xbe2, 1 << 21);
    write_csr(&mut h, 0xbe4, 0);
    assert_eq!(h.csr_read_debug(0xbe2), Some(1 << 21));
    assert_eq!(csr(&mut h, 0xbe4, 0), 5 << 2);
    assert_eq!(h.csr_read_debug(0xbe2), Some(0));
}
