use essiun_core::time::Tick;
use essiun_stm32g071::system::Stm32g071System;
use proptest::prelude::*;

#[test]
fn chunking_equals_single_steps() {
    let mut a = Stm32g071System::new(None);
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[0x40..0x44].copy_from_slice(&[0x00, 0xbf, 0xfe, 0xe7]);
    a.bus_mut().load_flash(0, &image);
    a.reset().unwrap();
    let mut b = Stm32g071System::new(None);
    b.bus_mut().load_flash(0, &image);
    b.reset().unwrap();
    for _ in 0..30 {
        a.step_one();
    }
    b.run_until(Tick(7));
    b.run_until(Tick(21));
    b.run_until(Tick(30));
    assert_eq!(a.snapshot(), b.snapshot());
}

#[test]
fn zero_length_run_keeps_boundary_state() {
    let mut s = Stm32g071System::new(None);
    s.scs_mut()
        .scb
        .set_pending(essiun_cortex_m::v6m::scs::Exception::SysTick);
    let before = s.snapshot();
    s.run_until(Tick(0));
    assert_eq!(s.snapshot(), before);
}

proptest! {
    #[test]
    fn random_chunking_matches_step_one(chunks in prop::collection::vec(1u8..12,1..20), wait in any::<bool>()) {
        let mut image=vec![0xff;0x100];
        image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
        image[0x40..0x44].copy_from_slice(if wait {&[0x30,0xbf,0xfe,0xe7]}else{&[0x00,0xbf,0xfe,0xe7]});
        let build=||{let mut s=Stm32g071System::new(None);s.bus_mut().load_flash(0,&image);s.reset().unwrap();s};
        let mut a=build();let mut b=build();
        let limit:u64=chunks.iter().map(|x|*x as u64).sum();
        for _ in 0..limit {a.step_one();}
        let mut tick=0;
        for chunk in chunks {tick+=chunk as u64;b.run_until(Tick(tick))}
        prop_assert_eq!(a.snapshot(),b.snapshot());
    }
}

fn timer_machine(pwm: bool) -> Stm32g071System {
    use essiun_core::bus::BusAccessor;
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[0x40..0x44].copy_from_slice(&[0x00, 0xbf, 0xfe, 0xe7]);
    let mut s = Stm32g071System::new(None);
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    let b = s.bus_mut();
    if pwm {
        b.write32(&(), 0x4002_1034, 1).unwrap();
        b.write32(&(), 0x4002_103c, 1 << 1).unwrap();
        b.write32(&(), 0x5000_0020, 1 << 24).unwrap();
        b.write32(&(), 0x5000_0000, 2 << 12).unwrap();
        let tim = 0x4000_0400;
        b.write32(&(), tim + 0x2c, 3).unwrap();
        b.write32(&(), tim + 0x34, 2).unwrap();
        b.write32(&(), tim + 0x18, 6 << 4).unwrap();
        b.write32(&(), tim + 0x20, 1).unwrap();
        b.write32(&(), tim, 1).unwrap();
    } else {
        b.write32(&(), 0x4002_103c, 1 << 4).unwrap();
        let tim = 0x4000_1000;
        b.write32(&(), tim + 0x2c, 3).unwrap();
        b.write32(&(), tim + 0x0c, 1).unwrap();
        b.write32(&(), tim, 1).unwrap();
    }
    s
}

#[test]
fn continuous_adc_circular_dma_batch_equals_single_step() {
    use essiun_core::bus::BusAccessor;
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[0x40..0x44].copy_from_slice(&[0x00, 0xbf, 0xfe, 0xe7]);
    let build = || {
        let mut s = Stm32g071System::new(None);
        s.bus_mut().load_flash(0, &image);
        s.reset().unwrap();
        let b = s.bus_mut();
        b.write32(&(), 0x4002_1038, 1).unwrap();
        b.write32(&(), 0x4002_1040, 1 << 20).unwrap();
        b.write32(&(), 0x4001_2408, 1 << 28).unwrap();
        s
    };
    let mut a = build();
    let mut b = build();
    for _ in 0..321 {
        a.step_one();
    }
    b.run_until(Tick(321));
    for s in [&mut a, &mut b] {
        let bus = s.bus_mut();
        bus.set_analog_input(0, Some(1650));
        bus.write32(&(), 0x4001_2428, 1).unwrap();
        bus.write32(&(), 0x4001_240c, 0x2003).unwrap();
        bus.write32(&(), 0x4002_0800, 5).unwrap();
        bus.write32(&(), 0x4002_000c, 2).unwrap();
        bus.write32(&(), 0x4002_0010, 0x4001_2440).unwrap();
        bus.write32(&(), 0x4002_0014, 0x2000_0020).unwrap();
        bus.write32(&(), 0x4002_0008, 0x5a1).unwrap();
        bus.write32(&(), 0x4001_2408, 0x1000_0001).unwrap();
    }
    a.step_one();
    b.run_until(Tick(322));
    for s in [&mut a, &mut b] {
        s.bus_mut().write32(&(), 0x4001_2408, 0x1000_0005).unwrap();
    }
    for _ in 322..1000 {
        a.step_one();
    }
    b.run_until(Tick(600));
    b.run_until(Tick(1000));
    assert_eq!(a.snapshot(), b.snapshot());
}

#[test]
fn tim3_pwm_pad_edge_ticks_match_batched_execution() {
    use essiun_core::bus::BusAccessor;
    let mut steps = timer_machine(true);
    let mut batches = timer_machine(true);
    let mut step_edges = Vec::new();
    let mut previous = true;
    for tick in 1..=24 {
        steps.step_one();
        let level = steps.bus_mut().read32(&(), 0x5000_0010).unwrap() & (1 << 6) != 0;
        if level != previous {
            step_edges.push((tick, level));
            previous = level;
        }
    }
    let mut batch_edges = Vec::new();
    let mut previous = true;
    for tick in (2..=24).step_by(2) {
        batches.run_until(Tick(tick));
        let level = batches.bus_mut().read32(&(), 0x5000_0010).unwrap() & (1 << 6) != 0;
        if level != previous {
            batch_edges.push((tick, level));
            previous = level;
        }
    }
    assert_eq!(batch_edges, step_edges);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(8))]
    #[test]
    fn timer_update_and_pwm_chunking_matches_steps(chunks in prop::collection::vec(1u8..16, 2..8), pwm in any::<bool>()) {
        let mut steps = timer_machine(pwm);
        let mut batches = timer_machine(pwm);
        let limit: u64 = chunks.iter().map(|&x| u64::from(x)).sum();
        for _ in 0..limit { steps.step_one(); }
        let mut elapsed = 0;
        for chunk in chunks { elapsed += u64::from(chunk); batches.run_until(Tick(elapsed)); }
        prop_assert_eq!(steps.snapshot(), batches.snapshot());
    }
}

fn dma_systick_machine() -> Stm32g071System {
    use essiun_core::bus::BusAccessor;
    use essiun_stm32g071::dma_map;
    let mut s = Stm32g071System::new(None);
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[0x40..0x44].copy_from_slice(&[0x00, 0xbf, 0xfe, 0xe7]);
    image[15 * 4..15 * 4 + 4].copy_from_slice(&0x0800_0081u32.to_le_bytes());
    image[0x80..0x82].copy_from_slice(&[0x70, 0x47]);
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    let b = s.bus_mut();
    b.write32(&(), 0x4002_1034, 1).unwrap();
    b.write32(&(), 0x4002_1038, 1).unwrap();
    b.write32(&(), 0x4002_103c, 1 << 17).unwrap();
    b.write32(&(), 0x5000_0000, 0xebff_ffef).unwrap();
    b.write32(&(), 0x5000_0020, 1 << 8).unwrap();
    b.write32(&(), 0x4000_440c, 16).unwrap();
    b.write32(&(), 0x4000_4408, 1 << 7).unwrap();
    b.write32(&(), 0x4000_4400, 1 | 1 << 3).unwrap();
    b.load_sram(0, b"AB");
    b.write32(&(), 0x4002_0800, dma_map::USART2_TX as u32)
        .unwrap();
    b.write32(&(), 0x4002_0010, 0x4000_4428).unwrap();
    b.write32(&(), 0x4002_0014, 0x2000_0000).unwrap();
    b.write32(&(), 0x4002_000c, 2).unwrap();
    b.write32(&(), 0x4002_0008, 1 | 1 << 4 | 1 << 7).unwrap();
    s.scs_mut().write(0xe000_e014, 31, 0);
    s.scs_mut().write(0xe000_e010, 7, 0);
    s
}

#[test]
fn completed_dma_does_not_force_one_tick_batches() {
    use essiun_core::bus::BusAccessor;
    let mut tx = dma_systick_machine();
    tx.scs_mut().write(0xe000_e010, 0, 0);
    tx.run_until(Tick(100_000));
    assert_eq!(tx.bus().dma.read(0x0c), 0);
    assert_ne!(tx.bus().dma.read(8) & 1, 0);
    assert!(tx.batch_exits() < 20, "TX exits: {}", tx.batch_exits());

    let mut mem = dma_systick_machine();
    mem.scs_mut().write(0xe000_e010, 0, 0);
    let b = mem.bus_mut();
    b.write32(&(), 0x4002_0008, 0).unwrap();
    b.write32(&(), 0x4002_0004, 0xf).unwrap();
    b.write32(&(), 0x4002_0010, 0x2000_0010).unwrap();
    b.write32(&(), 0x4002_0008, 1 | 1 << 14 | 1 << 7).unwrap();
    mem.run_until(Tick(100_000));
    assert_eq!(mem.bus().dma.read(0x0c), 0);
    assert_ne!(mem.bus().dma.read(8) & 1, 0);
    assert!(
        mem.batch_exits() < 20,
        "MEM2MEM exits: {}",
        mem.batch_exits()
    );
}

#[test]
fn usart_dma_and_systick_boundaries_match_chunks() {
    let mut a = dma_systick_machine();
    let mut b = dma_systick_machine();
    for _ in 0..500 {
        a.step_one();
    }
    for limit in [7, 31, 63, 128, 250, 500] {
        b.run_until(Tick(limit))
    }
    assert_eq!(a.snapshot(), b.snapshot());
    assert_eq!(
        a.bus_mut()
            .take_tx_on_pin(essiun_stm32g071::gpio::PortId::A, 2),
        b.bus_mut()
            .take_tx_on_pin(essiun_stm32g071::gpio::PortId::A, 2)
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(6))]
    #[test]
    fn dma_systick_random_chunking(chunks in prop::collection::vec(1u8..25, 2..10)) {
        let mut steps = dma_systick_machine();
        let mut batches = dma_systick_machine();
        let limit: u64 = chunks.iter().map(|&x| u64::from(x)).sum();
        for _ in 0..limit { steps.step_one(); }
        let mut elapsed = 0;
        for chunk in chunks { elapsed += u64::from(chunk); batches.run_until(Tick(elapsed)); }
        prop_assert_eq!(steps.snapshot(), batches.snapshot());
        prop_assert_eq!(steps.bus_mut().take_tx_on_pin(essiun_stm32g071::gpio::PortId::A, 2),
            batches.bus_mut().take_tx_on_pin(essiun_stm32g071::gpio::PortId::A, 2));
    }
}

#[test]
fn cached_sram_code_is_invalidated_after_host_and_cpu_writes() {
    let mut s = Stm32g071System::new(None);
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x2000_0001u32.to_le_bytes());
    s.bus_mut().load_flash(0, &image);
    s.bus_mut().load_sram(0, &[1, 0x20, 0xfe, 0xe7]);
    s.reset().unwrap();
    s.step_one();
    assert_eq!(s.cpu().r[0], 1);
    s.bus_mut().load_sram(0, &[2, 0x20]);
    s.cpu_mut().pc = 0x2000_0000;
    s.step_one();
    assert_eq!(s.cpu().r[0], 2);
    use essiun_core::bus::BusAccessor;
    s.bus_mut().write16(&(), 0x2000_0000, 0x2003).unwrap();
    s.cpu_mut().pc = 0x2000_0000;
    s.step_one();
    assert_eq!(s.cpu().r[0], 3);
}

#[test]
fn cpu_store_replaces_cached_sram_instruction_inside_batch() {
    let mut s = Stm32g071System::new(None);
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x2000_0001u32.to_le_bytes());
    s.bus_mut().load_flash(0, &image);
    s.bus_mut().load_sram(0, &[1, 0x20, 0x11, 0x80, 0xfc, 0xe7]);
    s.reset().unwrap();
    s.step_one();
    s.cpu_mut().r[1] = 0x2003;
    s.cpu_mut().r[2] = 0x2000_0000;
    s.cpu_mut().pc = 0x2000_0002;
    s.run_until(Tick(s.current_tick().0 + 3));
    assert_eq!(s.cpu().r[0], 3);
    assert_eq!(s.batch_exits(), 1);
}

#[test]
fn cpu_store_to_second_halfword_invalidates_cached_bl() {
    let mut s = Stm32g071System::new(None);
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x2000_0001u32.to_le_bytes());
    s.bus_mut().load_flash(0, &image);
    s.bus_mut().load_sram(
        0,
        &[0x00, 0xf0, 0x00, 0xf8, 0x01, 0x20, 0x11, 0x80, 0xfa, 0xe7],
    );
    s.reset().unwrap();
    s.step_one();
    assert_eq!(s.cpu().pc, 0x2000_0004);
    s.cpu_mut().r[1] = 0xf801;
    s.cpu_mut().r[2] = 0x2000_0002;
    s.cpu_mut().pc = 0x2000_0006;
    s.run_until(Tick(s.current_tick().0 + 3));
    assert_eq!(s.cpu().pc, 0x2000_0006);
    assert_eq!(s.batch_exits(), 1);
}

#[test]
fn dma_mem2mem_replaces_cached_sram_instruction() {
    use essiun_core::bus::BusAccessor;
    let mut s = Stm32g071System::new(None);
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x2000_0001u32.to_le_bytes());
    s.bus_mut().load_flash(0, &image);
    s.bus_mut().load_sram(0, &[1, 0x20, 0xfe, 0xe7, 3, 0x20]);
    s.reset().unwrap();
    s.step_one();
    let b = s.bus_mut();
    b.write32(&(), 0x4002_1038, 1).unwrap();
    b.write32(&(), 0x4002_0010, 0x2000_0004).unwrap();
    b.write32(&(), 0x4002_0014, 0x2000_0000).unwrap();
    b.write32(&(), 0x4002_000c, 2).unwrap();
    b.write32(&(), 0x4002_0008, 1 | 1 << 6 | 1 << 7 | 1 << 14)
        .unwrap();
    s.run_until(Tick(s.current_tick().0 + 4));
    assert_eq!(s.bus_mut().read16(&(), 0x2000_0000).unwrap(), 0x2003);
    s.cpu_mut().pc = 0x2000_0000;
    s.step_one();
    assert_eq!(s.cpu().r[0], 3);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(8))]
    #[test]
    fn interrupt_sleep_and_sram_chunking(scenario in 0u8..4, chunks in prop::collection::vec(1u8..20, 2..10)) {
        let build = || {
            let mut s = Stm32g071System::new(None);
            let mut image = vec![0xff; 0x200];
            image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
            let reset = if scenario == 3 { 0x2000_0001u32 } else { 0x0800_0041u32 };
            image[4..8].copy_from_slice(&reset.to_le_bytes());
            image[0x40..0x46].copy_from_slice(match scenario {
                1 => &[0x30, 0xbf, 0xfe, 0xe7, 0, 0],
                2 => &[0x00, 0xdf, 0x00, 0xbf, 0xfe, 0xe7],
                _ => &[0x00, 0xbf, 0xfe, 0xe7, 0, 0],
            });
            for vector in [11, 14, 15, 44] {
                image[vector*4..vector*4+4].copy_from_slice(&0x0800_0081u32.to_le_bytes());
            }
            image[0x80..0x82].copy_from_slice(&[0x70, 0x47]);
            if scenario == 0 {
                for (i, insn) in [0x4802u16, 0x2141, 0x6281, 0x2109, 0x6001, 0x4770].iter().enumerate() {
                    image[0x80+i*2..0x82+i*2].copy_from_slice(&insn.to_le_bytes());
                }
                image[0x8c..0x90].copy_from_slice(&0x4000_4400u32.to_le_bytes());
            }
            s.bus_mut().load_flash(0, &image);
            if scenario == 3 { s.bus_mut().load_sram(0, &[0x05, 0x20, 0xfe, 0xe7]); }
            s.reset().unwrap();
            match scenario {
                0 => {
                    use essiun_core::bus::BusAccessor;
                    s.scs_mut().write(0xe000_e100, 1 << 28, 0);
                    s.bus_mut().write32(&(), 0x4002_1034, 1).unwrap();
                    s.bus_mut().write32(&(), 0x4002_103c, 1 << 17).unwrap();
                    s.bus_mut().write32(&(), 0x5000_0000, 0xebff_ffef).unwrap();
                    s.bus_mut().write32(&(), 0x5000_0020, 1 << 8).unwrap();
                    s.bus_mut().write32(&(), 0x4000_440c, 16).unwrap();
                    s.bus_mut().write32(&(), 0x4000_4400, 1 | 1 << 3 | 1 << 7).unwrap();
                }
                1 => {
                    s.scs_mut().write(0xe000_e014, 7, 0);
                    s.scs_mut().write(0xe000_e010, 7, 0);
                }
                2 => { s.scs_mut().write(0xe000_ed04, 1 << 28, 0); }
                _ => {}
            }
            s
        };
        let mut steps = build();
        let mut batches = build();
        let limit: u64 = chunks.iter().map(|&x| u64::from(x)).sum();
        for _ in 0..limit { steps.step_one(); }
        let mut elapsed = 0;
        for chunk in chunks { elapsed += u64::from(chunk); batches.run_until(Tick(elapsed)); }
        prop_assert_eq!(steps.snapshot(), batches.snapshot());
    }
}

fn protected_machine() -> Stm32g071System {
    let mut s = Stm32g071System::new(None);
    let flash = 0x0800_0000;
    for (n, offset) in [(3, 0x80), (11, 0x90), (15, 0xa0)] {
        s.bus_mut()
            .load_flash(n * 4, &(flash + offset + 1u32).to_le_bytes());
    }
    let mut code = |offset, ops: &[u16]| {
        s.bus_mut().load_flash(
            offset,
            &ops.iter()
                .flat_map(|op| op.to_le_bytes())
                .collect::<Vec<_>>(),
        )
    };
    // The first PPB store and MSR must each end their batch.
    code(
        0x40,
        &[
            0x601a, 0xf380, 0x8814, 0x6008, 0x680a, 0xb404, 0xbc04, 0xdf00, 0x6822, 0xe7f8,
        ],
    );
    // R5-R7 count HardFault, SVC and SysTick. HardFault must skip the denied load.
    code(0x80, &[0x9806, 0x3002, 0x9006, 0x3501, 0x4770]);
    code(0x90, &[0x3601, 0x4770]);
    code(0xa0, &[0x3701, 0x4770]);
    s.cpu_mut().pc = flash + 0x40;
    s.cpu_mut().sp_main = 0x2000_0100;
    s.cpu_mut().r[..5].copy_from_slice(&[1, 0x2000_0000, 5, 0xe000_ed94, 0x2000_0200]);
    for base in [flash | 16, 0x2000_0011] {
        s.cpu_write32(0xe000_ed9c, base).unwrap();
        s.cpu_write32(0xe000_eda0, 0x0300_000f).unwrap();
    }
    s.cpu_write32(0xe000_e014, 37).unwrap();
    s.cpu_write32(0xe000_e010, 7).unwrap();
    s
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn protected_batches_match_steps(chunks in prop::collection::vec(4u64..80, 16..32)) {
        use essiun_core::state::SaveState;
        let mut steps = protected_machine();
        let mut batches = protected_machine();
        for chunk in chunks {
            for _ in 0..chunk {
                prop_assert!(steps.step_one(), "{:?}", steps.halt_reason());
            }
            batches.run_until(steps.current_tick());
            prop_assert!(steps.snapshot() == batches.snapshot(), "tick {:?}", steps.current_tick());
        }
        prop_assert!(steps.save_state().unwrap() == batches.save_state().unwrap());
        prop_assert_eq!(batches.cpu().control & 1, 1);
        prop_assert!(batches.cpu().r[5..8].iter().all(|&n| n > 0));
        prop_assert!(batches.batched_ticks() * 10 > batches.current_tick().0 * 9);
    }
}

const SRAM: u32 = 0x2000_0000;
const MPU_CTRL: u32 = 0xe000_ed94;

fn checked_compare(mut steps: Stm32g071System, chunks: &[u64]) -> Stm32g071System {
    use essiun_core::state::SaveState;
    let mut batch = steps.fork().unwrap();
    for &chunk in chunks {
        let end = Tick(steps.current_tick().0 + chunk);
        while steps.current_tick() < end && !steps.is_halted() {
            steps.step_one();
        }
        batch.run_until(end);
        assert!(steps.snapshot() == batch.snapshot(), "snapshot at {end:?}");
        assert!(
            steps.save_state().unwrap() == batch.save_state().unwrap(),
            "state at {end:?}"
        );
        if batch.is_halted() {
            break;
        }
    }
    assert!(batch.batched_ticks() > 0);
    batch
}

fn sram_guest(code: &[u16]) -> Stm32g071System {
    let mut s = Stm32g071System::new(None);
    s.bus_mut().load_sram(
        0,
        &code
            .iter()
            .flat_map(|op| op.to_le_bytes())
            .collect::<Vec<_>>(),
    );
    s.cpu_mut().pc = SRAM;
    s.cpu_mut().sp_main = SRAM + 0x400;
    s
}

#[test]
fn checked_batch_invalidates_patched_instruction() {
    for user in [false, true] {
        for (code, patch, offset) in [
            (&[0x2001, 0x8011, 0xe7fc][..], 0x2003, 0),
            (&[0xf000, 0xf800, 0x8011, 0xe7fb][..], 0xf801, 2),
        ] {
            // Both visits to the patched PC must share one decode cache and one batch.
            let mut s = sram_guest(code);
            s.cpu_mut().r[1] = patch;
            s.cpu_mut().r[2] = SRAM + offset;
            if user {
                s.cpu_mut().control = 1;
            } else {
                s.cpu_write32(MPU_CTRL, 5).unwrap();
            }
            let batch = checked_compare(s, &[4]);
            assert_eq!(batch.batch_exits(), 1);
            assert_eq!(batch.batched_ticks(), 4);
            if offset == 0 {
                assert_eq!(batch.cpu().r[0], 3);
            } else {
                assert_eq!(batch.cpu().pc, SRAM + 6);
            }
        }
    }
}

fn mpu_guest(code: &[u16], handlers: &[(usize, &[u16])]) -> Stm32g071System {
    let mut s = sram_guest(code);
    for &(number, body) in handlers {
        let offset = number * 16;
        s.bus_mut().load_sram(
            0x100 + number * 4,
            &(SRAM + offset as u32 + 1).to_le_bytes(),
        );
        s.bus_mut().load_sram(
            offset,
            &body
                .iter()
                .flat_map(|op| op.to_le_bytes())
                .collect::<Vec<_>>(),
        );
    }
    // Region zero keeps code, vectors and stack accessible even with HFNMIENA.
    s.cpu_write32(0xe000_ed08, SRAM + 0x100).unwrap();
    s.cpu_write32(MPU_CTRL + 8, SRAM).unwrap();
    s.cpu_write32(MPU_CTRL + 12, 0x0300_0013).unwrap();
    s.cpu_write32(MPU_CTRL, 1).unwrap();
    s
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn checked_sleep_until_systick(chunks in prop::collection::vec(16u64..80, 6..12)) {
        for sleep in [0xbf30, 0xbf20] {
            let mut s = mpu_guest(&[sleep, 0x3601, 0xe7fc], &[(15, &[0x3701, 0x4770])]);
            s.cpu_write32(0xe000_e014, 37).unwrap();
            s.cpu_write32(0xe000_e010, 7).unwrap();
            s.cpu_mut().control = 1;
            let batch = checked_compare(s, &chunks);
            prop_assert!(!batch.is_halted());
            prop_assert!(batch.sleep_ff_ticks() > 0);
            prop_assert!(batch.cpu().r[7] > 1);
            prop_assert!(batch.cpu().r[6] > 0);
        }
    }

    #[test]
    fn checked_random_protection(
        region in 1u32..8,
        aps in prop::array::uniform2(prop::sample::select(vec![0u32, 1, 2, 3, 5, 6, 7])),
        srds in any::<[u8; 2]>(),
        sub in 0u32..8,
        hfnmi in any::<bool>(),
        user in any::<bool>(),
        halt in any::<bool>(),
        first in 1u64..6,
        chunks in prop::collection::vec(8u64..40, 6..12),
    ) {
        use essiun_core::board::FaultPolicy;
        // SVC can rewrite the overlay even from unprivileged Thread mode.
        // R6 is outside region zero so even a permissive overlay must fault.
        // Each call programs the other of two attributes; R8 and R9 keep the
        // difference and the next value because the exception frame restores R0-R3.
        let svc = [
            0x6041, 0x6082, 0x464b, 0x60c3, 0x4642, 0x4053, 0x4699, 0x6004, 0x3701, 0x4770,
        ];
        let skip = [0x9806, 0x3002, 0x9006, 0x4770];
        let mut s = mpu_guest(&[0xdf00, 0x6028, 0x6830, 0xe7fb], &[(3, &skip), (11, &svc)]);
        let attr = |i: usize| aps[i] << 24 | u32::from(srds[i]) << 8 | 15;
        let base = SRAM + 0x200;
        s.cpu_mut().r[..7].copy_from_slice(&[
            MPU_CTRL, region, base, 0, 1 | u32::from(hfnmi) << 1, base + sub * 32, SRAM + 0x400,
        ]);
        s.cpu_mut().r[8] = attr(0) ^ attr(1);
        s.cpu_mut().r[9] = attr(0);
        s.cpu_mut().control = user as u8;
        s.set_fault_policy(if halt { FaultPolicy::HaltBeforeDelivery } else { FaultPolicy::Deliver });
        let mut windows = vec![first];
        windows.extend(chunks);
        let batch = checked_compare(s, &windows);
        prop_assert_eq!(batch.is_halted(), halt);
        prop_assert_eq!(batch.peek(MPU_CTRL + 4, 4), Some(region));
        let programmed = batch.peek(MPU_CTRL + 12, 4).unwrap();
        prop_assert!((0..2).any(|i| programmed == attr(i)));
        prop_assert_eq!(batch.peek(MPU_CTRL, 4), Some(1 | u32::from(hfnmi) << 1));
        if !halt {
            prop_assert!(batch.cpu().r[7] > 1);
        }
    }
}

#[test]
fn checked_halt_after_nop() {
    let mut s = mpu_guest(&[0xbf00, 0x6808], &[]);
    s.cpu_mut().r[1] = SRAM + 0x400;
    s.set_fault_policy(essiun_core::board::FaultPolicy::HaltBeforeDelivery);
    let batch = checked_compare(s, &[2]);
    assert!(batch.is_halted());
}

#[test]
fn cache_alias_and_patch_with_systick_match_steps() {
    use essiun_cortex_m::v6m::decode_cache::ENTRIES;

    const PATCH: usize = 5_000;
    // The two B encodings share a slot. The far branch must skip one extra halfword.
    let mut code = vec![0x3301u16; PATCH];
    code[..2].copy_from_slice(&[0xe000, 0xde00]);
    // ADDS r4,#1 becomes ADDS r4,#2 after the first visit.
    code.extend([0x3401, 0x8011, 0x4730]);
    code.resize(ENTRIES, 0xde00);
    code.extend([0xe001, 0xde00, 0xde00, 0x3701, 0x4700]);

    let mut sys = sram_guest(&code);
    sys.cpu_mut().sp_main = SRAM + 0x9000;
    sys.cpu_mut().r[..3].copy_from_slice(&[SRAM | 1, 0x3402, SRAM + 2 * PATCH as u32]);
    sys.cpu_mut().r[6] = (SRAM + 2 * ENTRIES as u32) | 1;
    sys.bus_mut().load_flash(60, &0x0800_0041u32.to_le_bytes());
    sys.bus_mut().load_flash(64, &[1, 0x35, 0x70, 0x47]); // SysTick counts in r5
    sys.cpu_write32(0xe000_e014, 4095).unwrap();
    sys.cpu_write32(0xe000_e010, 7).unwrap();

    let batch = checked_compare(sys, &[4095, 1, 11_904]);
    assert!(batch.batched_ticks() > 15_000);
    assert_eq!(batch.cpu().r[4], 5);
    assert_eq!(batch.cpu().r[5], 3);
    assert_eq!(batch.cpu().r[7], 3);
}
