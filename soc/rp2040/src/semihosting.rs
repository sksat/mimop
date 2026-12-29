//! Instruction-boundary semihosting hook for the ARM cores.
use crate::system::Rp2040System;
use mimop_core::{
    debug::{CoreId, DebugTarget},
    semihosting::SemihostTarget,
};

impl SemihostTarget for Rp2040System {
    fn semihost_pending(&self) -> Option<CoreId> {
        if self.is_halted() {
            return None;
        }
        for core in 0..2u8 {
            let c = if core == 0 { &self.core0 } else { &self.core1 };
            if (core == 1 && !c.is_running())
                || c.is_sleeping()
                || DebugTarget::is_halted(self, core)
                || self.pending_exception_entry[core as usize]
            {
                continue;
            }
            let pc = c.cpu.pc;
            if pc & 1 != 0 {
                continue;
            }
            let bytes = [
                self.bus.rom().read8(pc),
                self.bus.rom().read8(pc.wrapping_add(1)),
            ];
            let xip = [
                self.bus.xip().read8(pc),
                self.bus.xip().read8(pc.wrapping_add(1)),
            ];
            let sram = [
                self.bus.sram().read8(pc),
                self.bus.sram().read8(pc.wrapping_add(1)),
            ];
            if [bytes, xip, sram]
                .into_iter()
                .any(|b| b == [Some(0xab), Some(0xbe)])
            {
                return Some(core);
            }
        }
        None
    }
    fn semihost_args(&self, core: CoreId) -> (u32, u32) {
        let r = if core == 0 {
            &self.core0.cpu.r
        } else {
            &self.core1.cpu.r
        };
        (r[0], r[1])
    }
    fn semihost_complete(&mut self, core: CoreId, r0: u32) {
        let cpu = if core == 0 {
            &mut self.core0.cpu
        } else {
            &mut self.core1.cpu
        };
        cpu.r[0] = r0;
        cpu.pc = cpu.pc.wrapping_add(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimop_core::{
        rtt_poller::RttMemory,
        semihosting::{Action, Semihost},
        time::Tick,
    };
    const PC: u32 = 0x2000_0100;
    fn system(insn: u16) -> Rp2040System {
        let mut s = Rp2040System::new();
        s.bus.sram_mut().load(PC, &insn.to_le_bytes());
        s.core0.cpu.pc = PC;
        s.core0.cpu.sp_main = 0x2004_2000;
        s
    }
    #[test]
    fn write0_and_exit_at_boundary() {
        let mut s = system(0xbeab);
        s.bus.sram_mut().load(PC + 2, &0xbeab_u16.to_le_bytes());
        RttMemory::write_memory(&mut s, PC + 16, b"hi\n\0");
        s.core0.cpu.r[0] = 4;
        s.core0.cpu.r[1] = PC + 16;
        let mut host = Semihost::new("", 125_000_000, 0);
        assert_eq!(s.semihost_pending(), Some(0));
        let (op, param) = s.semihost_args(0);
        let Action::Return(value) = host.service(op, param, &mut s, Tick(0)) else {
            panic!("expected return")
        };
        s.semihost_complete(0, value);
        assert_eq!(host.take_stdout(), b"hi\n");
        assert_eq!(s.core0.cpu.pc, PC + 2);
        s.core0.cpu.r[0] = 0x18;
        s.core0.cpu.r[1] = 0x20026;
        let (op, param) = s.semihost_args(0);
        assert!(
            matches!(host.service(op, param, &mut s, Tick(0)), Action::Exit(e) if e.status().0 == 0)
        );
    }
    #[test]
    fn firmware_opens_writes_and_closes_tty() {
        let mut s = system(0x2001); // MOVS r0, #SYS_OPEN
        let program: [u16; 15] = [
            0x2001, 0x490f, 0xbeab, // OPEN with pointer from literal pool
            0x4604, 0x490e, 0x600c, // save handle in r4 and write block
            0x2005, 0x490d, 0xbeab, // WRITE
            0x490d, 0x600c, 0x2002, // put handle in close block; CLOSE
            0x490b, 0xbeab, 0xbf00,
        ];
        for (i, insn) in program.iter().enumerate() {
            RttMemory::write_memory(&mut s, PC + (i as u32) * 2, &insn.to_le_bytes());
        }
        for (i, address) in [PC + 0x80, PC + 0x90, PC + 0xa0].iter().enumerate() {
            RttMemory::write_memory(&mut s, PC + 0x40 + (i as u32) * 4, &address.to_le_bytes());
        }
        RttMemory::write_memory(&mut s, PC + 0xb0, b":tt");
        RttMemory::write_memory(&mut s, PC + 0xc0, b"hello");
        for (address, words) in [
            (PC + 0x80, [PC + 0xb0, 4, 3]),
            (PC + 0x90, [0, PC + 0xc0, 5]),
            (PC + 0xa0, [0, 0, 0]),
        ] {
            for (i, word) in words.iter().enumerate() {
                RttMemory::write_memory(&mut s, address + (i as u32) * 4, &word.to_le_bytes());
            }
        }
        let mut host = Semihost::new("", 125_000_000, 0);
        for _ in 0..3 {
            for _ in 0..32 {
                if s.semihost_pending().is_some() {
                    break;
                }
                assert!(s.step_one().is_some());
            }
            assert_eq!(s.semihost_pending(), Some(0));
            let (op, param) = s.semihost_args(0);
            let Action::Return(value) = host.service(op, param, &mut s, Tick(0)) else {
                panic!("expected return")
            };
            s.semihost_complete(0, value);
        }
        assert_eq!(host.take_stdout(), b"hello");
        assert_eq!(s.core0.cpu.r[0], 0);
        assert_eq!(s.core0.cpu.pc, PC + 0x1c);
    }
    #[test]
    fn only_intercepted_bkpt_avoids_fault_delivery() {
        for imm in [0xaa, 0xab] {
            let mut s = system(0xbe00 | imm);
            assert_eq!(s.semihost_pending(), (imm == 0xab).then_some(0));
            s.set_fault_policy(mimop_core::board::FaultPolicy::HaltBeforeDelivery);
            s.run_until(Tick(1));
            assert!(s.halt_reason().unwrap().contains("Breakpoint"));
            assert_eq!(s.core0.cpu.pc, PC);
        }
    }
    #[test]
    fn sleeping_and_core1_selection() {
        let mut s = system(0xbeab);
        s.core0.set_wfe_sleeping(true);
        assert_eq!(s.semihost_pending(), None);
        s.core1.set_running(true);
        s.core1.cpu.pc = PC;
        s.core1.cpu.r[0] = 7;
        s.core1.cpu.r[1] = 99;
        assert_eq!(s.semihost_pending(), Some(1));
        assert_eq!(s.semihost_args(1), (7, 99));
        s.semihost_complete(1, 3);
        assert_eq!(s.core1.cpu.r[0], 3);
        s.core0.signal_event();
        assert_eq!(s.semihost_pending(), Some(0));
    }
}
