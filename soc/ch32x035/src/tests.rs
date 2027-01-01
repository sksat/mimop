use super::*;
use mimop_riscv::qingke_v4::Bus;
#[test]
fn resets() {
    // RM §§3.4, 8.3, 12.4, 20.3
    let mut b = Fabric::default();
    for (addr, val) in [
        (0x40021000, 0x83),
        (0x40021004, 0x50),
        (0x40021014, 0x21004),
        (0x40021018, 0),
        (0x4002101c, 0),
        (0x40022000, 0),
    ] {
        assert_eq!(b.access(addr, 4, None).unwrap(), val)
    }
    b.access(0x40021018, 4, Some(29)).unwrap();
    b.access(0x4002101c, 4, Some(1)).unwrap();
    for (addr, val) in [
        (0x40010018, 0x45),
        (0x40010004, 0),
        (0x40010c04, 0x44444444),
        (0x4001101c, 0x44444444),
        (0x40000000, 0x2000),
        (0x4000002c, 65535),
        (0x4000000c, 0),
        (0x40000010, 0),
        (0x40000024, 0),
        (0x40000028, 0),
        (0x40000034, 0),
        (0x40000038, 0),
        (0x4000003c, 0),
        (0x40000040, 0),
        (0x40010c00, 0x44444444),
        (0x40010c0c, 0),
        (0x4002100c, 0),
        (0x40021010, 0),
    ] {
        assert_eq!(
            b.access(addr, if addr < 0x40000400 { 2 } else { 4 }, None)
                .unwrap(),
            val
        )
    }
}

#[test]
fn uart_route() {
    // RM §8.3.2.1
    let mut b = Fabric::default();
    b.access(0x40021018, 4, Some(17)).unwrap();
    b.access(0x4002101c, 4, Some(1 << 19)).unwrap();
    b.access(0x40010004, 4, Some(5 << 12)).unwrap();
    assert!(!b.uart4_route().0);
    b.access(0x4001101c, 4, Some(0x444444b4)).unwrap();
    assert_eq!(b.uart4_route(), (true, true));
    b.access(0x40010004, 4, Some(0)).unwrap();
    assert_eq!(b.uart4_route(), (false, false));
    b.access(0x40010004, 4, Some(5 << 12)).unwrap();
    b.access(0x4002101c, 4, Some(0)).unwrap();
    assert_eq!(b.uart4_route(), (false, false));
}

#[test]
fn wrap() {
    // RM §12.4
    let mut t = timer::Timer::default();
    for (a, v) in [
        (0, 4),
        (40, 7),
        (20, 1),
        (52, 32768),
        (56, 12),
        (12, 7),
        (0, 1),
    ] {
        t.access(1, a, Some(v)).unwrap();
    }
    assert_eq!(t.next(), 96);
    t.advance(96, false);
    assert_eq!(t.irqs(), (false, true));
    t.access(1, 16, Some(!4)).unwrap();
    assert_eq!(t.irqs(), (false, false));
    t.advance((32768 - 12) * 8, false);
    assert_eq!(t.irqs(), (false, true));
    t.advance(32768 * 8, false);
    assert_eq!(t.irqs(), (true, true));
}

#[test]
fn strict_and_lenient() {
    let mut s = System::default();
    assert!(
        s.bus
            .access(0x40004c04, 4, None)
            .unwrap_err()
            .contains("USART4")
    );
    s.set_mmio_policy(MmioPolicy::Lenient);
    s.bus.access(0x40004c05, 1, Some(0xaa)).unwrap();
    assert_eq!(s.bus.access(0x40004c04, 4, None).unwrap(), 0xaa00);
    assert_eq!(s.warnings().len(), 1);
    assert!(s.bus.access(0x50000000, 4, None).is_err());
}

#[test]
fn sleep_until_systick() {
    // RM §7.5.5
    let mut s = System::default();
    s.hart.status = 8;
    s.hart.vector = 0x100;
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.hart.pfic.access(0x100, 4, Some(1 << 12)).unwrap();
    s.bus.access(0xe000f010, 4, Some(10)).unwrap();
    s.bus.access(0xe000f000, 4, Some(7)).unwrap();
    s.run_until(59).unwrap();
    assert!(s.hart.sleeping());
    // DS table 3-10. A SysTick interrupt starts the 1 us Sleep wake-up interval.
    s.run_until(84).unwrap();
    assert!(s.hart.sleeping());
    let saved = s.save();
    s.run_until(114).unwrap();
    assert_eq!(s.hart.pc, 0x100);
    let mut restored = System::restore(saved);
    while restored.now < s.now {
        restored.step_one().unwrap();
    }
    assert_eq!(s, restored);
}

#[test]
fn clock_and_gpio_reset() {
    let mut b = Fabric::default();
    for (i, div) in [1, 2, 3, 4, 5, 6, 7, 8, 2, 4, 8, 16, 32, 64, 128, 256]
        .into_iter()
        .enumerate()
    {
        b.access(0x40021004, 4, Some((i as u32) << 4)).unwrap();
        assert_eq!(b.div(), div);
    }
    b.access(0x40021018, 4, Some(8)).unwrap();
    b.access(0x40010c10, 4, Some(4096)).unwrap();
    assert!(b.edges.is_empty());
    b.access(0x40010c04, 4, Some(0x44434444)).unwrap();
    b.access(0x4002100c, 4, Some(8)).unwrap();
    assert_eq!(
        b.edges
            .iter()
            .map(|e| (e.tick, e.state.high))
            .collect::<Vec<_>>(),
        [(0, true), (0, false)]
    );
}

#[test]
fn keyed_reset() {
    // RM §§7.5.2.10, 7.5.2.38
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x0020a023u32.to_le_bytes());
    s.hart.x[1] = 0xe000e048;
    s.hart.x[2] = 0xbeef0080;
    s.step_one().unwrap();
    assert_eq!(s.hart.pc, 0);
    assert_eq!(s.hart.x[1], 0);
    assert_eq!(s.bus.access(0x08000000, 4, None).unwrap(), 0x0020a023);
    s.hart.x[1] = 0xe000e048;
    s.hart.x[2] = 0x80;
    s.step_one().unwrap();
    assert_eq!(s.hart.pc, 4);
}

#[test]
fn signature_and_option_defaults() {
    // RM §§19.2, 20.5 and ch32-data memory/CH32X0
    let mut b = Fabric::default();
    assert_eq!(b.access(0x1ffff7e0, 2, None).unwrap(), 62);
    assert_eq!(b.access(0x1ffff800, 4, None).unwrap(), 0x00ff5aa5);
    assert_eq!(b.access(0x1ffff801, 1, None).unwrap(), 0x5a);
    assert!(b.access(0x1ffff800, 4, Some(0)).is_err());
    assert_eq!(
        b.access(0x1ffff7e8, 4, None).unwrap(),
        u32::from_le_bytes(*b"mimo")
    );
}

#[test]
fn snapshot_inside_handler() {
    let mut s = System::default();
    s.hart.intsyscr = 3;
    s.hart.status = 8;
    s.hart.vector = 4;
    s.bus.flash[4..8].copy_from_slice(&0x30200073u32.to_le_bytes());
    s.hart.pfic.access(0x100, 4, Some(1 << 12)).unwrap();
    s.hart.x[1] = 123;
    s.hart.pfic.pend(12);
    s.step_one().unwrap();
    s.hart.x[1] = 456;
    let mut other = System::restore(s.save());
    s.step_one().unwrap();
    other.run_until(12).unwrap();
    assert_eq!(s.hart.x[1], 123);
    assert_eq!(s, other);
}

#[test]
fn uid_boundary() {
    // RM §19.2
    let mut b = Fabric::default();
    for width in [2, 4] {
        let last = 0x1ffff7f4 - width as u32;
        assert!(b.access(last, width, None).is_ok());
        for addr in last + 1..0x1ffff7f4 {
            assert!(b.access(addr, width, None).unwrap_err().contains("UID"));
        }
    }
}

#[test]
fn hpre_store_changes_next_deadline() {
    // RM §3.4, sw x2, 0(x1)
    let mut s = System::default();
    s.hart.x[1] = 0x40021004;
    s.bus.flash[..4].copy_from_slice(&0x0020a023u32.to_le_bytes());
    s.step_one().unwrap();
    assert_eq!(s.now, 1);
}

#[test]
fn pad_input_and_output() {
    // RM §8.3.1, DS package connections
    let mut s = System::default();
    s.bus.access(0x40021018, 4, Some(20)).unwrap();
    s.now = 42;
    s.drive_pad(PortId::C, 16, Drive::PullUp).unwrap();
    assert_eq!(
        s.bus.access(0x40011008, 4, None).unwrap(),
        (1 << 16) | (1 << 11)
    );
    assert_eq!(s.take_pad_edges()[0].tick, 42);
    s.drive_pad(PortId::C, 16, Drive::PullDown).unwrap();
    assert!(!s.pad(PortId::C, 11).unwrap().high);
    s.bus.access(0x40010800, 4, Some(0x44444448)).unwrap();
    s.bus.access(0x4001080c, 4, Some(1)).unwrap();
    assert!(s.pad(PortId::A, 0).unwrap().high);
    s.drive_pad(PortId::A, 0, Drive::Low).unwrap();
    assert!(!s.pad(PortId::A, 0).unwrap().high);
    s.drive_pad(PortId::A, 0, Drive::Floating).unwrap();
    s.take_pad_edges();
    s.bus.access(0x40010800, 4, Some(0x44444443)).unwrap();
    assert!(s.take_pad_edges()[0].state.output_enabled);
    assert!(s.drive_pad(PortId::A, 24, Drive::High).is_err());
}

#[test]
fn nested_hpe_bytes() {
    // RM §7.5.2.11, V4 §§2–3
    let mut s = System::default();
    s.hart.intsyscr = 3;
    s.hart.status = 8;
    s.hart.vector = 4;
    s.bus.flash[4..8].copy_from_slice(&0x30200073u32.to_le_bytes());
    s.hart
        .pfic
        .access(0x100, 4, Some(1 << 12 | 1 << 14))
        .unwrap();
    s.hart.pfic.access(0x40c, 1, Some(0x80)).unwrap();
    for (id, value) in [(12, 123), (14, 456)] {
        s.hart.x[1] = value;
        s.hart.pfic.pend(id);
        s.step_one().unwrap();
    }
    s.hart.x[1] = 789;
    let mut bytes = s.save_state().unwrap();
    let mut replay = System::from_state(&bytes).unwrap();
    assert_eq!(replay, s);
    for value in [456, 123] {
        replay.step_one().unwrap();
        s.step_one().unwrap();
        assert_eq!(replay.hart.x[1], value);
        assert_eq!(replay, s);
    }
    bytes.pop();
    assert!(System::from_state(&bytes).is_err());
    s.bus.ram.pop();
    assert!(System::from_state(&s.save_state().unwrap()).is_err());
}

#[test]
fn sleeping_skip_matches_boundaries() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.step_one().unwrap();
    let mut other = s.clone();
    for _ in 0..100 {
        other.step_one().unwrap();
    }
    s.run_until(606).unwrap();
    assert_eq!(s, other);
    s.run_until(6_000_000_001).unwrap();
    assert!(s.hart.sleeping());
    assert_eq!(s.next_cpu, 6_000_000_006);
}

#[test]
fn ram_instruction_replacement() {
    let mut s = System::default();
    for i in [1, 2] {
        s.hart.pc = elf::SRAM;
        s.bus.access(elf::SRAM, 4, Some((i << 20) | 0x93)).unwrap();
        s.step_one().unwrap();
        assert_eq!(s.hart.x[1], i);
    }
}

#[test]
fn exti_wakes_and_clears() {
    // RM §§7.4.3, 7.5.1 and 8.3.2
    let mut s = System::default();
    s.hart.status = 8;
    s.hart.vector = 0x100;
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.hart.pfic.access(0x100, 4, Some(1 << 20)).unwrap();
    for (a, v) in [
        (0x40021018, 17),
        (0x40010008, 2 << 6),
        (0x40010400, 8),
        (0x40010408, 8),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    s.step_one().unwrap();
    s.drive_pad(PortId::A, 3, Drive::High).unwrap();
    s.run_until(60).unwrap();
    assert!(s.hart.sleeping());
    s.drive_pad(PortId::C, 3, Drive::High).unwrap();
    s.run_until(114).unwrap();
    assert_eq!(s.hart.pc, 0x100);
    assert_eq!(s.bus.access(0x40010414, 4, None).unwrap(), 8);
    s.bus.access(0x40010414, 4, Some(8)).unwrap();
    assert_eq!(s.bus.access(0x40010414, 4, None).unwrap(), 0);
    s.bus.access(0x40010410, 4, Some(8)).unwrap();
    assert_eq!(s.bus.access(0x40010414, 4, None).unwrap(), 8);
}

#[test]
fn exti_latches_masked_edges() {
    // RM Figure 7-1: INTFR precedes the INTENR gate.
    const APB2PCENR: u32 = 0x4002_1018;
    const INTENR: u32 = 0x4001_0400;
    const RTENR: u32 = 0x4001_0408;
    const INTFR: u32 = 0x4001_0414;
    const LINE: u32 = 1 << 3;
    const NOP: u32 = 0x13;
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&NOP.to_le_bytes());
    s.bus.access(APB2PCENR, 4, Some(5)).unwrap();
    s.bus.access(RTENR, 4, Some(LINE)).unwrap();
    s.drive_pad(PortId::A, 3, Drive::Low).unwrap();
    s.drive_pad(PortId::A, 3, Drive::High).unwrap();
    assert_eq!(s.bus.access(INTFR, 4, None).unwrap(), LINE);
    s.bus.access(INTENR, 4, Some(LINE)).unwrap();
    s.step_one().unwrap();
    const PFIC_IPR1: u32 = 0x20;
    let pending = s.hart.pfic.access(PFIC_IPR1, 4, None).unwrap();
    assert_ne!(pending & (1 << 20), 0);
}

#[test]
fn usart_overrun_and_irq() {
    // RM §§14.3, 14.10.1–4
    let mut s = System::default();
    s.drive_pad(PortId::C, 16, Drive::High).unwrap();
    for (a, v) in [
        (0x40021018, 17),
        (0x4002101c, 1 << 19),
        (0x40010004, 5 << 12),
        (0x4001101c, 0x444444b4),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    let base = 0x40004c00;
    assert_eq!(s.bus.access(base, 2, None).unwrap(), 0xc0);
    s.bus.access(base + 8, 2, Some(32)).unwrap();
    s.bus.access(base + 12, 2, Some(0x2024)).unwrap();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    for frame in [0x55u16, 0x36] {
        for bit in 0..10 {
            let high = (frame << 1 | 1 << 9) & (1 << bit) != 0;
            s.drive_pad(PortId::C, 16, if high { Drive::High } else { Drive::Low })
                .unwrap();
            s.run_until(s.now + 32 * 6).unwrap();
        }
    }
    assert_ne!(s.hart.pfic.access(0x24, 4, None).unwrap() & (1 << 11), 0);
    assert_eq!(s.bus.access(base, 2, None).unwrap() & 0x28, 0x28);
    assert_eq!(s.bus.access(base + 4, 2, None).unwrap(), 0x55);
    assert_eq!(s.bus.access(base, 2, None).unwrap() & 0x28, 0);
}

#[test]
fn usart4_wire_timing_and_disconnect() {
    // RM §§8.3.2.1, 14.2 and 14.10
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    for (a, v) in [
        (0x40021018, 17),
        (0x4002101c, 1 << 19),
        (0x40010004, 5 << 12),
        (0x4001101c, 0x444444b4),
        (0x40004c08, 32),
        (0x40004c0c, 0x2008),
        (0x40004c04, 0),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    s.run_until(320 * 6).unwrap();
    assert!(s.pad(PortId::C, 17).unwrap().high);
    s.step_one().unwrap();
    assert!(!s.pad(PortId::C, 17).unwrap().high);
    for (addr, value) in [
        (0x40010004, 2 << 12),
        (0x4001101c, 0x44444444),
        (0x4002101c, 0),
    ] {
        let mut bad = s.clone();
        bad.bus.access(addr, 4, Some(value)).unwrap();
        assert!(!bad.pad(PortId::C, 17).unwrap().output_enabled);
    }
    s.run_until(640 * 6 + 1).unwrap();
    assert_eq!(s.bus.access(0x40004c00, 4, None).unwrap(), 0xc0);
}

#[test]
fn dma_usart4_channels() {
    // RM §§9.2.3, 9.3 and 14.10.6. USART4 TX is channel 1, RX is channel 8.
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.bus.ram[..2].copy_from_slice(b"AB");
    s.drive_pad(PortId::C, 16, Drive::High).unwrap();
    for (a, v) in [
        (0x40021014, 0x21005),
        (0x40021018, 17),
        (0x4002101c, 1 << 19),
        (0x40010004, 5 << 12),
        (0x4001101c, 0x444444b4),
        (0x40004c08, 32),
        (0x40004c0c, 0x200c),
        (0x40004c14, 0xc0),
        (0x40020010, 0x40004c04),
        (0x40020014, elf::SRAM),
        (0x4002000c, 2),
        (0x40020008, 0x9f),
        (0x4002009c, 0x40004c04),
        (0x400200a0, elf::SRAM + 2),
        (0x40020098, 1),
        (0x40020094, 0x8b),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    s.run_until(6 * 1000).unwrap();
    assert_eq!(s.bus.access(0x4002000c, 4, None).unwrap(), 0);
    assert_eq!(s.bus.access(0x40020000, 4, None).unwrap(), 7);
    assert_ne!(s.hart.pfic.access(0x20, 4, None).unwrap() & (1 << 22), 0);
    let tx: Vec<_> = s
        .pad_edges()
        .iter()
        .filter(|e| e.port == PortId::C && e.pin == 17)
        .map(|e| e.tick)
        .collect();
    assert!(tx.contains(&(6 * 320)) && tx.contains(&(6 * 640)));
    s.bus.access(0x40020004, 4, Some(1)).unwrap();
    for bit in 0..10 {
        s.drive_pad(
            PortId::C,
            16,
            if (0x5a << 1 | 1 << 9) & (1 << bit) != 0 {
                Drive::High
            } else {
                Drive::Low
            },
        )
        .unwrap();
        s.run_until(s.now + 6 * 32).unwrap();
    }
    assert_eq!(s.bus.ram[2], 0x5a);
    assert_ne!(s.hart.pfic.access(0x24, 4, None).unwrap() & (1 << 12), 0);
    assert_eq!(
        s.bus.access(0x40020000, 4, None).unwrap() & 0x3fff_ffff,
        0x3000_0000
    );
}

#[test]
fn dma_priority_gate_and_error() {
    // RM §§9.2.1, 9.2.3. Channel 2 (USART3) wins over channel 1 at higher PL.
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.bus.access(0x40021014, 4, Some(0x21005)).unwrap();
    s.bus.access(0x4002101c, 4, Some(3 << 18)).unwrap();
    for (i, base) in [0x40004c00, 0x40004800].into_iter().enumerate() {
        let ch = 0x40020008 + (i as u32) * 20;
        for (a, v) in [
            (base + 8, 32),
            (base + 12, 0x2008),
            (base + 20, 128),
            (ch + 8, base + 4),
            (ch + 12, if i == 0 { 0x30000000 } else { elf::SRAM }),
            (ch + 4, 1),
            (ch, if i == 0 { 0x19 } else { 0x3013 }),
        ] {
            s.bus.access(a, 4, Some(v)).unwrap();
        }
    }
    s.bus.access(0x40021014, 4, Some(0x21004)).unwrap();
    s.step_one().unwrap();
    s.bus.access(0x40021014, 4, Some(0x21005)).unwrap();
    s.bus.schedule(&mut s.hart.pfic).unwrap();
    assert_eq!(s.bus.access(0x40020000, 4, None).unwrap() & 0x3f, 0x30);
    s.run_until(18).unwrap();
    assert_eq!(s.bus.access(0x40020000, 4, None).unwrap() & 15, 9);
}

#[test]
fn gated_transmitter_resumes_from_snapshot() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    for (a, v) in [
        (0x40021018, 17),
        (0x4002101c, 1 << 19),
        (0x40010004, 5 << 12),
        (0x4001101c, 0x444444b4),
        (0x40004c08, 32),
        (0x40004c0c, 0x2008),
        (0x40004c04, 1),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    s.run_until(330 * 6).unwrap();
    s.bus.access(0x4002101c, 4, Some(0)).unwrap();
    s.bus.schedule(&mut s.hart.pfic).unwrap();
    s.run_until(1000 * 6).unwrap();
    let mut resumed = System::from_state(&s.save_state().unwrap()).unwrap();
    assert_eq!(s, resumed);
    resumed.bus.access(0x4002101c, 4, Some(1 << 19)).unwrap();
    resumed.bus.schedule(&mut resumed.hart.pfic).unwrap();
    assert!(!resumed.pad(PortId::C, 17).unwrap().high);
    resumed.run_until(1022 * 6 + 1).unwrap();
    assert!(resumed.pad(PortId::C, 17).unwrap().high);
}

#[test]
fn invalid_entry_and_deadline() {
    let mut s = System {
        entry: 0x40000000,
        ..Default::default()
    };
    assert!(System::from_state(&s.save_state().unwrap()).is_err());
    s.entry = 0;
    s.bus.due = 99;
    assert!(System::from_state(&s.save_state().unwrap()).is_err());
}

#[test]
fn timer_profiles() {
    let mut b = Fabric::default();
    for (i, base) in [0x40012c00, 0x40000000, 0x40000400].into_iter().enumerate() {
        assert!(b.access(base, 2, None).is_err());
        let (gate, bit) = [(24, 2048), (28, 1), (28, 2)][i];
        b.access(0x40021000 + gate, 4, Some(bit)).unwrap();
        assert_eq!(b.access(base + 0x2c, 2, None).unwrap(), 65535);
        assert_eq!(b.access(base + 0x40, 4, None).is_ok(), i != 2);
        b.access(base + 0x2c, 2, Some(9)).unwrap();
        b.access(base, 2, Some(1)).unwrap();
        b.cycles += 10;
        assert_eq!(b.access(base + 16, 2, None).unwrap() & 1, 1);
        b.access(0x40021000 + gate - 12, 4, Some(bit)).unwrap();
        assert!(b.access(base, 2, None).is_err());
    }
}

#[test]
fn capture_on_pa6() {
    let mut s = System::default();
    for (a, n, v) in [
        (0x4002101c, 4, 2),
        (0x40000418, 2, 1),
        (0x4000040c, 2, 2),
        (0x40000420, 2, 1),
        (0x40000400, 2, 1),
    ] {
        s.bus.access(a, n, Some(v)).unwrap();
    }
    s.bus.cycles = 33;
    s.drive_pad(PortId::A, 6, Drive::High).unwrap();
    assert_ne!(s.hart.pfic.access(0x24, 4, None).unwrap() & (1 << 22), 0);
    assert_eq!(s.bus.access(0x40000434, 4, None).unwrap(), 33);
}

#[test]
fn spi_dma_loopback() {
    let mut s = System::default();
    s.spi1()
        .attach(mimop::components::spi_target::SpiComponent::Loopback, None);
    let b = &mut s.bus;
    b.ram[0] = 0x5a;
    for (a, v) in [
        (0x40021014, 1),
        (0x40021018, 4096),
        (0x40013000, 0x344),
        (0x40013004, 3),
    ] {
        b.access(a, 4, Some(v)).unwrap();
    }
    for (base, cfg, dst) in [(0x4002001c, 1, 1), (0x40020030, 17, 0)] {
        for (off, v) in [(4, 1), (8, 0x4001300c), (12, 0x20000000 + dst), (0, cfg)] {
            b.access(base + off, 4, Some(v)).unwrap();
        }
    }
    b.schedule(&mut s.hart.pfic).unwrap();
    assert_eq!(b.due, 16);
    b.cycles = 16;
    b.peripheral_events().unwrap();
    b.schedule(&mut s.hart.pfic).unwrap();
    assert_eq!(b.ram[1], 0x5a);
}

#[test]
fn battery_divider() {
    let mut s = System::g8u6();
    s.set_adc_mv(10, 4000).unwrap();
    for (high, expected) in [(false, 0), (true, 2482)] {
        s.drive_pad(PortId::B, 9, if high { Drive::High } else { Drive::Low })
            .unwrap();
        for (a, v) in [(0x40021018, 512), (0x40012434, 10), (0x40012408, 0x5e0001)] {
            s.bus.access(a, 4, Some(v)).unwrap();
        }
        s.bus.schedule(&mut s.hart.pfic).unwrap();
        assert_eq!(s.bus.due, s.bus.cycles + 68);
        s.bus.cycles = s.bus.due;
        s.bus.peripheral_events().unwrap();
        assert_eq!(s.bus.access(0x4001244c, 4, None).unwrap(), expected);
    }
}

#[test]
fn watchdog_window() {
    let mut b = Fabric::default();
    for (a, v) in [(0x4002101c, 2048), (0x40002c04, 0x250), (0x40002c00, 0xc1)] {
        b.access(a, 4, Some(v)).unwrap();
    }
    b.cycles = 4096;
    assert!(!b.watchdog_event());
    assert_eq!(b.access(0x40002c08, 2, None).unwrap(), 1);
    b.cycles += 4096;
    assert!(b.watchdog_event());
}

#[test]
fn nine_bit_receive_and_restore() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    for (a, v) in [
        (0x40021018, 17),
        (0x4002101c, 1 << 19),
        (0x40010004, 5 << 12),
        (0x4001101c, 0x444444b4),
        (0x40004c08, 32),
        (0x40004c10, 8192),
        (0x40004c0c, 0x300c),
        (0x40004c04, 0x1a5),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    s.drive_pad(PortId::C, 16, Drive::High).unwrap();
    for bit in 0..=10 {
        s.run_until(192 * (bit + 1)).unwrap();
        s.drive_pad(
            PortId::C,
            16,
            if (0x1a5 << 1 | 1 << 10) & (1 << bit) != 0 {
                Drive::High
            } else {
                Drive::Low
            },
        )
        .unwrap();
    }
    s.run_until(3000).unwrap();
    let mut replay = System::from_state(&s.save_state().unwrap()).unwrap();
    s.run_until(5004).unwrap();
    while replay.now < 5004 {
        replay.step_one().unwrap();
    }
    assert_eq!(s, replay);
    assert_eq!(s.bus.access(0x40004c04, 2, None).unwrap(), 0x1a5);
}

#[test]
fn i2c_dma_write() {
    use mimop::components::i2c_target::I2cComponent;
    let mut s = System::default();
    s.i2c1().attach(I2cComponent::register_file(0x50));
    let b = &mut s.bus;
    b.ram[..2].copy_from_slice(&[3, 42]);
    for (a, v) in [
        (0x40021014, 1),
        (0x4002101c, 1 << 21),
        (0x4000541c, 8),
        (0x40005404, 0x808),
        (0x40020070, 2),
        (0x40020074, 0x40005410),
        (0x40020078, 0x20000000),
        (0x4002006c, 0x91),
    ] {
        b.access(a, 4, Some(v)).unwrap();
    }
    b.access(0x40005400, 4, Some(0x101)).unwrap();
    for tick in [16, 160, 304, 448] {
        b.cycles = tick;
        b.peripheral_events().unwrap();
        if tick == 16 {
            b.access(0x40005410, 4, Some(0xa0)).unwrap();
        }
        if tick == 160 {
            b.access(0x40005414, 4, None).unwrap();
            b.access(0x40005418, 4, None).unwrap();
        }
        b.schedule(&mut s.hart.pfic).unwrap();
    }
    assert_eq!(b.access(0x40020070, 4, None).unwrap(), 0);
    let I2cComponent::RegisterFile { regs, .. } = &b.buses.i2c.port.components()[0] else {
        panic!()
    };
    assert_eq!(regs[3], 42);
}

#[test]
fn gated_spi_and_adc_resume_at_saved_boundaries() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.set_adc_mv(0, 3300).unwrap();
    for (a, v) in [
        (0x40021018, 4608),
        (0x40012408, 0x5e0001),
        (0x40013000, 0x344),
        (0x4001300c, 42),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    s.run_until(30).unwrap();
    s.bus.now = s.now;
    s.bus.access(0x40021018, 4, Some(0)).unwrap();
    s.bus.schedule(&mut s.hart.pfic).unwrap();
    assert_eq!(s.bus.due, u64::MAX);
    s.run_until(600).unwrap();
    let mut copy = System::from_state(&s.save_state().unwrap()).unwrap();
    for sys in [&mut s, &mut copy] {
        sys.bus.now = sys.now;
        sys.bus.access(0x40021018, 4, Some(4608)).unwrap();
        sys.bus.schedule(&mut sys.hart.pfic).unwrap();
    }
    for end in [666, 672, 978, 984] {
        s.run_until(end).unwrap();
        while copy.now < end {
            copy.step_one().unwrap();
        }
        assert_eq!(s, copy);
    }
    assert_eq!(s.spi_frames(), 1);
    assert_eq!(s.bus.access(0x4001244c, 4, None).unwrap(), 4095);
}

#[test]
fn adc_dma_halfword() {
    let mut s = System::default();
    s.set_adc_mv(0, 1650).unwrap();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    for (a, v) in [
        (0x40021014, 1),
        (0x40021018, 512),
        (0x4002000c, 1),
        (0x40020010, 0x4001244c),
        (0x40020014, 0x20000000),
        (0x40020008, 0x501),
        (0x40012408, 0x5e0101),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    s.run_until(420).unwrap();
    assert_eq!(s.peek(0x20000000, 2), Some(2048));
    assert_eq!(s.bus.access(0x40012400, 4, None).unwrap() & 2, 0);
}

#[test]
fn i2c_dma_last_stops_receiving() {
    use mimop::components::i2c_target::I2cComponent;
    let mut s = System::default();
    let mut target = I2cComponent::register_file(0x50);
    if let I2cComponent::RegisterFile { regs, .. } = &mut target {
        regs[0] = 0xab;
    }
    s.i2c1().attach(target);
    let b = &mut s.bus;
    for (a, v) in [
        (0x40021014, 1),
        (0x4002101c, 1 << 21),
        (0x4000541c, 8),
        (0x40005404, 0x1808),
        (0x40020084, 1),
        (0x40020088, 0x40005410),
        (0x4002008c, 0x20000000),
        (0x40020080, 1),
        (0x40005400, 0x501),
    ] {
        b.access(a, 4, Some(v)).unwrap();
    }
    for tick in [16, 160, 304] {
        b.cycles = tick;
        b.peripheral_events().unwrap();
        if tick == 16 {
            b.access(0x40005410, 4, Some(0xa1)).unwrap();
        }
        if tick == 160 {
            b.access(0x40005414, 4, None).unwrap();
            b.access(0x40005418, 4, None).unwrap();
        }
        b.schedule(&mut s.hart.pfic).unwrap();
    }
    assert_eq!(b.ram[0], 0xab);
    assert_eq!(b.due, u64::MAX);
}

#[test]
fn stopped_pwm_output_mode() {
    let mut timer = timer::Timer::default();
    for (a, v) in [(24, 0x60), (32, 1), (52, 8), (68, 0x8000), (0, 0x2001)] {
        timer.access(0, a, Some(v)).unwrap();
    }
    assert_eq!(timer.output(0, true), Some(true));
    timer.access(0, 0, Some(0x2000)).unwrap();
    assert_eq!(timer.output(0, true), None);
    timer.access(0, 0, Some(0)).unwrap();
    assert_eq!(timer.output(0, true), Some(true));
}

// CH32X035 RM §§12.2.3, 12.4.1, 12.4.13, 13.4.1.
#[test]
fn timer_direction_and_update() {
    for cms in [0x20, 0x40, 0x60] {
        let mut t = timer::Timer::default();
        for (a, v) in [
            (44, 4),
            (52, 2),
            (48, 1),
            (0, cms | 4),
            (20, 1),
            (0, cms | 9),
        ] {
            t.access(0, a, Some(v)).unwrap();
        }
        t.advance(4, false);
        assert_eq!(t.access(0, 36, None).unwrap(), 4);
        assert_eq!(t.access(0, 0, None).unwrap(), cms | 25);
        assert_eq!(
            t.access(0, 16, None).unwrap() & 3,
            if cms == 32 { 0 } else { 2 }
        );
        t.access(0, 16, Some(0)).unwrap();
        t.advance(20, false);
        assert_eq!(t.access(0, 36, None).unwrap(), 0);
        assert_eq!(t.access(0, 0, None).unwrap(), cms | 8);
        assert_eq!(
            t.access(0, 16, None).unwrap() & 3,
            if cms == 64 { 1 } else { 3 }
        );
    }
    let mut t = timer::Timer::general();
    assert!(t.access(2, 0, Some(16)).is_err());
    assert!(t.access(2, 48, Some(1)).is_err());
    t.access(2, 44, Some(0)).unwrap();
    t.access(2, 0, Some(9)).unwrap();
    assert_eq!(t.next(), u64::MAX);
    t.access(2, 44, Some(2)).unwrap();
    t.advance(3, true);
    assert_eq!(t.access(2, 0, None).unwrap(), 8);
}

// CH32X035 RM §§12.2.3, 12.4.1, 12.4.13.
#[test]
fn timer_replay() {
    let mut seed = 491u32;
    for mode in [16, 32, 64, 96] {
        let mut s = System::default();
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        s.bus.access(0x40021018, 4, Some(2048)).unwrap();
        for (a, v) in [
            (44, 17),
            (40, 2),
            (48, 3),
            (0, mode),
            (20, 1),
            (0, mode | 1),
        ] {
            s.bus.access(0x40012c00 + a, 2, Some(v)).unwrap();
        }
        s.run_until(79).unwrap();
        let mut replay = System::from_state(&s.save_state().unwrap()).unwrap();
        for _ in 0..50 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            for _ in 0..1 + seed % 127 {
                s.step_one().unwrap();
            }
            replay.run_until(s.now).unwrap();
            assert_eq!(replay, s);
        }
    }
}

// CH32X035 RM table 12-1, §§12.4.3, 13.4.2.
#[test]
fn encoder_edges_and_slave_clock() {
    for (sms, steps) in [(1, 2), (2, 2), (3, 4), (0x57, 1), (0x47, 2)] {
        let mut s = System::default();
        s.bus.access(0x40021018, 4, Some(2048)).unwrap();
        for (a, v) in [(24, 0x101), (8, sms), (0, 1)] {
            s.bus.access(0x40012c00 + a, 2, Some(v)).unwrap();
        }
        s.bus.cycles = 20;
        for (pin, d) in [
            (9, Drive::High),
            (10, Drive::High),
            (9, Drive::Low),
            (10, Drive::Low),
        ] {
            s.drive_pad(PortId::B, pin, d).unwrap();
        }
        assert_eq!(s.bus.access(0x40012c24, 2, None).unwrap(), steps);
        if sms < 4 {
            for (pin, d) in [
                (10, Drive::High),
                (9, Drive::High),
                (10, Drive::Low),
                (9, Drive::Low),
            ] {
                s.drive_pad(PortId::B, pin, d).unwrap();
            }
            assert_eq!(s.bus.access(0x40012c24, 2, None).unwrap(), 0);
            assert_ne!(s.bus.access(0x40012c00, 2, None).unwrap() & 16, 0);
        }
    }
}

// CH32X035 RM §§12.4.3, 13.4.2 and AFIO_PCFR1.
#[test]
fn external_prescaler_and_slave_modes() {
    let mut s = System::default();
    s.bus.access(0x4002101c, 4, Some(3)).unwrap();
    s.bus.access(0x40000008, 2, Some(0x5000)).unwrap();
    s.bus.access(0x40000000, 2, Some(1)).unwrap();
    for i in 1..=4 {
        s.bus.cycles += 10;
        s.drive_pad(PortId::A, 19, Drive::High).unwrap();
        s.drive_pad(PortId::A, 19, Drive::Low).unwrap();
        assert_eq!(s.bus.access(0x40000024, 2, None).unwrap(), i / 2);
    }
    for (sms, cen, expected) in [(4, 1, 16), (5, 1, 9), (6, 0, 16)] {
        s.bus.access(0x40000408, 2, Some(0x50 | sms)).unwrap();
        s.bus.access(0x40000400, 2, Some(cen)).unwrap();
        s.bus.access(0x40000424, 2, Some(0)).unwrap();
        s.bus.cycles += 5;
        s.drive_pad(PortId::A, 6, Drive::High).unwrap();
        s.bus.cycles += 9;
        s.drive_pad(PortId::A, 6, Drive::Low).unwrap();
        s.bus.cycles += 7;
        assert_eq!(s.bus.access(0x40000424, 2, None).unwrap(), expected);
    }
}

// CH32X035 RM §§12.4.3, 12.4.7, 13.4.6.
#[test]
fn stable_samples_required_for_capture() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.bus.access(0x4002101c, 4, Some(2)).unwrap();
    for (a, v) in [(24, 0x21), (32, 1), (0, 1)] {
        s.bus.access(0x40000400 + a, 2, Some(v)).unwrap();
    }
    s.drive_pad(PortId::A, 6, Drive::High).unwrap();
    for _ in 0..3 {
        s.step_one().unwrap();
    }
    s.drive_pad(PortId::A, 6, Drive::Low).unwrap();
    s.step_one().unwrap();
    assert_eq!(s.bus.access(0x40000410, 2, None).unwrap() & 2, 0);
    s.drive_pad(PortId::A, 6, Drive::High).unwrap();
    for _ in 0..2 {
        s.step_one().unwrap();
    }
    s.drive_pad(PortId::A, 6, Drive::High).unwrap();
    let mut replay = System::from_state(&s.save_state().unwrap()).unwrap();
    for _ in 0..16 {
        s.step_one().unwrap();
    }
    replay.run_until(s.now).unwrap();
    assert_eq!(s, replay);
    assert_eq!(s.bus.access(0x40000434, 2, None).unwrap(), 8);
}

// CH32X035 RM §§12.4.1, 12.4.3. Six samples at fDTS/2 with CKD=4.
#[test]
fn divided_etr_filter() {
    let mut s = System::default();
    s.bus.access(0x4002101c, 4, Some(1)).unwrap();
    s.bus.access(0x40000008, 2, Some(0x4400)).unwrap();
    s.bus.access(0x40000000, 2, Some(0x201)).unwrap();
    s.drive_pad(PortId::A, 19, Drive::High).unwrap();
    s.bus.cycles = 47;
    assert_eq!(s.bus.access(0x40000024, 2, None).unwrap(), 0);
    s.bus.cycles = 48;
    assert_eq!(s.bus.access(0x40000024, 2, None).unwrap(), 1);
}

// CH32X035 RM §§12.3.7–8, 12.4.9, 12.4.18.
#[test]
fn complementary_dead_time_and_break() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    for (a, v) in [
        (0x40021018, 2056),
        (0x40010c00, 0x4b444444),
        (0x40010c04, 0x444444b4),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    for (a, v) in [
        (44, 15),
        (52, 8),
        (24, 0x60),
        (32, 5),
        (12, 128),
        (68, 0xf303),
        (0, 1),
    ] {
        s.bus.access(0x40012c00 + a, 2, Some(v)).unwrap();
    }
    let pins = |s: &System| [9, 6].map(|p| s.pad(PortId::B, p).unwrap().high);
    for _ in 0..9 {
        s.step_one().unwrap();
    }
    assert_eq!(pins(&s), [false, false]);
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    for _ in 0..3 {
        s.step_one().unwrap();
    }
    r.run_until(s.now).unwrap();
    assert_eq!(s, r);
    assert_eq!(pins(&s), [false, true]);
    s.drive_pad(PortId::B, 5, Drive::High).unwrap();
    assert_eq!(s.bus.access(0x40012c44, 2, None).unwrap(), 0x7303);
    assert_ne!(s.bus.access(0x40012c10, 2, None).unwrap() & 128, 0);
    assert_ne!(s.hart.pfic.access(0x24, 4, None).unwrap() & 4, 0);
    s.drive_pad(PortId::B, 5, Drive::Low).unwrap();
    s.bus.access(0x40012c44, 2, Some(0)).unwrap();
    s.bus.access(0x40012c18, 2, Some(0x70)).unwrap();
    assert_eq!(s.bus.access(0x40012c18, 2, None).unwrap(), 0x60);
    for _ in 0..9 {
        s.step_one().unwrap();
    }
    assert_eq!(pins(&s), [true, false]);
    assert_eq!(s.bus.access(0x40012c44, 2, None).unwrap(), 0xf303);
}

// CH32X035 RM §§9.2.3, 12.4.4. UIF stays high across both requests.
#[test]
fn timer_update_dma_replay() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.bus.ram[..4].copy_from_slice(&[11, 0, 23, 0]);
    for (a, v) in [
        (0x40021014, 1),
        (0x40021018, 2048),
        (0x4002005c, 2),
        (0x40020060, 0x40012c34),
        (0x40020064, elf::SRAM),
        (0x40020058, 0x591),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    for (a, v) in [(44, 7), (12, 256), (0, 1)] {
        s.bus.access(0x40012c00 + a, 2, Some(v)).unwrap();
    }
    for _ in 0..10 {
        s.step_one().unwrap();
    }
    assert_eq!(s.bus.access(0x40012c34, 2, None).unwrap(), 11);
    s.bus.schedule(&mut s.hart.pfic).unwrap();
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    for _ in 0..15 {
        s.step_one().unwrap();
    }
    r.run_until(s.now).unwrap();
    assert_eq!(r, s);
    assert_eq!(s.bus.access(0x40012c34, 2, None).unwrap(), 23);
    assert_ne!(s.bus.access(0x40020000, 4, None).unwrap() & 0x20000, 0);
}

// CH32X035 RM §§9.2.1–2, table 9-1 and §9.3.3.
#[test]
fn dma_memory_widths_and_replay() {
    for src in 0..3 {
        for dst in 0..3 {
            let mut s = System::default();
            s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
            for (i, b) in s.bus.ram[..64].iter_mut().enumerate() {
                *b = (i + 1) as u8;
            }
            for (a, v) in [
                (0x40021014, 1),
                (0x4002000c, 16),
                (0x40020010, elf::SRAM),
                (0x40020014, elf::SRAM + 64),
                (0x40020008, 0x40c1 | src << 8 | dst << 10),
            ] {
                s.bus.access(a, 4, Some(v)).unwrap();
            }
            for _ in 0..4 {
                s.step_one().unwrap();
            }
            let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
            let mut seed = 451u32;
            for _ in 0..10 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                for _ in 0..1 + seed % 4 {
                    s.step_one().unwrap();
                }
                r.run_until(s.now).unwrap();
                assert_eq!(s, r);
            }
            for n in 0..16 {
                for j in 0..1 << dst {
                    let value = if j < 1 << src { 1 + (n << src) + j } else { 0 };
                    assert_eq!(s.bus.ram[64 + (n << dst) + j], value as u8);
                }
            }
        }
    }
}

// CH32X035 RM §9.2.1. PL wins first, then lower channel number.
#[test]
fn memory_dma_arbitration() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.bus.access(0x40021014, 4, Some(1)).unwrap();
    for (i, pl) in [(0, 0), (1, 3), (2, 3)] {
        let base = 0x40020008 + 20 * i;
        for (a, v) in [
            (4, 1),
            (8, elf::SRAM + 4 * i),
            (12, 0),
            (0, 0x4a11 | pl << 12),
        ] {
            s.bus.access(base + a, 4, Some(v)).unwrap();
        }
    }
    for i in [1, 2, 0] {
        s.step_one().unwrap();
        assert_eq!(s.peek(elf::SRAM + 4 * i, 4), Some(0x10500073));
    }
}

// CH32X035 RM §§10.2.2–5, 10.3.9–13. Injected ranks are right justified in ISQR.
#[test]
fn adc_preemption_and_watchdog() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.set_adc_mv(1, 3300).unwrap();
    s.set_adc_mv(2, 1650).unwrap();
    s.bus.access(0x40021018, 4, Some(512)).unwrap();
    for (a, v) in [
        (4, 0x800341),
        (36, 3000),
        (44, 1 << 20),
        (52, 1 | 2 << 5),
        (56, 1 << 20 | 2 << 15),
        (20, 5),
        (8, 0x5ef001),
    ] {
        s.bus.access(0x40012400 + a, 4, Some(v)).unwrap();
    }
    for _ in 0..30 {
        s.step_one().unwrap();
    }
    s.bus.access(0x40012408, 4, Some(0x3ef001)).unwrap();
    s.step_one().unwrap();
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 231u32;
    for _ in 0..50 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..1 + seed % 20 {
            s.step_one().unwrap();
        }
        r.run_until(s.now).unwrap();
        assert_eq!(s, r);
    }
    for (a, v) in [(0, 31), (60, 65531), (64, 2048), (76, 2048)] {
        assert_eq!(s.bus.access(0x40012400 + a, 4, None).unwrap(), v);
    }
    assert_ne!(s.hart.pfic.access(0x20, 4, None).unwrap() & 1 << 29, 0);
}

// CH32X035 RM §§10.2.3–4 and table 10-1.
#[test]
fn adc_discontinuous_timer_scan() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.set_adc_mv(1, 3300).unwrap();
    s.bus.access(0x40021018, 4, Some(2560)).unwrap();
    for (a, v) in [(4, 0x900), (44, 1 << 20), (52, 1 << 5), (8, 0x120001)] {
        s.bus.access(0x40012400 + a, 4, Some(v)).unwrap();
    }
    for (a, v) in [(44, 99), (52, 5), (0, 1)] {
        s.bus.access(0x40012c00 + a, 2, Some(v)).unwrap();
    }
    for expected in [0, 4095, 0, 4095] {
        for _ in 0..100 {
            s.step_one().unwrap();
        }
        assert_eq!(s.bus.access(0x4001244c, 4, None).unwrap(), expected);
    }
}

// CH32X035 RM tables 10-1–2 and §10.2.4. EXTI sends events without interrupts.
#[test]
fn adc_exti_edges() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.set_adc_mv(1, 3300).unwrap();
    for (a, v) in [
        (0x40021018, 512),
        (0x40010404, 0x8800),
        (0x40010408, 0x8800),
        (0x40012434, 1),
        (0x40012438, 1 << 15),
        (0x40012408, 0x1ce001),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    for (pin, offset) in [(11, 76), (15, 60)] {
        s.drive_pad(PortId::A, pin, Drive::High).unwrap();
        for _ in 0..70 {
            s.step_one().unwrap();
        }
        assert_eq!(s.bus.access(0x40012400 + offset, 4, None).unwrap(), 4095);
    }
}

// CH32X035 RM §§16.2.7, 16.3.1–3.
#[test]
fn spi_nss_and_mode_fault() {
    let mut s = System::default();
    for (a, v) in [
        (0x40021018, 4100),
        (0x40010800, 0x444b4444),
        (0x40013004, 4),
        (0x40013000, 68),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    let nss = s.pad(PortId::A, 4).unwrap();
    assert!(nss.output_enabled && !nss.high);
    s.bus.access(0x40013000, 2, Some(4)).unwrap();
    s.bus.access(0x40010800, 4, Some(0x44444444)).unwrap();
    s.bus.access(0x40013004, 2, Some(0)).unwrap();
    s.drive_pad(PortId::A, 4, Drive::High).unwrap();
    s.bus.access(0x40013000, 2, Some(68)).unwrap();
    s.drive_pad(PortId::A, 4, Drive::Low).unwrap();
    assert_ne!(s.bus.access(0x40013008, 2, None).unwrap() & 32, 0);
    assert_eq!(s.bus.access(0x40013000, 2, None).unwrap() & 68, 0);
    s.bus.access(0x40013000, 2, Some(0)).unwrap();
    assert_eq!(s.bus.access(0x40013008, 2, None).unwrap() & 32, 0);
}

// CH32X035 RM §§15.3, 15.8. Address 0x234 uses F4 34 on the wire.
#[test]
fn i2c_master_ten_and_pec() {
    use mimop::components::i2c_target::I2cComponent;
    let mut s = System::default();
    s.i2c1().attach(I2cComponent::register_file(0x7a));
    let b = &mut s.bus;
    for (a, v) in [(0x4002101c, 1 << 21), (0x4000541c, 8), (0x40005400, 0x121)] {
        b.access(a, 4, Some(v)).unwrap();
    }
    for (tick, status, byte) in [(16, 1, 0xf4), (160, 8, 0x34), (304, 2, 0x12)] {
        b.cycles = tick;
        b.peripheral_events().unwrap();
        assert_eq!(b.access(0x40005414, 4, None).unwrap(), status);
        b.access(0x40005418, 4, None).unwrap();
        b.access(0x40005410, 4, Some(byte)).unwrap();
    }
    b.access(0x40005400, 4, Some(0x1021)).unwrap();
    for tick in [448, 592] {
        b.cycles = tick;
        b.peripheral_events().unwrap();
    }
    let I2cComponent::RegisterFile { regs, .. } = &b.buses.i2c.port.components()[0] else {
        panic!()
    };
    assert_eq!(&regs[0x34..0x36], &[0x12, 20]);
}

// CH32X035 RM §§15.4, 15.8, 15.9.3.
#[test]
fn i2c_slave_ten_and_pec() {
    use mimop::board_io::I2cTransfer;
    for (pos, pec) in [(false, 20), (false, 21), (true, 20), (true, 21)] {
        let mut s = System::default();
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        for (a, v) in [
            (0x4002101c, 1 << 21),
            (0x40005408, 0x8234),
            (0x40005400, 0x421),
        ] {
            s.bus.access(a, 4, Some(v)).unwrap();
        }
        s.bus
            .host_i2c(I2cTransfer {
                bus: 1,
                address: 0x7a,
                write: vec![0x34, 0x12, pec],
                read: 0,
                restart: false,
                hz: 1000000,
            })
            .unwrap();
        s.run_until(950).unwrap();
        assert_eq!(s.bus.access(0x40005414, 4, None).unwrap(), 2);
        s.bus.access(0x40005418, 4, None).unwrap();
        if pos {
            s.bus.access(0x40005400, 4, Some(0x1c21)).unwrap();
        }
        s.run_until(1450).unwrap();
        assert_eq!(s.bus.access(0x40005410, 4, None).unwrap(), 0x12);
        if !pos {
            s.bus.access(0x40005400, 4, Some(0x1421)).unwrap();
        }
        s.run_until(2100).unwrap();
        assert_eq!(
            s.bus.i2c_result().unwrap().acks,
            [true, true, true, pec == 20]
        );
        assert_eq!(
            s.bus.access(0x40005414, 4, None).unwrap() & 4096 != 0,
            pec != 20
        );
    }
}

// CH32X035 RM §§14.4, 14.10.5 and AFIO_PCFR1.
#[test]
fn usart_clock_and_half_stops() {
    for (ctl2, pulses, ticks) in [(0x1800, 8, 152), (0x3f00, 7, 168)] {
        let mut s = System::default();
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        s.drive_pad(PortId::B, 11, Drive::High).unwrap();
        for (a, v) in [
            (0x40021018, 0x4009),
            (0x40010c04, 0x44444bb4),
            (0x40013808, 16),
            (0x40013810, ctl2),
            (0x4001380c, 0x200c),
            (0x40013804, 0x33),
        ] {
            s.bus.access(a, 4, Some(v)).unwrap();
        }
        for _ in 0..ticks + 20 {
            s.step_one().unwrap();
        }
        let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
        let mut seed = 210u32;
        let mut remaining = ticks - 20;
        while remaining != 0 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = remaining.min(1 + seed % 30);
            for _ in 0..n {
                s.step_one().unwrap();
            }
            remaining -= n;
            r.run_until(s.now).unwrap();
            assert_eq!(s, r);
        }
        assert_eq!(s.bus.access(0x40013800, 2, None).unwrap() & 64, 0);
        s.step_one().unwrap();
        assert_ne!(s.bus.access(0x40013800, 2, None).unwrap() & 64, 0);
        assert_eq!(s.bus.access(0x40013804, 2, None).unwrap(), 255);
        assert_eq!(
            s.pad_edges()
                .iter()
                .filter(|e| e.port == PortId::B && e.pin == 9 && e.state.output_enabled)
                .count(),
            1 + 2 * pulses
        );
    }
}

// CH32X035 RM §§14.2, 14.10.1, 14.10.4–6.
#[test]
fn usart_flow_and_break() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.drive_pad(PortId::C, 16, Drive::High).unwrap();
    s.drive_pad(PortId::B, 11, Drive::High).unwrap();
    for (a, v) in [
        (0x40021018, 0x4019),
        (0x40010c04, 0x44444b44),
        (0x4001101c, 0x444444b4),
        (0x40013808, 16),
        (0x40013810, 0x4040),
        (0x40013814, 0x700),
        (0x4001380c, 0x200c),
        (0x40013804, 0x33),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    for _ in 0..200 {
        s.step_one().unwrap();
    }
    assert_eq!(s.bus.access(0x40013800, 2, None).unwrap() & 128, 0);
    s.drive_pad(PortId::C, 16, Drive::Low).unwrap();
    assert_eq!(s.bus.access(0x40013800, 2, None).unwrap() & 640, 640);
    s.drive_pad(PortId::B, 11, Drive::Low).unwrap();
    for _ in 0..164 {
        s.step_one().unwrap();
    }
    assert_ne!(s.bus.access(0x40013800, 2, None).unwrap() & 256, 0);
    assert!(s.pad(PortId::C, 17).unwrap().high);
    s.bus.access(0x40013804, 2, None).unwrap();
    assert!(!s.pad(PortId::C, 17).unwrap().high);
}

// RM §§20.3.7–8, 20.4.3, 20.5.2–3 and DS table 3-11.
#[test]
fn option_reload_and_sector_protection() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.bus.flash[2048..4096].fill(0);
    const F: u32 = 0x40022000;
    const O: u32 = 0x1ffff800;
    let write = |s: &mut System, a, v| {
        s.bus.access(a, 4, Some(v)).unwrap();
    };
    let unlock = |s: &mut System, k| {
        for v in [0x45670123, 0xcdef89ab] {
            write(s, F + k, v)
        }
    };
    unlock(&mut s, 4);
    write(&mut s, F + 20, 2048);
    write(&mut s, F + 16, 0x8042);
    s.run_until(129000).unwrap();
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 777u32;
    while s.now < 130000 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..1 + seed % 97 {
            s.step_one().unwrap();
        }
        r.run_until(s.now).unwrap();
        assert_eq!(s, r);
    }
    assert_eq!(&s.bus.flash[2048..3072], &[255; 1024]);
    assert_eq!(s.bus.flash[3072], 0);
    unlock(&mut s, 36);
    unlock(&mut s, 8);
    write(&mut s, F + 16, 0x260);
    s.run_until(260000).unwrap();
    assert_eq!(s.bus.access(O, 4, None).unwrap(), u32::MAX);
    let mut erased = s.clone();
    erased.bus.reset().unwrap();
    assert_eq!(erased.bus.access(F + 28, 4, None).unwrap() & 2, 2);
    assert_eq!(erased.peek(0, 1), None);
    assert_eq!(erased.bus.flash, s.bus.flash);
    write(&mut s, F + 16, 0x90200);
    for (i, v) in [0x01fe5aa5, 0xcb34ed12, 0xff02fd, 0xff00ff]
        .into_iter()
        .enumerate()
    {
        write(&mut s, O + 4 * i as u32, v);
        write(&mut s, F + 16, 0x50200);
    }
    write(&mut s, F + 20, O);
    write(&mut s, F + 16, 0x10240);
    s.run_until(340000).unwrap();
    assert_eq!(s.bus.access(F + 32, 4, None).unwrap(), u32::MAX);
    s.bus.reset().unwrap();
    assert_eq!(s.bus.access(F + 32, 4, None).unwrap(), !2);
    // RM §5.2. The hardware watchdog is running immediately after reset.
    assert_eq!(s.bus.due, (4096u64 * 4096).div_ceil(s.bus.div()));
    assert_eq!(s.bus.access(F + 28, 4, None).unwrap() >> 10, 0x3412);
    unlock(&mut s, 4);
    write(&mut s, F + 20, 3072);
    write(&mut s, F + 16, 0x8042);
    assert_eq!(s.bus.access(F + 12, 4, None).unwrap() & 17, 16);
    assert_eq!(s.bus.flash[3072], 0);
}

// RM §§2.3.2–5, 4.2, 7.4 and QingKe V4 §PFIC_SCTLR.
#[test]
fn stop_standby_wake() {
    for pdds in [0, 2] {
        let mut s = System::default();
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        s.bus.flash[4..8].copy_from_slice(&0x0000006fu32.to_le_bytes());
        s.hart.pfic.access(0xd10, 4, Some(12)).unwrap();
        for (a, v) in [
            (0x40021004, 0),
            (0x4002101c, 1 << 28),
            (0x40007000, 0x400 | pdds),
            (0x40010404, 1 << 27),
            (0x40010408, 1 << 27),
            (0x40026404, 3),
            (0x40026400, 2),
        ] {
            s.bus.access(a, 4, Some(v)).unwrap();
        }
        s.run_until(256).unwrap();
        let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
        let mut seed = 999u32;
        while s.now < 4096 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            for _ in 0..(1 + seed % 233).min((4096 - s.now) as u32) {
                s.step_one().unwrap();
            }
            r.run_until(s.now).unwrap();
            assert_eq!(s, r);
        }
        assert_eq!(s.bus.cycles, 1);
        assert!(s.hart.sleeping());
        // DS table 3-10. Both deep modes need 10 us to wake on HSI.
        s.run_until(4336).unwrap();
        let mut during = System::from_state(&s.save_state().unwrap()).unwrap();
        s.run_until(4576).unwrap();
        assert!(s.hart.sleeping());
        s.step_one().unwrap();
        while during.now < s.now {
            during.step_one().unwrap();
        }
        assert_eq!(s, during);
        assert!(!s.hart.sleeping());
        assert_eq!(s.bus.access(0x40010414, 4, None).unwrap(), 1 << 27);
    }
}

// RM table 12-2 and §§12.4.2–3. TIM1 updates clock TIM2 via ITR0.
#[test]
fn cascaded_timer_clocks() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    for (a, v) in [
        (0x40021004, 0),
        (0x40021018, 2048),
        (0x4002101c, 1),
        (0x40012c2c, 4),
        (0x40012c04, 32),
        (0x40000008, 7),
        (0x40000000, 1),
        (0x40012c00, 1),
    ] {
        s.bus
            .access(a, if a >= 0x40021000 { 4 } else { 2 }, Some(v))
            .unwrap();
    }
    s.run_until(17).unwrap();
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 111u32;
    while s.now < 501 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..(1 + seed % 37).min(501 - s.now as u32) {
            s.step_one().unwrap();
        }
        r.run_until(s.now).unwrap();
        assert_eq!(s, r);
    }
    assert_eq!(s.bus.access(0x40000024, 2, None).unwrap(), 100);
    assert_ne!(s.bus.access(0x40000010, 2, None).unwrap() & 64, 0);
}

// RM table 12-2 and §§12.4.2–3. With the return path enabled, both timers latch ITR on the next HCLK.
#[test]
fn feedback_timer_clocks() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    for (a, v) in [
        (0x40021004, 0),
        (0x40021018, 2048),
        (0x4002101c, 1),
        (0x40012c2c, 4),
        (0x40012c04, 32),
        (0x40000008, 7),
        (0x40012c08, 0x16),
        (0x40000000, 1),
        (0x40012c00, 1),
    ] {
        s.bus
            .access(a, if a >= 0x40021000 { 4 } else { 2 }, Some(v))
            .unwrap();
    }
    s.run_until(17).unwrap();
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 111u32;
    while s.now < 500 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..(1 + seed % 37).min(500 - s.now as u32) {
            s.step_one().unwrap();
        }
        r.run_until(s.now).unwrap();
        assert_eq!(s, r);
    }
    assert_eq!(s.bus.access(0x40000024, 2, None).unwrap(), 99);
    assert_ne!(s.bus.access(0x40000010, 2, None).unwrap() & 64, 0);
}

// RM §§14.6–7, 14.10.7. CK is independent of the smart card data stream.
#[test]
fn smart_clock_guard_and_ir() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.drive_pad(PortId::B, 10, Drive::PullUp).unwrap();
    for (a, v) in [
        (0x40021018, 0x4009),
        (0x40010c04, 0x44444fb4),
        (0x40013808, 16),
        (0x40013818, 0x203),
        (0x40013814, 0x30),
        (0x40013810, 0x3800),
        (0x4001380c, 0x340c),
        (0x40013804, 0x35),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    for _ in 0..200 {
        s.step_one().unwrap();
    }
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 23u32;
    while s.bus.cycles < 400 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..(1 + seed % 23).min(400 - s.bus.cycles as u32) {
            s.step_one().unwrap();
        }
        r.run_until(s.now).unwrap();
        assert_eq!(s, r);
    }
    assert_eq!(s.bus.access(0x40013800, 2, None).unwrap() & 64, 0);
    s.step_one().unwrap();
    assert_ne!(s.bus.access(0x40013800, 2, None).unwrap() & 64, 0);
    let edges: Vec<_> = s
        .pad_edges()
        .iter()
        .filter(|e| e.port == PortId::B && e.pin == 9 && e.state.output_enabled)
        .collect();
    assert_eq!(edges.len(), 134);
    assert_eq!(s.bus.access(0x40013800, 2, None).unwrap() & 32, 0);
    for (a, v) in [(12, 0), (16, 0), (20, 0), (24, 1), (20, 2), (12, 0x2004)] {
        s.bus.access(0x40013800 + a, 2, Some(v)).unwrap();
    }
    // RM §14.7. RX idles high and TX idles low at the SIR interface.
    for (ctl3, psc) in [(2, 1), (6, 17)] {
        s.bus.access(0x40013814, 2, Some(ctl3)).unwrap();
        s.bus.access(0x40013818, 2, Some(psc)).unwrap();
        s.drive_pad(PortId::B, 11, Drive::High).unwrap();
        for bit in 0..10 {
            let high = bit == 9 || (bit > 0 && 0x5a & (1 << (bit - 1)) != 0);
            s.drive_pad(PortId::B, 11, if high { Drive::High } else { Drive::Low })
                .unwrap();
            for _ in 0..16 {
                s.step_one().unwrap();
            }
        }
        assert_eq!(s.bus.access(0x40013800, 2, None).unwrap() & 0x2f, 32);
        assert_eq!(s.bus.access(0x40013804, 2, None).unwrap(), 0x5a);
    }
    s.bus.access(0x4001380c, 2, Some(0x2008)).unwrap();
    assert!(!s.pad(PortId::B, 10).unwrap().high);
}

// RM §§9.2.1–3. TIM1_UP requests on channel 5 do not select PADDR.
#[test]
fn timer_dma_to_gpio() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.bus.ram[..8].copy_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
    for (a, v) in [
        (0x40021014, 1),
        (0x40021018, 2052),
        (0x40010800, 0x44444443),
        (0x4002005c, 2),
        (0x40020060, 0x40010810),
        (0x40020064, elf::SRAM),
        (0x40020058, 0xad1),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    for (a, v) in [(44, 7), (12, 256), (0, 1)] {
        s.bus.access(0x40012c00 + a, 2, Some(v)).unwrap();
    }
    for _ in 0..10 {
        s.step_one().unwrap();
    }
    assert!(s.pad(PortId::A, 0).unwrap().high);
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    for _ in 0..10 {
        s.step_one().unwrap();
    }
    r.run_until(s.now).unwrap();
    assert_eq!(s, r);
    assert!(!s.pad(PortId::A, 0).unwrap().high);
}

// RM §§3.2.2 and 10.3.15. Watchdog 0 resets the MCU on an out-of-range sample.
#[test]
fn adc_watchdog_reset() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.set_adc_mv(0, 3300).unwrap();
    for (a, v) in [
        (0x40021018, 512),
        (0x40012404, 0x800000),
        (0x40012424, 3000),
        (0x40012450, 0x1013),
        (0x40012408, 0x5e0001),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    s.step_one().unwrap();
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    for _ in 0..128 {
        s.step_one().unwrap();
    }
    r.run_until(s.now).unwrap();
    assert_eq!(s, r);
    assert_eq!(s.bus.access(0x40021018, 4, None).unwrap() & 512, 0);
    assert!(s.hart.sleeping());
}

/// An executor that polls a flag in SRAM inside a critical section instead of
/// sleeping. A SysTick interrupt every `period` cycles sets the flag.
#[rustfmt::skip]
fn polling_executor(period: u32) -> System {
    const PROGRAM: [u32; 31] = [
        0x20000937, 0x40090113, // sp = SRAM + 0x400
        0x10100293, 0x30529073, 0x08800993, // mtvec = 0x100, vectored
        0xe000e2b7, 0x00001337, 0x1062a023, // enable interrupt 12
        0xe000f2b7, 0x00b2a823, 0x00f00313, 0x0062a023, // CMP = a1, start
        // 0x30:
        0x020000ef, 0x00092483, 0x00092023, // enter, take the flag
        0x8009a073, 0xfe0488e3, // leave, repeat while it was clear
        0x001a0a13, 0x01492223, 0xfe5ff06f, // count
        // 0x50: disable interrupts, spilling ra
        0xff010113, 0x00112623, 0x8009b573, 0x00c12083, 0x01010113, 0x00008067,
        // 0x68: clear CNTIF and set the flag
        0xe000f2b7, 0x0002a223, 0x00100313, 0x00692023, 0x30200073,
    ];
    let mut s = System::default();
    for (i, word) in PROGRAM.into_iter().enumerate() {
        s.bus.flash[i * 4..][..4].copy_from_slice(&word.to_le_bytes());
    }
    // Vector 12 jumps to 0x68.
    s.bus.flash[0x130..][..4].copy_from_slice(&0xf39ff06fu32.to_le_bytes());
    s.hart.x[11] = period;
    s
}

#[test]
fn polling_loops_match_single_steps() {
    for period in [97, 128, 1000, 1009] {
        let mut stepped = polling_executor(period);
        let mut run = polling_executor(period);
        // Cut points at every phase of the loop, before and after its events.
        for cut in (1u64..).map(|i| i * i * 7).take_while(|&end| end < 90_000) {
            while stepped.next_cpu < cut {
                stepped.step_one().unwrap();
            }
            stepped.now = cut;
            run.run_until(cut).unwrap();
            assert_eq!(run, stepped, "period {period}, tick {cut}");
        }
        assert!(run.hart.x[20] > 10);
    }
}

#[test]
fn polling_loops_are_skipped() {
    // An hour of virtual time takes too long without skipping.
    let mut s = polling_executor(48_000_000);
    s.run_until(3600 * 48_000_000).unwrap();
    assert!((599..=600).contains(&s.hart.x[20]), "{}", s.hart.x[20]);
}

/// A loop that polls GPIOA, TIM2 and SysTick and writes PA3 every time. The
/// TIM2 interrupt every `period` counts toggles the level it writes.
#[rustfmt::skip]
fn polling_registers(period: u32) -> System {
    const PROGRAM: [u32; 46] = [
        0x20000937, 0x10100293, 0x30529073, 0x08800293, 0x80029073, 0x400219b7, 0x01d00293, 0x0059ac23,
        0x00100293, 0x0059ae23, 0x40010a37, 0x7ffa0a93, 0x001a8a93, 0x444432b7, 0x44428293, 0x005aa023,
        0x40000b37, 0x00300293, 0x025b1423, 0x02bb1623, 0x00100293, 0x005b1623, 0x08100293, 0x005b1023,
        0xe000e2b7, 0x04000313, 0x1062a223, 0xe000fbb7, 0x00500313, 0x006ba023, 0x00800493, 0x008aa503,
        0x024b5603, 0x010b5683, 0x008ba703, 0x00ac0c33, 0x00cc0c33, 0x00ec0c33, 0x01892223, 0x009aa823,
        0xfddff06f, 0x000b1823, 0x01049293, 0x0104d313, 0x0062e4b3, 0x30200073,
    ];
    let mut s = System::default();
    for (i, word) in PROGRAM.into_iter().enumerate() {
        s.bus.flash[i * 4..][..4].copy_from_slice(&word.to_le_bytes());
    }
    // TIM2 update, vector 38, jumps to the handler after the loop.
    s.bus.flash[0x198..][..4].copy_from_slice(&0xf0dff06fu32.to_le_bytes());
    s.hart.x[11] = period;
    s
}

#[test]
fn polling_registers_without_rescheduling_changes_nothing() {
    for period in [23, 100, 999] {
        let mut quiet = polling_registers(period);
        let mut full = polling_registers(period);
        full.bus.cache.always_schedule = true;
        for step in 0..60_000 {
            quiet.step_one().unwrap();
            full.bus.cache.always_schedule = true;
            full.step_one().unwrap();
            assert_eq!(quiet.hart, full.hart, "period {period}, step {step}");
            assert_eq!(quiet.bus.due, full.bus.due, "period {period}, step {step}");
        }
        assert!(quiet.pad_edges().len() > 10);
        let mut run = polling_registers(period);
        run.run_until(quiet.now).unwrap();
        assert_eq!(run, quiet);
        quiet.bus.sync();
        full.bus.sync();
        assert_eq!(quiet, full);
    }
}

// CH32X035 RM §§14.5, 14.9, 14.10.1–6. A peer sinks the open-drain
// TX during one full bit and one outer sample of the next bit.
#[test]
fn usart_shared_pad_vote() {
    for peer in [false, true] {
        let mut s = System::default();
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        s.drive_pad(PortId::B, 10, Drive::PullUp).unwrap();
        for (a, v) in [
            (0x40021018, 0x4009),
            (0x40010c04, 0x44444f44),
            (0x40013808, 32),
            (0x40013814, 8),
            (0x4001380c, 0x200c),
            (0x40013804, 0xff),
        ] {
            s.bus.access(a, 4, Some(v)).unwrap();
        }
        s.run_until(353 * 6).unwrap();
        if peer {
            s.drive_pad(PortId::B, 10, Drive::Low).unwrap();
        }
        s.run_until(399 * 6).unwrap();
        let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
        let mut seed = 17u32;
        for sys in [&mut s, &mut r] {
            sys.drive_pad(PortId::B, 10, Drive::PullUp).unwrap();
        }
        while s.bus.cycles < 641 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            for _ in 0..1 + seed % 31 {
                s.step_one().unwrap();
            }
            r.run_until(s.now).unwrap();
            assert_eq!(s, r);
        }
        let status = s.bus.access(0x40013800, 2, None).unwrap();
        assert_eq!(status & 0x2f, if peer { 36 } else { 32 });
        assert_eq!(
            s.bus.access(0x40013804, 2, None).unwrap(),
            if peer { 0xfe } else { 0xff }
        );
        assert_eq!(s.bus.access(0x40013800, 2, None).unwrap() & 0x2f, 0);
    }
}

// CH32X035 RM §§14.7, 14.10.4–7. Exercise the LIN minimum break
// and the SIR zero pulse at both clock selections.
#[test]
fn usart_lin_and_sir_pads() {
    for (lin, ctl3, psc, duration) in [(true, 0, 0, 13 * 64), (false, 2, 1, 12), (false, 6, 2, 6)] {
        let mut s = System::default();
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        for (a, v) in [
            (0x40021018, 0x4009),
            (0x40010c04, 0x44444b44),
            (0x40013808, 64),
            (0x40013810, u32::from(lin) << 14),
            (0x40013818, psc),
            (0x40013814, ctl3),
            (0x4001380c, 0x2008 | u32::from(lin)),
            (0x40013804, 0xff),
        ] {
            s.bus.access(a, 4, Some(v)).unwrap();
        }
        s.run_until(642 * 6).unwrap();
        let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
        for (end, high) in [(640 + duration, !lin), (641 + duration, lin)] {
            while s.bus.cycles < end {
                s.step_one().unwrap();
            }
            r.run_until(s.now).unwrap();
            assert_eq!(s, r);
            assert_eq!(s.pad(PortId::B, 10).unwrap().high, high);
        }
        assert_eq!(s.bus.access(0x4001380c, 2, None).unwrap() & 1, 0);
    }
}

// CH32X035 RM §§14.7, 14.10.7. The optical pulse ends before the data vote.
#[test]
fn usart_sir_pulse_receive() {
    for (ctl3, psc, pulse) in [(2, 1, 12), (6, 2, 6)] {
        let mut s = System::default();
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        s.drive_pad(PortId::B, 11, Drive::High).unwrap();
        for (a, v) in [
            (0x40021018, 0x4009),
            (0x40013808, 64),
            (0x40013818, psc),
            (0x40013814, ctl3),
            (0x4001380c, 0x2004),
        ] {
            s.bus.access(a, 4, Some(v)).unwrap();
        }
        for bit in 0..10 {
            if (0x200 | 0x52 << 1) & (1 << bit) == 0 {
                s.drive_pad(PortId::B, 11, Drive::Low).unwrap();
                s.run_until((bit * 64 + pulse) * 6).unwrap();
                s.drive_pad(PortId::B, 11, Drive::High).unwrap();
            }
            s.run_until((bit + 1) * 64 * 6).unwrap();
        }
        assert_eq!(s.bus.access(0x40013800, 2, None).unwrap() & 0x2f, 32);
        assert_eq!(s.bus.access(0x40013804, 2, None).unwrap(), 0x52);
    }
}

// CH32X035 RM §§14.7, 14.10.4–7. A board peer drives the zero slots on
// PB11. The optical transceiver returns to idle before the center vote.
#[test]
fn board_serial_peer() {
    use mimop::{
        board::Board as _,
        board_io::{BoardInput, BoardSignals},
        time::Tick,
    };
    struct Peer;
    impl board::Wiring for Peer {
        const ID: &'static str = "serial-peer";
        const LED_PIN: u8 = 4;
    }
    for (ctl3, pulse) in [(0, 64), (2, 12), (6, 6)] {
        let mut b = board::Board::<Peer>::new();
        let s = b.soc_mut();
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        for (a, v) in [
            (0x40021018, 0x4009),
            (0x40013808, 64),
            (0x40013818, if ctl3 == 6 { 2 } else { 1 }),
            (0x40013814, ctl3),
            (0x4001380c, 0x2004),
        ] {
            s.bus.access(a, 4, Some(v)).unwrap();
        }
        b.drive_gpio(27, Some(true)).unwrap();
        for bit in (0..10).step_by(2) {
            b.run_until(Tick((64 + bit * 64) * 6));
            b.drive_gpio(27, Some(false)).unwrap();
            assert_eq!(b.gpio_pad_levels().unwrap() & (1 << 27), 0);
            b.run_until(Tick((64 + bit * 64 + pulse) * 6));
            b.drive_gpio(27, Some(true)).unwrap();
        }
        b.run_until(Tick(704 * 6));
        assert_eq!(
            b.soc_mut().bus.access(0x40013800, 2, None).unwrap() & 0x2f,
            32
        );
        assert_eq!(b.soc_mut().bus.access(0x40013804, 2, None).unwrap(), 0x55);
    }
    // RM §14.10.5–7. Observe the LIN delimiter, UCLK and the divided
    // smartcard clock on PB10 and PB9. PB11 is held high by the peer.
    for (ctl1, ctl2, ctl3, pin, first, last, level) in [
        (0x2009, 0x4000, 0, 26, 642, 1474, false),
        (0x200c, 0x800, 0, 25, 706, 738, true),
        (0x340c, 0x3800, 0x30, 25, 4, 7, true),
    ] {
        let mut b = board::Board::<Peer>::new();
        let s = b.soc_mut();
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        for (a, v) in [
            (0x40021018, 0x4009),
            (0x40010c04, 0x44444bb4),
            (0x40013808, 64),
            (0x40013818, 3),
            (0x40013810, ctl2),
            (0x40013814, ctl3),
            (0x4001380c, ctl1),
            (0x40013804, 0xff),
        ] {
            s.bus.access(a, 4, Some(v)).unwrap();
        }
        b.drive_gpio(27, Some(true)).unwrap();
        for (at, expected) in [(first, level), (last, !level)] {
            b.run_until(Tick(at * 6));
            let out = b.gpio_output_state();
            assert_ne!(out.output_enable & (1 << pin), 0, "tick {at}");
            assert_eq!(out.output & (1 << pin) != 0, expected, "tick {at}");
        }
    }
}

// RM §§20.3.5, 20.4.3, 20.4.6. DS table 3-11 specifies only page and sector timing.
#[test]
fn flash_user_erase_ranges() {
    for (mode, size) in [(4, 62 * 1024), (1 << 23, 32 * 1024)] {
        let mut s = System::default();
        s.bus.flash.fill(0);
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        for key in [4, 36] {
            for word in [0x45670123, 0xcdef89ab] {
                s.bus.access(0x40022000 + key, 4, Some(word)).unwrap();
            }
        }
        s.bus.access(0x40022014, 4, Some(0x08000000)).unwrap();
        s.bus.access(0x40022010, 4, Some(mode | 64)).unwrap();
        assert_eq!(s.bus.access(0x4002200c, 4, None).unwrap() & 1, 1);
        s.run_until(60000).unwrap();
        let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
        let mut seed = mode;
        while s.now < 121000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            for _ in 0..1 + seed % 511 {
                s.step_one().unwrap();
            }
            r.run_until(s.now).unwrap();
            assert_eq!(s, r);
        }
        assert!(s.bus.flash[..size].iter().all(|&v| v == 255));
        assert!(s.bus.flash[size..].iter().all(|&v| v == 0));
        assert_eq!(s.bus.access(0x1ffff800, 2, None).unwrap(), 0x5aa5);
    }
}

// QingKe V4 §1.1. LR and SC perform one transfer each even without a reservation.
#[test]
fn qingke_debug_transfers() {
    use mimop::debug::DebugMachine;
    let mut s = System::default();
    s.hart.x[15] = 0x20000000;
    for (raw, offset, size, write, both) in [
        (0x3fe0, 31, 1, false, false),
        (0xbfe2, 62, 2, true, false),
        (0x1007a02f, 0, 4, false, false),
        (0x1807a02f, 0, 4, true, false),
        (0x0007a02f, 0, 4, true, true),
    ] {
        assert_eq!(s.access(0, raw), Some((0x20000000 + offset, size, write)));
        assert_eq!(s.read_modify_write(0, raw), both);
    }
}

// RM §§12.2.2.3, 12.4.3. Select falling edges before dividing by two.
#[test]
fn inverted_external_clock() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.bus.access(0x4002101c, 4, Some(1)).unwrap();
    s.bus.access(0x40000008, 2, Some(0xd000)).unwrap();
    s.bus.access(0x40000000, 2, Some(1)).unwrap();
    s.run_until(120).unwrap();
    for (drive, count) in [
        (Drive::High, 0),
        (Drive::Low, 0),
        (Drive::High, 0),
        (Drive::Low, 1),
    ] {
        s.drive_pad(PortId::A, 19, drive).unwrap();
        s.run_until(s.now + 120).unwrap();
        assert_eq!(s.bus.access(0x40000024, 2, None).unwrap(), count);
    }
}

// RM §§9.2.3, 12.4.19–20. One update supplies four successive compare values.
#[test]
fn timer_dma_burst() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.bus.ram[..8].copy_from_slice(&[11, 0, 23, 0, 35, 0, 47, 0]);
    for (a, v) in [
        (0x40021014, 1),
        (0x40021018, 2048),
        (0x4002005c, 4),
        (0x40020060, 0x40012c4c),
        (0x40020064, elf::SRAM),
        (0x40020058, 0x591),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    for (a, v) in [(72, 0x30d), (44, 31), (12, 256), (0, 1)] {
        s.bus.access(0x40012c00 + a, 2, Some(v)).unwrap();
    }
    for _ in 0..34 {
        s.step_one().unwrap();
    }
    assert!((1..4).contains(&s.bus.access(0x4002005c, 4, None).unwrap()));
    s.bus.schedule(&mut s.hart.pfic).unwrap();
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 123u32;
    for _ in 0..5 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..1 + seed % 5 {
            s.step_one().unwrap();
        }
        r.run_until(s.now).unwrap();
        assert_eq!(s, r);
    }
    for i in 0..4 {
        assert_eq!(
            s.bus.access(0x40012c34 + 4 * i, 2, None).unwrap(),
            11 + 12 * i
        );
    }
}

// RM §9.2.2, table 9-1 and §§10.3.14–18. PINC advances by PSIZE, not MSIZE.
#[test]
fn adc_increment_to_watchdog_windows() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.set_adc_mv(0, 1650).unwrap();
    for (a, v) in [
        (0x40021014, 1),
        (0x40021018, 512),
        (0x4002000c, 5),
        (0x40020010, 0x4001244c),
        (0x40020014, elf::SRAM),
        (0x40020008, 0x6c1),
        (0x40012454, 21),
        (0x40012458, 22),
        (0x4001245c, 23),
        (0x40012408, 0x5e0103),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    s.run_until(420).unwrap();
    assert_eq!(s.peek(elf::SRAM, 2), Some(2048));
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    while s.now < 2400 {
        s.step_one().unwrap();
    }
    r.run_until(s.now).unwrap();
    assert_eq!(s, r);
    assert_eq!(s.peek(elf::SRAM + 2, 2), Some(3));
    for i in 0..3 {
        assert_eq!(s.peek(elf::SRAM + 4 + 2 * i, 2), Some(21 + u64::from(i)));
    }
}

// RM §§10.2, 11.1–11.3. TKCG=001 charges for six ADC clocks.
#[test]
fn touch_charge_and_conversion() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.set_adc_mv(1, 1650).unwrap();
    s.bus.access(0x40021018, 4, Some(512)).unwrap();
    for (off, v) in [
        (8, 1),
        (4, 1 << 24),
        (52, 1),
        (16, 1 << 3),
        (60, 8),
        (76, 5),
    ] {
        s.bus.access(0x40012400 + off, 4, Some(v)).unwrap();
    }
    assert_eq!(s.bus.access(0x4001243c, 4, None).unwrap(), 0);
    s.run_until(120).unwrap();
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 12345u32;
    while s.now < 624 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..(1 + seed % 11).min(((624 - s.now) / 6) as u32) {
            s.step_one().unwrap();
        }
        r.run_until(s.now).unwrap();
        assert_eq!(s, r);
    }
    assert_eq!(s.bus.access(0x40012400, 4, None).unwrap() & 2, 0);
    s.step_one().unwrap();
    assert_eq!(s.bus.access(0x40012400, 4, None).unwrap() & 2, 2);
    assert_eq!(s.bus.access(0x4001244c, 4, None).unwrap(), 2048);
    assert_eq!(s.bus.access(0x40012400, 4, None).unwrap() & 2, 0);
}

// RM §§21.2.15–16 and §3.4. CC comparators are independent and AHB reset preserves inputs.
#[test]
fn pd_cc_levels() {
    let mut s = System::default();
    let base = 0x4002700c;
    assert_eq!(s.bus.access(base, 4, None).unwrap(), 0x30003);
    for (i, mv) in [220, 430, 550, 660, 960, 1230].into_iter().enumerate() {
        let value = (i as u32 + 2) << 5;
        s.bus
            .access(base, 4, Some((value * 0x10001) | 0xc))
            .unwrap();
        s.set_cc_mv(1, mv - 1).unwrap();
        s.set_cc_mv(2, mv + 1).unwrap();
        assert_eq!(s.bus.access(base, 2, None).unwrap() & 1, 0);
        assert_eq!(s.bus.access(base + 2, 2, None).unwrap() & 1, 1);
        assert_eq!(s.cc_pullup_ua(1), Some(80));
        assert_eq!(s.cc_pullup_ua(2), Some(0));
    }
    s.bus.access(0x40021028, 4, Some(1 << 17)).unwrap();
    s.bus.access(0x40021028, 4, Some(0)).unwrap();
    assert_eq!(s.bus.access(base, 4, None).unwrap(), 0x30003);
    s.bus.access(base, 2, Some(0xe0)).unwrap();
    assert_eq!(s.bus.access(base, 2, None).unwrap(), 0xe2);
}

// RM §§17.2.1, 17.2.3, 17.3.3–6. Separate locks protect the amplifier and comparator muxes.
#[test]
fn analog_routes() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    let base = 0x40026000;
    assert_eq!(s.bus.access(base + 4, 4, None).unwrap(), 0x81d801d8);
    for offset in [12, 16] {
        for key in [0x45670123, 0xcdef89ab] {
            s.bus.access(base + offset, 4, Some(key)).unwrap();
        }
    }
    s.set_adc_mv(8, 300).unwrap();
    s.bus.access(base + 4, 4, Some(0xe1)).unwrap();
    assert_eq!(s.opa_output_mv(1), Some(1200));
    s.set_adc_mv(0, 1200).unwrap();
    s.set_adc_mv(13, 1300).unwrap();
    s.bus.access(base + 8, 4, Some(11)).unwrap();
    assert!(!s.pad(PortId::A, 1).unwrap().high);
    s.set_adc_mv(0, 1400).unwrap();
    assert!(s.pad(PortId::A, 1).unwrap().high);
    s.bus.access(0x40021018, 4, Some(512)).unwrap();
    s.bus.access(0x40012434, 4, Some(3)).unwrap();
    s.bus.access(0x40012408, 4, Some(0x5e0001)).unwrap();
    s.run_until(420).unwrap();
    assert_eq!(s.bus.access(0x4001244c, 4, None).unwrap(), 1489);
}

// RM §§16.2.5, 16.3.1, 16.3.3–7. Host clocks include the CRC frame.
#[test]
fn spi_slave_direction_and_crc() {
    use mimop::board_io::SpiTransfer;
    for (ctl, words, reply, rx, err) in [
        (0x8000, vec![2], vec![None], true, false),
        (0xc000, vec![2], vec![Some(1)], false, false),
        (0x2000, vec![2, 14], vec![Some(1), Some(7)], true, false),
        (0x2000, vec![2, 15], vec![Some(1), Some(7)], true, true),
    ] {
        let mut s = System::default();
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        s.bus.access(0x40021018, 4, Some(4096)).unwrap();
        let base = 0x40013000;
        s.bus.access(base, 2, Some(ctl)).unwrap();
        s.bus.access(base, 2, Some(ctl | 64)).unwrap();
        if ctl != 0x8000 {
            s.bus.access(base + 12, 2, Some(1)).unwrap();
        }
        if ctl == 0x2000 {
            s.bus.access(base, 2, Some(ctl | 0x1040)).unwrap();
        }
        s.bus
            .host_spi(SpiTransfer {
                bus: 1,
                words,
                hz: 100000,
            })
            .unwrap();
        s.run_until(4000).unwrap();
        let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
        let mut seed = ctl;
        while s.now < 8100 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            for _ in 0..1 + seed % 67 {
                s.step_one().unwrap();
            }
            r.run_until(s.now).unwrap();
            assert_eq!(s, r);
        }
        assert_eq!(s.bus.buses.replies.pop_front().unwrap().words, reply);
        assert_eq!(
            s.bus.access(base + 8, 2, None).unwrap() & 0x51,
            u32::from(rx) | u32::from(err) << 4
        );
        if ctl == 0x2000 {
            assert_eq!(s.bus.access(base + 20, 2, None).unwrap(), 14);
            assert_eq!(s.bus.access(base + 24, 2, None).unwrap(), 7);
            s.bus.access(base + 8, 2, Some(0)).unwrap();
            assert_eq!(s.bus.access(base + 8, 2, None).unwrap() & 16, 0);
        }
    }
}

// RM §§15.5.3, 15.9.6. The first dominant zero decides a contested address.
#[test]
fn i2c_arbitration() {
    use mimop::components::i2c_target::I2cComponent;
    for (peer, lost) in [(0x9f, true), (0xa1, false), (0xa0, false)] {
        let mut s = System::default();
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        s.i2c1().attach(I2cComponent::register_file(0x50));
        for (a, v) in [
            (0x4002101c, 1 << 21),
            (0x4000541c, 8),
            (0x40005404, 0x108),
            (0x40005400, 0x101),
        ] {
            s.bus.access(a, 4, Some(v)).unwrap();
        }
        s.run_until(120).unwrap();
        s.bus.access(0x40005410, 4, Some(0xa0)).unwrap();
        s.i2c_contend(peer).unwrap();
        s.run_until(150).unwrap();
        let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
        let mut seed = peer as u32;
        while s.now < 1100 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            for _ in 0..1 + seed % 9 {
                s.step_one().unwrap();
            }
            r.run_until(s.now).unwrap();
            assert_eq!(s, r);
        }
        assert_eq!(
            s.bus.access(0x40005414, 4, None).unwrap(),
            if lost { 512 } else { 2 }
        );
        assert_eq!(
            s.bus.access(0x40005418, 4, None).unwrap() & 5,
            if lost { 0 } else { 5 }
        );
        s.bus.access(0x40005414, 4, Some(0)).unwrap();
        assert_eq!(s.bus.access(0x40005414, 4, None).unwrap() & 512, 0);
    }
}

// RM §§22.1, 8.3 (PIOC_RM), PIOC §§5.12–14 and CHRISC8B §2.
#[test]
fn pioc_program_and_pins() {
    for remap in [false, true] {
        let mut s = System::default();
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        let base = 0x40026c00;
        s.bus.access(0x40021018, 4, Some(17)).unwrap();
        s.bus
            .access(0x40010004, 4, Some(u32::from(remap) << 23))
            .unwrap();
        s.bus.access(base + 28, 1, Some(2)).unwrap();
        // Drive IO0 high, complement the command in a subroutine and report completion.
        for (i, word) in [
            0x2801u16, 0x100a, 0x100b, 0x021e, 0x7009, 0x101d, 0x4f1c, 0x6008, 0x2bff, 0x1020,
            0x0030,
        ]
        .into_iter()
        .enumerate()
        {
            s.bus.ram[0x4002 + i * 2..][..2].copy_from_slice(&word.to_le_bytes());
        }
        s.bus.access(base + 28, 1, Some(5)).unwrap();
        s.bus.access(base + 30, 1, Some(0x5a)).unwrap();
        s.run_until(36).unwrap();
        let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
        let mut seed = 17u32;
        while s.now < 120 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            for _ in 0..1 + seed % 4 {
                s.step_one().unwrap();
            }
            r.run_until(s.now).unwrap();
            assert_eq!(s, r);
        }
        assert!(s.pad(PortId::C, if remap { 7 } else { 18 }).unwrap().high);
        assert_eq!(s.bus.access(base + 32, 1, None).unwrap(), 0xa5);
        assert_eq!(s.bus.access(base + 29, 1, None).unwrap(), 0xa5);
        assert_ne!(s.bus.access(base + 28, 1, None).unwrap() & 128, 0);
        s.bus.access(base + 29, 1, Some(0)).unwrap();
        assert_eq!(s.bus.access(base + 28, 1, None).unwrap() & 128, 0);
    }
}

// RM §§20.4.3–6. Use the decoded ch32-x0-usr image from probe-rs 0.32.0.
#[test]
#[ignore = "requires probe-rs 0.32.0 ch32-x0-usr binary"]
fn probe_rs_user_flash() {
    use mimop::debug::DebugMachine;
    let path =
        std::env::var_os("MIMOP_CH32X035_FLASH_ALGO").expect("set MIMOP_CH32X035_FLASH_ALGO");
    let mut s = System::default();
    let code = std::fs::read(path).unwrap();
    let base = elf::SRAM + 0x20;
    assert_eq!(s.patch(base, &code), code.len());
    let addr = 0x08001000;
    let data = elf::SRAM + 0x400;
    assert_eq!(s.patch(data, &[0xa5; 256]), 256);
    let call = |s: &mut System, off, args: [u32; 3]| {
        s.hart.x[1] = elf::SRAM;
        s.hart.x[2] = elf::SRAM + 0x4000;
        s.hart.x[10..13].copy_from_slice(&args);
        s.hart.pc = base + off;
        for _ in 0..200000 {
            s.step_one().unwrap();
            if s.hart.pc == elf::SRAM {
                assert_eq!(s.hart.x[10], 0);
                return;
            }
        }
        panic!("flash algorithm timed out at {:#x}", s.hart.pc);
    };
    s.bus.flash[4096..4352].fill(0);
    for (op, offset, args, expected) in [
        (1, 0x42, [addr, 0, 0], 255),
        (2, 0xdc, [addr, 256, data], 0xa5),
        (1, 0, [0; 3], 255),
    ] {
        call(&mut s, 0x8c, [addr, 0, op]);
        call(&mut s, offset, args);
        assert_eq!(&s.bus.flash[4096..4352], &[expected; 256]);
        call(&mut s, 0x166, [op, 0, 0]);
    }
}

// RM §12.3.8. A CSS event bypasses BKIN polarity, AOE recovers at update.
#[test]
fn css_break() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.bus.access(0x40021018, 4, Some(2048)).unwrap();
    for (off, v) in [(12, 128), (68, 0xf000), (44, 7), (0, 1)] {
        s.bus.access(0x40012c00 + off, 2, Some(v)).unwrap();
    }
    for _ in 0..3 {
        s.step_one().unwrap();
    }
    s.clock_failure().unwrap();
    assert_eq!(s.bus.access(0x40012c44, 2, None).unwrap(), 0x7000);
    assert_ne!(s.hart.pfic.access(0x24, 4, None).unwrap() & 4, 0);
    for _ in 0..6 {
        s.step_one().unwrap();
    }
    assert_eq!(s.bus.access(0x40012c44, 2, None).unwrap(), 0xf000);
}

// RM §§21.1, 21.2.2–13, 21.2.18. Transfer SOP' through the PHY and DMA.
#[test]
fn pd_loopback() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.bus.ram[..9].copy_from_slice(b"123456789");
    let base = 0x40027000;
    s.bus.access(0x40021004, 4, Some(0)).unwrap();
    for (off, v) in [(0, 0x4f8008), (16, 0), (4, 0x95003)] {
        s.bus.access(base + off, 4, Some(v)).unwrap();
    }
    s.run_until(120000).unwrap();
    assert_eq!(s.bus.access(base + 9, 1, None).unwrap() & 128, 128);
    let wire = s.take_pd_bmc(1).unwrap();
    assert_eq!(wire.len(), 2 * (64 + 20 + 130 + 5));
    assert!(
        wire.as_chunks::<2>()
            .0
            .iter()
            .take(64)
            .enumerate()
            .all(|(i, p)| (p[0] != p[1]) == (i % 2 == 1))
    );
    for (off, v) in [(0, 0x77200a), (0, 0x772008), (16, 32), (4, 2)] {
        s.bus.access(base + off, 4, Some(v)).unwrap();
    }
    s.receive_pd_bmc(1, &wire).unwrap();
    s.run_until(137000).unwrap();
    let count = s.bus.access(base + 10, 2, None).unwrap();
    assert!((1..13).contains(&count));
    s.bus.schedule(&mut s.hart.pfic).unwrap();
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 77u32;
    while s.now < 210000 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..1 + seed % 1800 {
            s.step_one().unwrap();
        }
        r.run_until(s.now).unwrap();
        assert_eq!(s, r);
    }
    assert_eq!(&s.bus.ram[32..41], b"123456789");
    assert_eq!(&s.bus.ram[41..45], &0xcbf43926u32.to_le_bytes());
    assert_eq!(s.bus.access(base + 9, 1, None).unwrap() & 35, 34);
    s.bus.access(base + 9, 1, Some(32)).unwrap();
    assert_eq!(s.bus.access(base + 9, 1, None).unwrap() & 35, 2);
}

// RM §§3.1, 21.2.2, 21.2.7. Cable reset needs both enables.
#[test]
fn pd_reset_frames() {
    for (selector, config, reset) in [(0x61, 24, false), (0x61, 0x4018, true), (0xa9, 24, true)] {
        let mut s = System::default();
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        let base = 0x40027000;
        s.bus.access(base, 2, Some(8)).unwrap();
        s.bus.access(base + 4, 2, Some(selector << 8 | 3)).unwrap();
        s.run_until(1500).unwrap();
        let wire = s.take_pd_bmc(1).unwrap();
        assert_eq!(wire.len(), 168);
        s.bus.access(base + 9, 1, Some(128)).unwrap();
        s.bus.access(base, 2, Some(config)).unwrap();
        s.bus.access(base + 4, 2, Some(2)).unwrap();
        s.receive_pd_bmc(1, &wire).unwrap();
        s.run_until(3100).unwrap();
        assert_eq!(
            s.bus.access(0x40021024, 4, None).unwrap() & (1 << 28) != 0,
            reset
        );
        if !reset {
            assert_eq!(s.bus.access(base + 9, 1, None).unwrap(), 75);
        }
    }
}

// RM §§2.4, 4.3, 20.3 and DS table 3-10.
#[test]
fn flash_sleep_and_awu_restart() {
    let mut s = System::default();
    for (a, v) in [
        (0x4002101c, 1 << 28),
        (0x40007000, 0x600),
        (0x40026404, 0),
        (0x40026400, 2),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    s.bus.schedule(&mut s.hart.pfic).unwrap();
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    for b in [&mut s.bus, &mut r.bus] {
        assert_eq!(b.access(0x40007004, 4, None).unwrap() & 512, 512);
        b.access(0x40007000, 4, Some(512)).unwrap();
        assert_eq!(b.access(0x40007004, 4, None).unwrap() & 512, 0);
        assert_eq!(b.access(0x4002200c, 4, None).unwrap() & 64, 64);
        b.access(0x4002200c, 4, Some(0)).unwrap();
        assert_eq!(b.access(0x4002200c, 4, None).unwrap() & 64, 0);
        b.now = 123;
        b.access(0x40026400, 4, Some(0)).unwrap();
        b.access(0x40026400, 4, Some(2)).unwrap();
        assert_eq!(b.deep_until(), 1147);
    }
    assert_eq!(s, r);
}

// RM §§10.3.15–18. Each watchdog has independent sticky status and reset enable.
#[test]
fn watchdog_windows() {
    let mut seed = 42u32;
    for i in 1..4 {
        for reset in [false, true] {
            let mut s = System::default();
            s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
            s.set_adc_mv(i as u8, 3300).unwrap();
            for (a, v) in [
                (0x40021018, 512),
                (0x40012404, 0x800000),
                (0x40012434, i),
                (0x40012450 + i * 4, 3000 << 16),
                (0x40012450, 0x213 | (u32::from(reset) << (12 + i))),
                (0x40012408, 0x5e0001),
            ] {
                s.bus.access(a, 4, Some(v)).unwrap();
            }
            s.step_one().unwrap();
            let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
            for _ in 0..12 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                for _ in 0..(8 + seed % 11) {
                    s.step_one().unwrap();
                }
                r.run_until(s.now).unwrap();
                assert_eq!(s, r);
            }
            assert_eq!(s.bus.access(0x40021018, 4, None).unwrap() & 512 == 0, reset);
            if !reset {
                assert_eq!(s.bus.access(0x40012450, 4, None).unwrap() >> 16, 1 << i);
                s.bus.access(0x40012450, 4, Some(0x213)).unwrap();
                assert_eq!(s.bus.access(0x40012450, 4, None).unwrap() >> 16, 0);
            }
        }
    }
}

// RM §22.1, PIOC §5.11 and CHRISC8B §2.
#[test]
fn pioc_timer_indirect_and_alu() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    let base = 0x40026c00;
    for (i, word) in [
        0x2220u16, 0x2421, 0x27ff, 0x1400, 0x300d, 0x2603, 0x1701, 0x6007, 0x2826, 0x1006, 0x0014,
    ]
    .into_iter()
    .enumerate()
    {
        s.bus.ram[0x4002 + 2 * i..][..2].copy_from_slice(&word.to_le_bytes());
    }
    s.bus.access(base + 28, 1, Some(5)).unwrap();
    s.run_until(97).unwrap();
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    let start = s.bus.access(base + 5, 1, None).unwrap();
    let mut seed = 1u32;
    for _ in 0..10 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..(2 + 2 * (seed % 7)) {
            s.step_one().unwrap();
        }
        r.run_until(s.now).unwrap();
        assert_eq!(s, r);
    }
    for off in [32, 33] {
        assert_eq!(s.bus.access(base + off, 1, None).unwrap(), 0);
    }
    assert!(s.bus.access(base + 5, 1, None).unwrap() > start);
}

// RM §§16.2.1–5. Both clock polarities and phases produce two edges per bit.
#[test]
fn spi_pad_clocks() {
    for mode in 0..4 {
        let mut s = System::default();
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        for (a, v) in [
            (0x40021004, 0),
            (0x40021018, 4100),
            (0x40010800, 0xb4b44444),
            (0x40013000, 0x34c | mode),
        ] {
            s.bus.access(a, 4, Some(v)).unwrap();
        }
        s.take_pad_edges();
        s.bus.access(0x4001300c, 2, Some(0xa5)).unwrap();
        s.run_until(13).unwrap();
        let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
        let mut seed = 333u32;
        while s.now < 40 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            for _ in 0..1 + seed % 7 {
                s.step_one().unwrap();
            }
            r.run_until(s.now).unwrap();
            assert_eq!(s, r);
        }
        let ticks: Vec<_> = s
            .pad_edges()
            .iter()
            .filter(|e| e.port == PortId::A && e.pin == 5)
            .map(|e| e.tick)
            .collect();
        assert_eq!(ticks, (1..=16).map(|i| 2 * i).collect::<Vec<_>>());
    }
}

// RM §§7.4 and 21.2.1. Only the selected CC polarity wakes EXTI29.
#[test]
fn pd_wake() {
    let mut s = System::default();
    for (a, v) in [
        (0x40010408, 1 << 29),
        (0x4002700c, 0x400040),
        (0x40027000, 0x420),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    s.set_cc_mv(2, 500).unwrap();
    assert_eq!(s.bus.access(0x40010414, 4, None).unwrap(), 0);
    s.set_cc_mv(1, 500).unwrap();
    assert_eq!(s.bus.access(0x40010414, 4, None).unwrap(), 1 << 29);
}

// RM §§17.2.2, 17.3.1–3 and 17.3.7. The interval is measured in microseconds.
#[test]
fn opa_polling() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.set_adc_mv(8, 800).unwrap();
    s.set_adc_mv(6, 400).unwrap();
    s.set_analog_pin_mv(PortId::B, 8, 200).unwrap();
    for off in [12, 20] {
        for k in [0x45670123, 0xcdef89ab] {
            s.bus.access(0x40026000 + off, 4, Some(k)).unwrap();
        }
    }
    s.bus.access(0x40026004, 4, Some(1)).unwrap();
    s.bus.access(0x40026002, 2, Some(512)).unwrap();
    s.bus.access(0x40026000, 2, Some(0x501)).unwrap();
    assert_eq!(s.opa_output_mv(1), Some(3300));
    s.run_until(25).unwrap();
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 151u32;
    while s.now < 65 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..1 + seed % 3 {
            s.step_one().unwrap();
        }
        r.run_until(s.now).unwrap();
        assert_eq!(s, r);
    }
    assert_eq!(s.opa_output_mv(1), Some(0));
    assert_eq!(s.bus.access(0x40026000, 2, None).unwrap() & 0x7000, 0x5000);
}

// RM §17.3.4. HYEN retains the previous decision within the supplied input band.
#[test]
fn comparator_hysteresis() {
    let mut s = System::default();
    s.set_cmp_hysteresis_mv(10).unwrap();
    for k in [0x45670123, 0xcdef89ab] {
        s.bus.access(0x40026010, 4, Some(k)).unwrap();
    }
    s.set_adc_mv(13, 1000).unwrap();
    s.bus.access(0x40026008, 4, Some(27)).unwrap();
    for (v, high) in [(1005, false), (1011, true), (995, true), (989, false)] {
        s.set_adc_mv(0, v).unwrap();
        assert_eq!(s.pad(PortId::A, 1).unwrap().high, high);
    }
}

// RM §22.1 and PIOC §3.6. BP1F and BG1F operate on INDIR_ADDR.
#[test]
fn pioc_bit_transfers() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    let base = 0x40026c00;
    for (i, word) in [
        0x2280u16, 0x0087, 0x2200, 0x00c6, 0x0096, 0x0204, 0x1020, 0x2280, 0x0204, 0x1021, 0x0014,
    ]
    .into_iter()
    .enumerate()
    {
        s.bus.ram[0x4002 + 2 * i..][..2].copy_from_slice(&word.to_le_bytes());
    }
    s.bus.access(base + 28, 1, Some(5)).unwrap();
    s.run_until(97).unwrap();
    assert_eq!(s.bus.access(base + 32, 1, None).unwrap(), 64);
    assert_eq!(s.bus.access(base + 11, 1, None).unwrap() & 1, 1);
    assert_eq!(s.bus.access(base + 33, 1, None).unwrap(), 128);
}

// RM §22.1, pioc-parser 0.1.1 pin literals and pioc-programs rgb1w.pio command dispatch.
#[test]
fn pioc_read_code_and_dispatch() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    let base = 0x40026c00;
    for (i, word) in [
        0x2301u16, 0x2501, 0x471c, 0x2802, 0x2f20, 0x3808, 0x0030, 0x2201, 0x0018, 0x1020, 0x0204,
        0x1021, 0x4f1c, 0x0014,
    ]
    .into_iter()
    .enumerate()
    {
        s.bus.ram[0x4002 + 2 * i..][..2].copy_from_slice(&word.to_le_bytes());
    }
    s.bus.ram[0x4402..0x4404].copy_from_slice(&[0x34, 0x12]);
    s.bus.access(base + 28, 1, Some(5)).unwrap();
    s.run_until(120).unwrap();
    for (addr, mask, expected) in [
        (10, 3, 1),
        (11, 3, 1),
        (28, 128, 128),
        (32, 255, 52),
        (33, 255, 18),
    ] {
        assert_eq!(s.bus.access(base + addr, 1, None).unwrap() & mask, expected);
    }
}

// RM §22.1, pioc_x0 BIT_CYCLE and the 1/4 and 3/4 pulses of rgb1w.pio.
#[test]
fn pioc_pwm_codec() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    let base = 0x40026c00;
    for (i, word) in [
        0x2301u16, 0x2880, 0x100c, 0x280f, 0x1008, 0x0013, 0x4f08, 0x0011, 0x0014,
    ]
    .into_iter()
    .enumerate()
    {
        s.bus.ram[0x4002 + 2 * i..][..2].copy_from_slice(&word.to_le_bytes());
    }
    s.bus.access(base + 28, 1, Some(5)).unwrap();
    let mut high = Vec::new();
    for _ in 0..40 {
        s.step_one().unwrap();
        high.push(s.pad(PortId::C, 18).unwrap().high);
    }
    let first = high.iter().position(|x| *x).unwrap();
    assert_eq!(&high[first..first + 4], &[true; 4]);
    assert_eq!(&high[first + 4..first + 16], &[false; 12]);
    assert_eq!(&high[first + 16..first + 28], &[true; 12]);
    assert_eq!(&high[first + 28..first + 32], &[false; 4]);
}

// RM §§11.1, 11.3.3–4. Measured voltages use the configured charge and discharge times.
#[test]
fn touch_response_table() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.set_touch_samples(1, &[(20, 32, 1650), (20, 40, 3300)])
        .unwrap();
    s.bus.access(0x40021018, 4, Some(512)).unwrap();
    for (off, v) in [(8, 1), (4, 1 << 24), (52, 1), (16, 1 << 3)] {
        s.bus.access(0x40012400 + off, 4, Some(v)).unwrap();
    }
    for (offset, expected) in [(8, 2048), (16, 4095)] {
        s.bus.access(0x4001243c, 4, Some(offset)).unwrap();
        s.bus.access(0x4001244c, 4, Some(5)).unwrap();
        s.run_until(s.now + 720).unwrap();
        assert_eq!(s.bus.access(0x4001244c, 4, None).unwrap(), expected);
    }
    assert!(s.bus.access(0x4001244c, 4, Some(6)).is_err());
}

// RM §22.1, PIOC §§3.4, 5.15–16. Restore while the first Manchester bit is on IO0.
#[test]
fn pioc_codec_resume() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    for (i, word) in [
        0u16, 0x2301, 0x28c0, 0x100c, 0x288f, 0x1008, 0x11, 0x0c, 0x2842, 0x1020, 0x14,
    ]
    .into_iter()
    .enumerate()
    {
        s.bus.ram[0x4000 + 2 * i..][..2].copy_from_slice(&word.to_le_bytes());
    }
    s.bus.access(0x40026c1c, 1, Some(5)).unwrap();
    s.run_until(55).unwrap();
    assert!(s.pad(PortId::C, 18).unwrap().high);
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 41u32;
    for _ in 0..10 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..1 + seed % 6 {
            s.step_one().unwrap();
        }
        r.run_until(s.now).unwrap();
        assert_eq!(s, r);
    }
    assert_eq!(s.bus.access(0x40026c20, 1, None).unwrap(), 0);
    for v in [4, 5] {
        s.bus.access(0x40026c1c, 1, Some(v)).unwrap();
    }
    s.run_until(s.now + 24).unwrap();
    assert_eq!(s.bus.access(0x40026c20, 1, None).unwrap(), 0x42);
}

// RM §22.1, PIOC §§4, 5.8, 5.12–16. Host words span independent SFRs.
#[test]
fn pioc_host_word_and_pull_up() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    let base = 0x40026c00;
    s.bus.access(base + 32, 4, Some(0x12345678)).unwrap();
    assert_eq!(s.bus.access(base + 34, 2, None).unwrap(), 0x1234);
    s.bus.access(base + 8, 1, Some(15)).unwrap();
    s.bus.access(base + 12, 1, Some(64)).unwrap();
    assert_eq!(s.bus.access(base + 12, 1, None).unwrap() & 0xe0, 64);
    for (i, w) in [0u16, 0x2304, 0x021e, 0x101d, 0x0c].into_iter().enumerate() {
        s.bus.ram[0x4000 + 2 * i..][..2].copy_from_slice(&w.to_le_bytes());
    }
    s.bus.access(base + 28, 4, Some(0x415a0005)).unwrap();
    s.run_until(50).unwrap();
    assert!(s.pad(PortId::C, 18).unwrap().high);
    assert_eq!(s.bus.access(base + 28, 4, None).unwrap(), 0x415a5a45);
    assert_eq!(s.bus.access(base + 28, 1, None).unwrap(), 5);
    s.bus.access(base + 29, 1, Some(0)).unwrap();
    assert_eq!(s.bus.access(base + 28, 1, None).unwrap(), 5);
}

// RM §22.1 and PIOC §3.2 identify a single program image. No mapping
// is given for alternate spaces or the generic RISC8B watchdog.
#[test]
fn pioc_unspecified_operations_report_the_instruction() {
    for op in [8u8, 9, 10, 11, 0x19, 0x1a, 0x1b] {
        let mut s = System::default();
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        s.bus.ram[0x4002] = op;
        s.bus.access(0x40026c1c, 1, Some(1)).unwrap();
        let err = s.run_until(24).unwrap_err();
        assert!(
            err.contains(if op < 12 { "CLRWDT" } else { "RCODE" }),
            "{err}"
        );
    }
}

// PIOC §3.2. DMA1 must not overwrite the active program image.
#[test]
fn pioc_rom_dma() {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.bus.ram[0] = 0xff;
    for (a, v) in [
        (0x40021014, 1),
        (0x4002000c, 1),
        (0x40020010, elf::SRAM),
        (0x40020014, elf::SRAM + 0x4000),
    ] {
        s.bus.access(a, 4, Some(v)).unwrap();
    }
    s.bus.access(0x40026c1c, 1, Some(1)).unwrap();
    s.bus.access(0x40020008, 4, Some(0x4001)).unwrap();
    s.run_until(100).unwrap();
    assert_eq!(s.bus.ram[0x4000], 0);
    assert_ne!(s.bus.access(0x40020000, 4, None).unwrap() & 8, 0);
}
