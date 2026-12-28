use essiun_core::state::SaveState;
use essiun_core::time::Tick;
use essiun_rp2350::scs::scr::SEVONPEND;
use essiun_rp2350::system::{CpuCore, Rp2350System};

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

fn nvic(s: &mut Rp2350System, core: usize) -> &mut essiun_rp2350::nvic::Nvic {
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

fn cpu(s: &mut Rp2350System, core: usize) -> &mut essiun_rp2350::cpu::CpuState {
    let CpuCore::Arm(cpu) = (if core == 0 {
        &mut s.core0
    } else {
        &mut s.core1
    }) else {
        unreachable!()
    };
    cpu
}

fn scs(s: &mut Rp2350System, core: usize) -> &mut essiun_rp2350::scs::Scs {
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
            for _ in 0..4 {
                assert!(s.step_one());
            }
            assert_eq!(s.is_wfe_sleeping(core), !sev);
            assert_eq!(cpu(&mut s, core).reg.primask, !sev);
            assert_eq!(scs(&mut s, core).vectactive(), if sev { 16 } else { 0 });
            assert_eq!(cpu(&mut s, core).reg.r[4], u32::from(sev));
        }
    }
}
