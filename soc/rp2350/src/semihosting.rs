//! Instruction-boundary semihosting hook for the ARM cores.
use crate::mpu::Access;
use crate::system::{CpuCore, Rp2350System};

use mimop::{debug::CoreId, rtt_poller::RttMemory, semihosting::SemihostTarget};

impl SemihostTarget for Rp2350System {
    fn semihost_pending(&self) -> Option<CoreId> {
        if self.is_halted() {
            return None;
        }
        for core in 0..2u8 {
            if core == 1 && !self.core1_is_running() {
                continue;
            }
            if self.is_wfe_sleeping(core as usize) || self.is_wfi_sleeping(core as usize) {
                continue;
            }
            let CpuCore::Arm(cpu) = (if core == 0 { &self.core0 } else { &self.core1 }) else {
                continue;
            };
            let pc = cpu.reg.pc();
            if pc & 1 != 0 || !cpu.reg.epsr_t {
                continue;
            }
            let (mpu, scs) = if core == 0 {
                (&self.mpu0, &self.scs0)
            } else {
                (&self.mpu1, &self.scs1)
            };
            // Match step_core's fetch-side policy inputs. permits also checks
            // the default execute map and System-space execute prohibition.
            let privileged = crate::cpu::coproc::is_privileged(cpu);
            let negative = mpu.enabled() && crate::sysexc::execution_priority_is_negative(cpu, scs);
            let refused = |s: &crate::scs::ScsSecurity| s.sau.refuses_fetch(pc, scs.non_secure());
            if scs.security.as_deref().is_some_and(refused)
                || !mpu.permits(pc, Access::Execute, privileged, negative)
            {
                continue;
            }
            let mut bytes = [0; 2];
            if RttMemory::read_memory(self, pc, &mut bytes) == 2 && bytes == [0xab, 0xbe] {
                return Some(core);
            }
        }
        None
    }
    fn semihost_args(&self, core: CoreId) -> (u32, u32) {
        let cpu = if core == 0 { &self.core0 } else { &self.core1 };
        let CpuCore::Arm(cpu) = cpu else {
            unreachable!("pending is ARM-only")
        };
        (cpu.reg.r[0], cpu.reg.r[1])
    }
    fn semihost_complete(&mut self, core: CoreId, r0: u32) {
        let cpu = if core == 0 {
            &mut self.core0
        } else {
            &mut self.core1
        };
        let CpuCore::Arm(cpu) = cpu else {
            unreachable!("pending is ARM-only")
        };
        cpu.reg.r[0] = r0;
        let value = cpu.reg.pc().wrapping_add(2);
        cpu.reg.set_pc(value);
        if cpu.reg.it_state & 0x0f != 0 {
            // ARMv8-M ARM ITAdvance(): end the block if ITSTATE[2:0] is zero;
            // otherwise shift ITSTATE[4:0] left one bit.
            let it = cpu.reg.it_state;
            cpu.reg.it_state = if it & 0b111 == 0 {
                0
            } else {
                (it & 0xe0) | ((it << 1) & 0x1f)
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimop::{
        rtt_poller::RttMemory,
        semihosting::{Action, Semihost},
        time::Tick,
    };
    const PC: u32 = 0x2000_0100;
    fn system(insn: u16) -> Rp2350System {
        let mut s = Rp2350System::new();
        RttMemory::write_memory(&mut s, PC, &insn.to_le_bytes());
        if let CpuCore::Arm(c) = &mut s.core0 {
            c.reg.set_pc(PC);
            c.reg.set_sp_main(0x2008_0000);
        }
        s
    }
    #[test]
    fn load_elf_sets_core0_vtor() {
        let base = 0x2000_0000u32;
        let mut data = Vec::new();
        data.extend_from_slice(&0x2004_2000u32.to_le_bytes());
        data.extend_from_slice(&(base + 9).to_le_bytes());
        data.extend_from_slice(&0xbf00u16.to_le_bytes());
        let mut elf = Vec::new();
        elf.extend_from_slice(b"\x7fELF\x01\x01\x01\x00");
        elf.extend_from_slice(&[0; 8]);
        elf.extend_from_slice(&2u16.to_le_bytes());
        elf.extend_from_slice(&40u16.to_le_bytes());
        elf.extend_from_slice(&1u32.to_le_bytes());
        elf.extend_from_slice(&base.to_le_bytes());
        elf.extend_from_slice(&52u32.to_le_bytes());
        elf.extend_from_slice(&0u32.to_le_bytes());
        elf.extend_from_slice(&0u32.to_le_bytes());
        elf.extend_from_slice(&52u16.to_le_bytes());
        elf.extend_from_slice(&32u16.to_le_bytes());
        elf.extend_from_slice(&1u16.to_le_bytes());
        elf.extend_from_slice(&40u16.to_le_bytes());
        elf.extend_from_slice(&0u16.to_le_bytes());
        elf.extend_from_slice(&0u16.to_le_bytes());
        elf.extend_from_slice(&1u32.to_le_bytes());
        elf.extend_from_slice(&84u32.to_le_bytes());
        elf.extend_from_slice(&base.to_le_bytes());
        elf.extend_from_slice(&base.to_le_bytes());
        elf.extend_from_slice(&(data.len() as u32).to_le_bytes());
        elf.extend_from_slice(&(data.len() as u32).to_le_bytes());
        elf.extend_from_slice(&5u32.to_le_bytes());
        elf.extend_from_slice(&4u32.to_le_bytes());
        elf.extend_from_slice(&data);
        let mut s = Rp2350System::new();
        let result = s.load_elf(&elf).unwrap();
        assert_eq!(s.scs0.read(0xD08), result.vtor);
    }
    #[test]
    fn mpu_execute_never_bkpt_takes_memmanage_instead_of_semihosting() {
        for (xn, pending) in [(true, None), (false, Some(0))] {
            let mut s = system(0xbeab);
            s.mpu0.write(crate::mpu::reg::MAIR0, 0x44);
            s.mpu0
                .write(crate::mpu::reg::RBAR, (PC & !0x1f) | u32::from(xn));
            s.mpu0.write(crate::mpu::reg::RLAR, (PC & !0x1f) | 1);
            s.mpu0.write(
                crate::mpu::reg::CTRL,
                crate::mpu::ctrl::ENABLE | crate::mpu::ctrl::PRIVDEFENA,
            );
            assert_eq!(s.semihost_pending(), pending, "XN={xn}");
            if xn {
                s.set_fault_policy(crate::system::FaultPolicy::HaltBeforeDelivery);
                assert!(!s.step_one());
                assert!(
                    s.halt_reason()
                        .expect("fetch fault")
                        .contains("FetchError(AccessViolation"),
                    "{:?}",
                    s.halt_reason()
                );
            }
        }
    }
    #[test]
    fn write0_and_exit_at_boundary() {
        let mut s = system(0xbeab);
        RttMemory::write_memory(&mut s, PC + 2, &0xbeab_u16.to_le_bytes());
        RttMemory::write_memory(&mut s, PC + 16, b"hi\n\0");
        if let CpuCore::Arm(c) = &mut s.core0 {
            c.reg.r[0] = 4;
            c.reg.r[1] = PC + 16;
        }
        let mut host = Semihost::new("", 150_000_000, 0);
        assert_eq!(s.semihost_pending(), Some(0));
        let (op, param) = s.semihost_args(0);
        let Action::Return(value) = host.service(op, param, &mut s, Tick(0)) else {
            panic!("expected return")
        };
        s.semihost_complete(0, value);
        assert_eq!(host.take_stdout(), b"hi\n");
        if let CpuCore::Arm(c) = &mut s.core0 {
            assert_eq!(c.reg.pc(), PC + 2);
            c.reg.r[0] = 0x18;
            c.reg.r[1] = 0x20026;
        }
        let (op, param) = s.semihost_args(0);
        assert!(
            matches!(host.service(op, param, &mut s, Tick(0)), Action::Exit(e) if e.status().0 == 0)
        );
    }
    #[test]
    fn other_breakpoint_and_legacy_run_halt() {
        let mut s = system(0xbeaa);
        assert_eq!(s.semihost_pending(), None);
        assert!(!s.step_one());
        assert!(s.is_halted());
        let mut legacy = system(0xbeab);
        legacy.run_until(Tick(1));
        assert!(legacy.is_halted());
    }
    #[test]
    fn it_condition_controls_pending_call() {
        let mut s = system(0xbeab);
        let CpuCore::Arm(cpu) = &mut s.core0 else {
            panic!("ARM expected")
        };
        cpu.reg.it_state = 0x08;
        cpu.reg.apsr.z = false;
        assert_eq!(s.semihost_pending(), Some(0));
        s.semihost_complete(0, 0);
        let CpuCore::Arm(cpu) = &s.core0 else {
            panic!("ARM expected")
        };
        assert_eq!(cpu.reg.it_state, 0);
    }
    #[test]
    fn intercepted_bkpt_advances_itstate_and_next_instruction_runs() {
        for (it, expected_after_bkpt) in [(0xbf04_u16, 0x08_u8), (0xbf08, 0)] {
            let mut s = system(it); // ITT EQ and IT EQ, respectively.
            RttMemory::write_memory(&mut s, PC + 2, &0xbeab_u16.to_le_bytes());
            RttMemory::write_memory(&mut s, PC + 4, &0x2207_u16.to_le_bytes()); // MOVS r2, #7
            if let CpuCore::Arm(cpu) = &mut s.core0 {
                cpu.reg.apsr.z = true;
                cpu.reg.r[0] = 0x10; // SYS_CLOCK
            }
            assert!(s.step_one());
            assert_eq!(s.semihost_pending(), Some(0));
            s.semihost_complete(0, 0);
            let CpuCore::Arm(cpu) = &s.core0 else {
                panic!("ARM expected")
            };
            assert_eq!(cpu.reg.it_state, expected_after_bkpt);
            assert_eq!(cpu.reg.pc(), PC + 4);
            assert!(s.step_one());
            let CpuCore::Arm(cpu) = &s.core0 else {
                panic!("ARM expected")
            };
            assert_eq!(cpu.reg.r[2], 7);
            assert_eq!(cpu.reg.it_state, 0);
        }
    }
    #[test]
    fn sleeping_and_core1_selection() {
        let mut s = system(0xbf20);
        RttMemory::write_memory(&mut s, PC + 2, &0xbeab_u16.to_le_bytes());
        assert!(s.step_one());
        assert!(s.is_wfe_sleeping(0));
        assert_eq!(s.semihost_pending(), None);
        s.launch_core1(PC + 2, 0x2008_0000, 0);
        if let CpuCore::Arm(c) = &mut s.core1 {
            c.reg.r[0] = 7;
            c.reg.r[1] = 99;
        }
        assert_eq!(s.semihost_pending(), Some(1));
        assert_eq!(s.semihost_args(1), (7, 99));
        s.semihost_complete(1, 3);
        if let CpuCore::Arm(c) = &s.core1 {
            assert_eq!(c.reg.r[0], 3);
        }
        s.signal_event(0);
        assert_eq!(s.semihost_pending(), Some(0));
    }
}
