use mimop::state::SaveState;
use mimop::time::Tick;
use mimop_rp2350::leniency::Leniency;
use mimop_rp2350::scs::scr::{SEVONPEND, SLEEPDEEP, SLEEPONEXIT};
use mimop_rp2350::system::{CpuCore, Rp2350System};

const WFE: u16 = 0xbf20;
const SCR: u32 = 0xd10;
const ICSR: u32 = 0xd04;

fn machine(core: usize, program: &[u16]) -> Rp2350System {
    let mut s = Rp2350System::new();
    for id in 0..2 {
        let pc = 0x2000_0000 + id as u32 * 0x100;
        let code = if id == core { program } else { &[WFE, 0xe7fe] };
        let bytes: Vec<_> = code.iter().flat_map(|op| op.to_le_bytes()).collect();
        s.bus.sram_mut().load(pc, &bytes);
        if id == 1 {
            s.launch_core1(pc | 1, 0x2003_0000, 0x2000_1000);
        }
        let cpu = cpu(&mut s, id);
        cpu.reg.set_pc(pc);
        cpu.reg.primask = true;
        cpu.reg.r[0] = 0xe000_e200;
        cpu.reg.r[1] = 1;
    }
    s
}

fn nvic(s: &mut Rp2350System, core: usize) -> &mut mimop_rp2350::nvic::Nvic {
    if core == 0 {
        &mut s.nvic0
    } else {
        &mut s.nvic1
    }
}

#[test]
fn sevonpend_is_local_and_independent_of_enable_and_primask() {
    for core in 0..2 {
        for enabled in [false, true] {
            for sev in [false, true] {
                for asleep in [false, true] {
                    let mut s = machine(core, &[if asleep { WFE } else { 0xbf00 }, WFE, WFE]);
                    scs(&mut s, core).eppb_write(8, 1); // Table 371 LIGHT_SLEEP
                    if sev {
                        let scs = if core == 0 { &mut s.scs0 } else { &mut s.scs1 };
                        scs.write(SCR, SEVONPEND);
                    }
                    if enabled {
                        nvic(&mut s, core).write_reg(0x100, 1);
                    }
                    if asleep {
                        assert!(s.step_one());
                        assert!(s.is_wfe_sleeping(core));
                    }
                    nvic(&mut s, core).set_pending(0);
                    assert!(s.step_one());
                    assert_eq!(s.event_register(core), sev);
                    assert!(s.is_wfe_sleeping(1 - core));
                    assert!(!s.event_register(1 - core));
                    assert_eq!(s.is_wfe_sleeping(core), asleep && !sev);
                    if sev {
                        assert!(!s.is_wfe_sleeping(core));
                        assert!(s.step_one());
                        assert!(!s.event_register(core) && !s.is_wfe_sleeping(core));
                        assert!(s.step_one());
                        assert!(s.is_wfe_sleeping(core));
                    }
                }
            }
        }
    }
}

#[test]
fn asserted_level_needs_icpr_for_a_second_event() {
    let mut s = machine(0, &[WFE, WFE, WFE, 0xe7fe]);
    s.scs0.eppb_write(8, 1); // Table 371 LIGHT_SLEEP
    s.scs0.write(SCR, SEVONPEND);
    s.periph.timer0.write(Tick(0), 0x40, 1);
    s.periph.timer0.write(Tick(0), 0x44, 1);
    assert!(s.step_one());
    assert!(s.event_register(0));
    assert!(s.step_one());
    assert!(s.step_one());
    assert!(s.is_wfe_sleeping(0));
    s.nvic0.write_reg(0x280, 1);
    assert!(s.step_one());
    assert!(s.event_register(0) && !s.is_wfe_sleeping(0));
}

#[test]
fn active_and_old_pending_bits_do_not_generate_events() {
    let mut s = machine(0, &[WFE]);
    s.nvic0.set_pending(0);
    assert!(s.step_one());
    s.scs0.write(SCR, SEVONPEND);
    s.nvic0.set_active(1);
    s.nvic0.write_reg(0x200, 3);
    assert!(s.step_one());
    assert!(!s.event_register(0) && s.is_wfe_sleeping(0));
}

#[test]
fn async_system_exceptions_only() {
    for bit in [31, 28, 26, 15] {
        let mut s = machine(0, &[0xbf00]);
        s.scs0.write(SCR, SEVONPEND);
        if bit == 15 {
            s.scs0.write(0xd24, 1 << bit);
        } else {
            s.scs0.write(ICSR, 1 << bit);
            // Exception entry would itself set the event register.
            if bit == 31 {
                s.scs0.set_nmi_pending(false);
            }
        }
        assert!(s.step_one());
        assert_eq!(s.event_register(0), bit != 15, "bit {bit}");
    }
}

#[test]
fn sevonpend_leaves_wfi_asleep() {
    let mut s = machine(0, &[0xbf30]);
    s.scs0.write(SCR, SEVONPEND);
    assert!(s.step_one());
    s.nvic0.set_pending(0);
    assert!(s.step_one());
    assert!(s.is_wfi_sleeping(0) && s.event_register(0));
}

#[test]
fn ispr_store_immediately_before_wfe() {
    let mut s = machine(0, &[0x6001, WFE, WFE]);
    s.scs0.write(SCR, SEVONPEND);
    assert!(s.step_one());
    assert!(s.step_one());
    assert!(!s.is_wfe_sleeping(0));
    assert!(s.step_one());
    assert!(s.is_wfe_sleeping(0));
}

#[test]
fn restore_preserves_unconsumed_edges() {
    let mut s = machine(0, &[WFE]);
    s.scs0.write(SCR, SEVONPEND);
    s.scs1.write(SCR, SEVONPEND);
    s.nvic0.set_pending(32);
    s.scs1.set_pendsv(true);
    s.scs1.set_pendsv(false);
    let mut restored = Rp2350System::new();
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    assert!(restored.step_one());
    assert!(restored.event_register(0) && restored.event_register(1));
}

fn cpu(s: &mut Rp2350System, core: usize) -> &mut mimop_rp2350::cpu::CpuState {
    let CpuCore::Arm(cpu) = (if core == 0 {
        &mut s.core0
    } else {
        &mut s.core1
    }) else {
        unreachable!()
    };
    cpu
}

fn scs(s: &mut Rp2350System, core: usize) -> &mut mimop_rp2350::scs::Scs {
    if core == 0 { &mut s.scs0 } else { &mut s.scs1 }
}

fn irq_machine(core: usize, program: &[u16]) -> Rp2350System {
    let mut s = machine(core, program);
    cpu(&mut s, core).reg.set_sp_main(0x2004_0000);
    scs(&mut s, core).write(0xd08, 0x2000_1000);
    for vector in [2, 16, 17] {
        s.bus
            .sram_mut()
            .load(0x2000_1000 + 4 * vector, &0x2000_0201u32.to_le_bytes());
    }
    s.bus.sram_mut().load(0x2000_0200, &[1, 0x24, 0xfe, 0xe7]);
    nvic(&mut s, core).write_reg(0x100, 3);
    s
}

#[test]
fn wfe_requires_preemption_without_an_event() {
    for core in 0..2 {
        for (primask, basepri, faultmask, priority, taken) in [
            (true, 0, false, 0, false),
            (false, 0x40, false, 0x40, false),
            (false, 0x40, false, 0x30, true),
            (false, 0, true, 0, false),
        ] {
            let mut s = irq_machine(core, &[WFE, 0xe7fe]);
            let reg = &mut cpu(&mut s, core).reg;
            reg.primask = primask;
            reg.basepri = basepri;
            reg.faultmask = faultmask;
            nvic(&mut s, core).write_reg(0x400, priority);
            assert!(s.step_one() && s.is_wfe_sleeping(core));
            nvic(&mut s, core).set_pending(0);
            assert!(s.step_one());
            assert_eq!(s.is_wfe_sleeping(core), !taken);
            assert_eq!(nvic(&mut s, core).is_pending(0), !taken);
            assert_eq!(scs(&mut s, core).vectactive(), if taken { 16 } else { 0 });
            if faultmask {
                scs(&mut s, core).write(ICSR, 1 << 31);
                assert!(s.step_one() && !s.is_wfe_sleeping(core));
                assert_eq!(scs(&mut s, core).vectactive(), 2);
            }
        }
    }
}

#[test]
fn lower_priority_irq_leaves_handler_asleep() {
    for core in 0..2 {
        let mut s = irq_machine(core, &[0xe7fe]);
        cpu(&mut s, core).reg.primask = false;
        // The first WFE consumes the exception entry event.
        s.bus
            .sram_mut()
            .load(0x2000_0200, &[0x20, 0xbf, 0x20, 0xbf]);
        nvic(&mut s, core).write_reg(0x400, 0x1040);
        nvic(&mut s, core).set_pending(1);
        for _ in 0..3 {
            assert!(s.step_one());
        }
        assert!(s.is_wfe_sleeping(core));
        nvic(&mut s, core).set_pending(0);
        assert!(s.step_one() && s.is_wfe_sleeping(core));
        assert_eq!(scs(&mut s, core).vectactive(), 17);
        assert!(nvic(&mut s, core).is_pending(0));
    }
}

#[test]
fn peer_sev_resumes_wfe_before_cpsie_dispatches() {
    for core in 0..2 {
        // Core 1 can resume in the SEV tick, so leave a NOP before CPSIE.
        let mut s = irq_machine(core, &[WFE, 0xbf00, 0xb662, 0xe7fe]);
        scs(&mut s, core).eppb_write(8, 1); // Table 371 LIGHT_SLEEP
        let peer = cpu(&mut s, 1 - core).reg.pc();
        s.bus
            .sram_mut()
            .load(peer, &[0, 0xbf, 0, 0xbf, 0x40, 0xbf, 0xfe, 0xe7]);
        assert!(s.step_one());
        nvic(&mut s, core).set_pending(0);
        assert!(s.step_one() && s.is_wfe_sleeping(core));
        assert!(s.step_one() && !s.is_wfe_sleeping(core));
        assert!(nvic(&mut s, core).is_pending(0));
        assert!(cpu(&mut s, core).reg.primask);
        for _ in 0..(2 - core) {
            assert!(s.step_one());
        }
        assert_eq!(scs(&mut s, core).vectactive(), 16);
    }
}

#[test]
fn timer_alarm_between_cpsid_and_cpsie_requires_sevonpend() {
    for core in 0..2 {
        for sev in [false, true] {
            let mut s = irq_machine(core, &[0xb672, WFE, 0xb662, 0xe7fe]);
            cpu(&mut s, core).reg.primask = false;
            if sev {
                scs(&mut s, core).write(SCR, SEVONPEND);
            }
            s.periph.timer0.write(Tick(0), 0x40, 1);
            s.periph.timer0.write(Tick(0), 0x10, 1);
            for _ in 0..150 {
                assert!(s.step_one());
            }
            assert!(nvic(&mut s, core).is_pending(0));
            assert!(cpu(&mut s, core).reg.primask);
            assert_eq!(s.is_wfe_sleeping(core), !sev);
            for _ in 0..9 {
                assert!(s.step_one());
            }
            assert_eq!(s.is_wfe_sleeping(core), !sev);
            assert_eq!(cpu(&mut s, core).reg.primask, !sev);
            assert_eq!(scs(&mut s, core).vectactive(), if sev { 16 } else { 0 });
            assert_eq!(cpu(&mut s, core).reg.r[4], u32::from(sev));
        }
    }
}

#[test]
fn sleeponexit_until_third_systick() {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    for core in 0..2 {
        let mut s = irq_machine(core, &[0x6001, 0x3501, 0xe7fd]);
        let reg = &mut cpu(&mut s, core).reg;
        reg.primask = false;
        reg.r[0] = 0xe000_ed10;
        reg.r[1] = SLEEPONEXIT;
        s.bus
            .sram_mut()
            .load(0x2000_103c, &0x2000_0201u32.to_le_bytes());
        // Only the third interrupt should release the Thread loop.
        s.bus.sram_mut().load(
            0x2000_0200,
            &[1, 0x34, 3, 0x2c, 1, 0xd1, 0, 0x21, 1, 0x60, 0x70, 0x47],
        );
        scs(&mut s, core).systick_write(SYST_RVR, 31, 0);
        scs(&mut s, core).systick_write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE, 0);
        for _ in 0..32 {
            assert!(s.step_one());
        }
        let count = cpu(&mut s, core).reg.r[5];
        assert!(count > 0);
        for tick in 33..=112 {
            assert!(s.step_one());
            if tick <= 96 {
                assert_eq!(cpu(&mut s, core).reg.r[5], count);
            }
            if tick == 48 || tick == 80 {
                assert!(s.is_wfi_sleeping(core));
            }
        }
        assert_eq!(cpu(&mut s, core).reg.r[4], 3);
        assert!(cpu(&mut s, core).reg.r[5] > count);
    }
}

fn sleeponexit_handler(core: usize, scr: u32) -> Rp2350System {
    let mut s = irq_machine(core, &[0xbf00, 0x3501, 0xe7fd]);
    cpu(&mut s, core).reg.primask = false;
    scs(&mut s, core).write(SCR, scr);
    s.bus.sram_mut().load(0x2000_0200, &[0, 0xbf, 0x70, 0x47]);
    nvic(&mut s, core).write_reg(0x400, 0x40);
    nvic(&mut s, core).set_pending(0);
    assert!(s.step_one());
    assert_eq!(scs(&mut s, core).vectactive(), 16);
    assert!(!s.is_wfi_sleeping(core));
    s
}

#[test]
fn sleeponexit_only_on_outer_return_and_ignores_sev() {
    for core in 0..2 {
        let mut s = sleeponexit_handler(core, SLEEPONEXIT | SLEEPDEEP);
        nvic(&mut s, core).set_pending(1);
        assert!(s.step_one());
        assert_eq!(scs(&mut s, core).vectactive(), 17);
        assert!(s.step_one() && s.step_one());
        assert_eq!(scs(&mut s, core).vectactive(), 16);
        assert!(!s.is_wfi_sleeping(core));
        assert!(!s.leniencies().contains(&Leniency::DeepSleepAsSleep));
        assert!(s.step_one() && s.is_wfi_sleeping(core));
        assert!(s.event_register(core));
        assert!(s.leniencies().contains(&Leniency::DeepSleepAsSleep));
        let peer = 1 - core;
        let pc = cpu(&mut s, peer).reg.pc();
        s.bus.sram_mut().load(pc, &[0x40, 0xbf]);
        s.signal_event(peer as u32);
        assert!(s.step_one() && s.is_wfi_sleeping(core));
    }
}

#[test]
fn sleeponexit_pending_irq_wakes_on_return_even_with_primask() {
    for core in 0..2 {
        for masked in [false, true] {
            let mut s = sleeponexit_handler(core, SLEEPONEXIT);
            assert!(s.step_one());
            cpu(&mut s, core).reg.primask = masked;
            nvic(&mut s, core).set_pending(1);
            assert!(s.step_one() && !s.is_wfi_sleeping(core));
            assert_eq!(scs(&mut s, core).vectactive(), if masked { 0 } else { 17 });
            assert_eq!(cpu(&mut s, core).reg.r[5], 0);
            assert!(s.step_one());
            assert_eq!(cpu(&mut s, core).reg.r[5], u32::from(masked));
        }
    }
}

#[test]
fn debugger_reservation_loss_wakes_only_wfe() {
    use mimop::rtt_poller::RttMemory;
    for sleep in [WFE, 0xbf30] {
        let mut s = machine(0, &[0xe850, 0x1f00, sleep, 0xe7fe]);
        cpu(&mut s, 0).reg.r[0] = 0x2000_4000;
        assert!(s.step_one() && s.step_one());
        assert_eq!(s.write_memory(0x2000_400f, &[1]), 1);
        assert!(s.event_register(0) && !s.is_wfe_sleeping(0));
        assert_eq!(s.is_wfi_sleeping(0), sleep != WFE);
        assert!(s.is_wfe_sleeping(1));
    }
}

#[test]
fn deep_wfi_requires_sleep_entry() {
    for pending in [false, true] {
        let mut s = irq_machine(0, &[0xbf30, 0xe7fe]);
        s.scs0.write(SCR, SLEEPDEEP);
        if pending {
            s.nvic0.set_pending(0);
        }
        assert!(s.step_one());
        assert_eq!(s.is_wfi_sleeping(0), !pending);
        assert_eq!(
            s.leniencies().contains(&Leniency::DeepSleepAsSleep),
            !pending
        );
    }
}

#[test]
fn deep_sleeponexit_requires_sleep_entry() {
    for pending in [false, true] {
        let mut s = sleeponexit_handler(0, SLEEPONEXIT | SLEEPDEEP);
        assert!(s.step_one());
        // IRQ1 can preempt Thread mode only after IRQ0 deactivates.
        s.nvic0.write_reg(0x400, 0x8040);
        if pending {
            s.nvic0.set_pending(1);
        }
        assert!(s.step_one());
        assert_eq!(s.is_wfi_sleeping(0), !pending);
        assert_eq!(
            s.leniencies().contains(&Leniency::DeepSleepAsSleep),
            !pending
        );
    }
}

#[test]
fn restore_and_fork_across_timer_wake() {
    const WAKE: u64 = mimop_rp2350::timer::SYS_CLK_HZ / 1_000_000;
    for core in 0..2 {
        for on_exit in [false, true] {
            let mut s = if on_exit {
                let mut s = sleeponexit_handler(core, SLEEPONEXIT);
                assert!(s.step_one() && s.step_one());
                assert!(s.is_wfi_sleeping(core));
                s
            } else {
                let mut s = machine(core, &[WFE, 0x3501, 0xe7fe]);
                scs(&mut s, core).write(SCR, SEVONPEND);
                assert!(s.step_one() && s.is_wfe_sleeping(core));
                s
            };
            let now = s.current_tick();
            s.periph.timer0.write(now, 0x40, 1);
            s.periph.timer0.write(now, 0x10, 1);
            let mut restored = Rp2350System::new();
            restored.restore_state(&s.save_state().unwrap()).unwrap();
            let mut fork = s.fork().unwrap();
            for target in [WAKE - 1, WAKE, WAKE + 1, WAKE + 100] {
                while s.current_tick().0 < target {
                    assert!(s.step_one());
                }
                let expected = s.save_state().unwrap();
                for copy in [&mut restored, &mut fork] {
                    copy.run_until(Tick(target));
                    assert!(
                        copy.save_state().unwrap() == expected,
                        "core={core} on_exit={on_exit} tick={target}"
                    );
                }
                let asleep = if on_exit {
                    s.is_wfi_sleeping(core)
                } else {
                    s.is_wfe_sleeping(core)
                };
                assert_eq!(
                    asleep,
                    target < WAKE,
                    "core={core} on_exit={on_exit} tick={target}"
                );
            }
            if on_exit {
                assert_eq!(scs(&mut s, core).vectactive(), 16);
            } else {
                assert_eq!(cpu(&mut s, core).reg.r[5], 1);
            }
        }
    }
}

// RP2350 §§6.5.1–2, 8.1.3.5. TIMER1 retains its alarm while TIMER0 wakes both clocks.
#[test]
fn sleep_gates_preserve_alarm_across_random_windows() {
    use mimop_rp_common::write_kind::WriteKind;
    let mut s = machine(0, &[0xbf30, 0xe7fe]);
    s.nvic0.write_reg(0x100, 1);
    let c = &mut s.periph.sysctrl.clocks;
    assert_eq!(c.read(0xbc, 0), u32::MAX);
    c.write(0xb8, 1 << 20, WriteKind::Clr, 0);
    assert_eq!(c.read(0xc0, 0), 0x7fff_ffff);
    s.periph.timer0.write(Tick(0), 0x40, 1);
    s.periph.timer0.write(Tick(0), 0x10, 20);
    s.periph.timer1.write(Tick(0), 0x10, 3);
    for _ in 0..211 {
        assert!(s.step_one());
    }
    assert_eq!(s.periph.sysctrl.clocks.read(0xc0, 211), 0x7fef_ffff);
    let mut fast = Rp2350System::new();
    fast.restore_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 37u32;
    while s.current_tick().0 < 3800 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let t = Tick(s.current_tick().0 + 1 + u64::from(seed % 500));
        while s.current_tick() < t {
            assert!(s.step_one());
        }
        fast.run_until(t);
        assert!(
            fast.save_state().unwrap() == s.save_state().unwrap(),
            "{t:?}"
        );
    }
    assert!(fast.asleep_skipped_ticks() > 0);
    assert_eq!(s.periph.sysctrl.clocks.read(0xc0, 4000), 0x7fff_ffff);
    assert_eq!(s.periph.timer1.read(s.current_tick(), 0x3c), 1);
}

// RP2350 §§8.1.3.5, 8.7. The reference generator runs with its APB interface off.
#[test]
fn timer_wakes_with_pico_extras_mask() {
    use mimop_rp_common::write_kind::WriteKind;
    let mut s = machine(0, &[0xbf30, 0xe7fe]);
    s.nvic0.write_reg(0x100, 1);
    s.periph.timer0.write(Tick(0), 0x40, 1);
    s.periph.timer0.write(Tick(0), 0x10, 10);
    s.periph.sysctrl.clocks.write(0xb4, 0, WriteKind::Normal, 0);
    s.periph
        .sysctrl
        .clocks
        .write(0xb8, 0xa0000, WriteKind::Normal, 0);
    s.run_until(Tick(1499));
    assert!(s.is_wfi_sleeping(0));
    assert!(s.asleep_skipped_ticks() > 0);
    assert!(s.step_one());
    assert!(!s.is_wfi_sleeping(0));
}

// RP2350 §6.5.2 and table 371. Neither a light sleeper nor a pending DMA request releases the fabric.
#[test]
fn clock_request_blocks_sleep() {
    use mimop_rp_common::write_kind::WriteKind;
    for light in [true, false] {
        let mut s = machine(0, &[0xbf30, 0xe7fe]);
        s.periph.sysctrl.clocks.write(0xb4, 0, WriteKind::Normal, 0);
        if light {
            s.scs1.eppb_write(8, 1);
        } else {
            s.dma.write_reg(8, 1, WriteKind::Normal);
            s.dma.write_reg(12, 1 | (53 << 17), WriteKind::Normal);
        }
        s.run_until(Tick(32));
        assert_eq!(s.periph.sysctrl.clocks.read(0xbc, 32), u32::MAX);
    }
}

// RP2350 §§6.5.1–2. A forced TIMER1 line stays local to its stopped block.
#[test]
fn stopped_force_does_not_wake() {
    use mimop_rp_common::write_kind::WriteKind;
    let mut s = machine(0, &[0xbf30, 0xe7fe]);
    s.nvic0.write_reg(0x100, 1 << 4);
    s.periph
        .sysctrl
        .clocks
        .write(0xb8, 1 << 20, WriteKind::Clr, 0);
    s.periph.timer1.write(Tick(0), 0x40, 1);
    s.periph.timer1.write(Tick(0), 0x44, 1);
    s.run_until(Tick(1000));
    assert!(s.is_wfi_sleeping(0));
    s.periph
        .sysctrl
        .clocks
        .write(0xb8, 1 << 20, WriteKind::Set, 1000);
    assert!(s.step_one());
    assert!(!s.is_wfi_sleeping(0));
}

// RP2350 §6.5.2 uses UART0 as the sole wake source. A parked ROM core requires no launch.
#[test]
fn uart_wake_requires_both_endpoints() {
    use mimop_rp_common::write_kind::WriteKind;
    for enabled in [1 << 22, 1 << 23, 3 << 22] {
        let mut s = Rp2350System::new();
        s.bus
            .sram_mut()
            .load(0x2000_0000, &[0x30, 0xbf, 0xfe, 0xe7]);
        cpu(&mut s, 0).reg.set_pc(0x2000_0000);
        cpu(&mut s, 0).reg.primask = true;
        s.nvic0.write_reg(0x104, 2);
        s.periph.uart0.write(0x24, 1);
        s.periph.uart0.write(0x2c, 0x60);
        s.periph.uart0.write(0x30, 0x201);
        s.periph.uart0.write(0x38, 1 << 4);
        s.periph.sysctrl.clocks.write(0xb4, 0, WriteKind::Normal, 0);
        s.periph
            .sysctrl
            .clocks
            .write(0xb8, enabled, WriteKind::Normal, 0);
        s.set_uart_rx_baud_override(0, Some(1_000_000));
        s.run_until(Tick(100));
        assert!(s.is_wfi_sleeping(0));
        assert_eq!(s.periph.sysctrl.clocks.read(0xc0, 100), enabled);
        s.push_uart_rx_paced(0, b'X');
        s.run_until(Tick(3000));
        assert_eq!(s.is_wfi_sleeping(0), enabled != 3 << 22);
        assert!(s.asleep_skipped_ticks() > 0);
    }
}
