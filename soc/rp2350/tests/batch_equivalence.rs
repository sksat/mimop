//! Run-until must agree with the single-tick reference at dense boundaries.
//! These cases cover CPU-only stretches and the paths that must interrupt them.

use essiun_core::time::Tick;
use essiun_rp_common::write_kind::WriteKind;
use essiun_rp2350::snapshot::SnapshotRecorder;
use essiun_rp2350::system::{CpuCore, Rp2350System};

fn parked_loop() -> Rp2350System {
    let mut sys = Rp2350System::new();
    let pc = 0x2000_0000;
    sys.bus.sram_mut().load(pc, &0xE7FEu16.to_le_bytes());
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!()
    };
    state.reg.pc = pc;
    state.reg.sp_main = 0x2008_0000;
    sys
}

fn compare(mut reference: Rp2350System, mut candidate: Rp2350System) {
    for target in [
        1, 2, 3, 7, 31, 64, 65, 127, 128, 255, 512, 1024, 3000, 6000, 10_000, 15_000,
    ] {
        while reference.current_tick().0 < target && !reference.is_halted() {
            reference.step_one();
        }
        candidate.run_until(Tick(target));
        let mut a = SnapshotRecorder::new();
        let mut b = SnapshotRecorder::new();
        let probes = [0x2000_0000, 0x2000_0100, 0x2000_0200];
        a.capture_with_probes(&reference, "state", &probes);
        b.capture_with_probes(&candidate, "state", &probes);
        assert_eq!(
            format!("{:?}", a.all()),
            format!("{:?}", b.all()),
            "tick {target}"
        );
        for i in 0..2 {
            assert_eq!(
                reference.nvic0.pending_word(i),
                candidate.nvic0.pending_word(i)
            );
            assert_eq!(
                reference.nvic1.pending_word(i),
                candidate.nvic1.pending_word(i)
            );
        }
        assert_eq!(
            reference.periph.timer0.read(reference.current_tick(), 0x48),
            candidate.periph.timer0.read(candidate.current_tick(), 0x48)
        );
        for (left, right) in [
            (
                format!("{:?}", reference.periph.sio),
                format!("{:?}", candidate.periph.sio),
            ),
            (
                format!("{:?}", reference.periph.uart0),
                format!("{:?}", candidate.periph.uart0),
            ),
            (
                format!("{:?}", reference.periph.uart1),
                format!("{:?}", candidate.periph.uart1),
            ),
            (
                format!("{:?}", reference.periph.timer0),
                format!("{:?}", candidate.periph.timer0),
            ),
            (
                format!("{:?}", reference.periph.timer1),
                format!("{:?}", candidate.periph.timer1),
            ),
            (
                format!("{:?}", reference.scs0),
                format!("{:?}", candidate.scs0),
            ),
            (
                format!("{:?}", reference.nvic0),
                format!("{:?}", candidate.nvic0),
            ),
            (
                format!("{:?}", reference.mpu0),
                format!("{:?}", candidate.mpu0),
            ),
        ] {
            assert_eq!(left, right, "tick {target}");
        }
        let sram = reference.bus.sram();
        let other_sram = candidate.bus.sram();
        for offset in (0..sram.size()).step_by(4) {
            let addr = sram.base() + offset as u32;
            assert_eq!(
                sram.read32(addr),
                other_sram.read32(addr),
                "tick {target}, addr {addr:#x}"
            );
        }
    }
}

/// Recreate the optimized system at every tick so each `run_until` call can
/// actually batch. Compare its state with a continuously stepped reference.
fn compare_every_tick(make: impl Fn() -> Rp2350System) {
    let mut reference = make();
    for tick in 1..=256 {
        reference.step_one();
        let mut candidate = make();
        candidate.run_until(Tick(tick));
        let mut a = SnapshotRecorder::new();
        let mut b = SnapshotRecorder::new();
        a.capture_with_probes(&reference, "state", &[0x2000_0100, 0x2000_0200]);
        b.capture_with_probes(&candidate, "state", &[0x2000_0100, 0x2000_0200]);
        assert_eq!(
            format!("{:?}", a.all()),
            format!("{:?}", b.all()),
            "tick {tick}"
        );
        assert_eq!(
            format!("{:?}", reference.scs0),
            format!("{:?}", candidate.scs0)
        );
        assert_eq!(
            format!("{:?}", reference.periph.timer0),
            format!("{:?}", candidate.periph.timer0)
        );
    }
}

#[test]
fn cpu_only_and_mmio_firmware() {
    compare(parked_loop(), parked_loop());
    compare_every_tick(parked_loop);
    for name in ["blink_sio", "gpioc_ops", "fault_f3"] {
        let Some(elf) = essiun_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), name)
        else {
            continue;
        };
        let mut a = Rp2350System::new();
        let mut b = Rp2350System::new();
        a.load_elf(&elf).unwrap();
        b.load_elf(&elf).unwrap();
        compare(a, b);
        compare_every_tick(|| {
            let mut sys = Rp2350System::new();
            sys.load_elf(&elf).unwrap();
            sys
        });
    }
}

#[test]
fn irq_firmware_and_active_dma_pio() {
    if let Some(elf) = essiun_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "wfi_f3")
    {
        let mut a = Rp2350System::new();
        let mut b = Rp2350System::new();
        a.load_elf(&elf).unwrap();
        b.load_elf(&elf).unwrap();
        compare(a, b);
        compare_every_tick(|| {
            let mut sys = Rp2350System::new();
            sys.load_elf(&elf).unwrap();
            sys
        });
    }
    compare(active_dma_pio(), active_dma_pio());
    compare_every_tick(active_dma_pio);
}

fn active_dma_pio() -> Rp2350System {
    let mut sys = parked_loop();
    sys.bus.sram_mut().load(0x2000_0100, &42u32.to_le_bytes());
    sys.dma.write_reg(0, 0x2000_0100, WriteKind::Normal);
    sys.dma.write_reg(4, 0x2000_0200, WriteKind::Normal);
    sys.dma.write_reg(8, 1, WriteKind::Normal);
    sys.dma.write_reg(12, 1 | (0x3f << 15), WriteKind::Normal);
    sys.periph.pio0.instr_mem[0] = 0;
    sys.periph.pio0.set_ctrl(1, Tick(0));
    sys
}

#[test]
fn dual_core_keeps_tick_order() {
    compare(dual_core_loop(), dual_core_loop());
    compare_every_tick(dual_core_loop);
}

fn dual_core_loop() -> Rp2350System {
    let mut sys = parked_loop();
    sys.launch_core1(0x2000_0000, 0x2007_0000, 0x2000_2000);
    sys
}

fn booting_dual_core() -> Rp2350System {
    let mut sys = Rp2350System::new();
    sys.bus
        .sram_mut()
        .load(0x2000_3000, &0xE7FEu16.to_le_bytes());
    sys.bus
        .sram_mut()
        .load(0x2000_2004, &0x2000_3001u32.to_le_bytes());
    let prog: [u16; 13] = [
        0x6001, 0x6839, 0x6002, 0x683A, 0x6003, 0x683B, 0x6004, 0x683C, 0x6005, 0x683D, 0x6006,
        0x683E, 0xE7FE,
    ];
    let bytes: Vec<u8> = prog.iter().flat_map(|hw| hw.to_le_bytes()).collect();
    sys.bus.sram_mut().load(0x2000_0000, &bytes);
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!()
    };
    state.reg.pc = 0x2000_0000;
    state.reg.sp_main = 0x2008_0000;
    state.reg.r[0] = 0xD000_0054;
    state.reg.r[7] = 0xD000_0058;
    state.reg.r[1..=6].copy_from_slice(&[0, 0, 1, 0x2000_2000, 0x2007_8000, 0x2000_3001]);
    sys
}

#[test]
fn core1_launch_from_fifo_stays_on_same_tick() {
    let mut probe = booting_dual_core();
    for _ in 0..11 {
        probe.step_one();
    }
    assert!(probe.core1_is_running());
    compare_every_tick(booting_dual_core);
    compare(booting_dual_core(), booting_dual_core());
}

fn last_boot_word() -> Rp2350System {
    let mut sys = Rp2350System::new();
    sys.bus
        .sram_mut()
        .load(0x2000_3000, &[0x01, 0x30, 0xFD, 0xE7]);
    sys.bus
        .sram_mut()
        .load(0x2000_2004, &0x2000_3001u32.to_le_bytes());
    for word in [0, 0, 1, 0x2000_2000, 0x2007_8000] {
        sys.dispatch_sio_fifo_write_for_test(0, word);
        sys.periph.sio.fifo.read_rd(0);
    }
    sys.bus
        .sram_mut()
        .load(0x2000_0000, &[0x01, 0x60, 0xFE, 0xE7]);
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!()
    };
    state.reg.pc = 0x2000_0000;
    state.reg.sp_main = 0x2008_0000;
    state.reg.r[0] = 0xD000_0054;
    state.reg.r[1] = 0x2000_3001;
    sys
}

#[test]
fn final_fifo_word_launches_core1_during_a_batch() {
    compare_every_tick(last_boot_word);
}

#[test]
fn paced_uart_arrival_interrupts_cpu_only_window() {
    let mut a = parked_loop();
    let mut b = parked_loop();
    for sys in [&mut a, &mut b] {
        sys.set_uart_rx_baud_override(0, Some(115_200));
        sys.push_uart_rx_paced(0, b'X');
    }
    compare(a, b);
}
