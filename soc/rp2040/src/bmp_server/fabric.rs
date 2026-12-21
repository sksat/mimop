use super::*;
impl Target {
    pub(super) fn is_debug_reg(&self, addr: u32) -> bool {
        // SCS registers intercepted by BMP server:
        //   0xE000_2000..=0xE000_2FFF: FPB
        //   0xE000_ED00..=0xE000_EDFC: CPUID, VTOR, AIRCR, SCR, CCR, DFSR, CoreDebug, DEMCR
        (0xE000_ED00..=0xE000_EDFC).contains(&addr) || (0xE000_2000..=0xE000_2FFF).contains(&addr)
    }

    pub(super) fn read_debug_reg(&mut self, addr: u32) -> u32 {
        match addr {
            // VTOR (Vector Table Offset Register): 0xE000_ED08
            0xE000_ED08 => self
                .sys
                .core0
                .scs
                .peek(0xE000_ED08, self.sys.current_tick().0)
                .unwrap_or(0),
            // AIRCR (Application Interrupt and Reset Control): 0xE000_ED0C
            // Return ENDIANNESS=0 (little-endian), VECTKEY placeholder
            0xE000_ED0C => 0xFA05_0000,
            // DFSR (Debug Fault Status Register): 0xE000_ED30
            // Bit 0: HALTED — C_HALT or C_STEP caused the halt
            // Bit 1: BKPT — breakpoint caused the halt
            0xE000_ED30 => {
                if self.running {
                    0
                } else if self.sys.has_breakpoint_at(self.sys.core0.cpu.pc) {
                    0x02 // BKPT
                } else if DebugTarget::is_halted(&self.sys, 0) {
                    0x01 // HALTED (C_HALT or C_STEP)
                } else {
                    0
                }
            }
            core_debug::DHCSR_ADDR => {
                let halted = DebugTarget::is_halted(&self.sys, 0);
                self.sys.core_debug[0].read_dhcsr(halted, false)
            }
            core_debug::DCRDR_ADDR => self.sys.core_debug[0].read_dcrdr(),
            core_debug::DEMCR_ADDR => self.sys.core_debug[0].read_demcr(),
            core_debug::FP_CTRL_ADDR => self.sys.fpb.read_ctrl(),
            a if (core_debug::FP_COMP_BASE..core_debug::FP_COMP_BASE + 32 * 4).contains(&a)
                && (a & 3) == 0 =>
            {
                let idx = ((a - core_debug::FP_COMP_BASE) / 4) as usize;
                self.sys.fpb.read_comp(idx).unwrap_or(0)
            }
            _ => {
                let mut buf = [0u8; 4];
                self.sys.read_memory(addr, &mut buf);
                u32::from_le_bytes(buf)
            }
        }
    }

    pub(super) fn write_debug_reg(&mut self, addr: u32, value: u32) {
        match addr {
            // VTOR: store via NVIC (which manages the vector table offset)
            0xE000_ED08 => {
                self.sys
                    .core0
                    .scs
                    .write(0xE000_ED08, value, self.sys.current_tick().0);
            }
            // AIRCR: handle system reset request
            0xE000_ED0C => {
                let vectkey = (value >> 16) & 0xFFFF;
                if vectkey == 0x05FA && value & 0x04 != 0 {
                    // SYSRESETREQ: reset the system, preserving memory.
                    // Preserve CoreDebug/FPB state — the debugger's view
                    // of the core survives a system reset.
                    let saved_cd = std::mem::take(&mut self.sys.core_debug);
                    let saved_fpb = std::mem::replace(
                        &mut self.sys.fpb,
                        crate::core_debug::Rp2040FpbUnit::new(),
                    );
                    let vc_corereset = saved_cd[0].read_demcr() & 0x01 != 0;
                    self.sys.reset();
                    self.sys.core_debug = saved_cd;
                    self.sys.fpb = saved_fpb;
                    if vc_corereset {
                        // DEMCR.VC_CORERESET is set — halt at reset vector.
                        // Set C_HALT so probe-rs sees a 1→0 transition when
                        // it later writes C_HALT=0 to resume.
                        self.sys.halt(0);
                        self.sys.core_debug[0].write_dhcsr(0xA05F_0003);
                        self.running = false;
                    } else {
                        // No VC_CORERESET — reset and run (e.g. "reset and run"
                        // from probe-rs reset or IDE reset).
                        // Clear C_HALT so subsequent halt writes produce a
                        // proper 0→1 transition.
                        self.sys.core_debug[0].write_dhcsr(0xA05F_0001); // C_DEBUGEN only
                        self.running = true;
                    }
                }
            }
            a if (0xE000_EDF0..=0xE000_EDFC).contains(&a) => {
                self.handle_core_debug_write(addr, value);
            }
            a if (0xE000_2000..=0xE000_2FFF).contains(&a) => {
                self.handle_fpb_write(addr, value);
            }
            // Other SCS registers (DFSR, SCR, etc.) are accepted but not
            // persisted — they are computed dynamically on read.
            _ => {}
        }
    }

    fn handle_core_debug_write(&mut self, addr: u32, value: u32) {
        match addr {
            core_debug::DHCSR_ADDR => {
                let (halt_changed, step_requested) = self.sys.core_debug[0].write_dhcsr(value);

                if step_requested {
                    // C_STEP=1, C_HALT=0: single-step handles its own
                    // resume internally — don't also process halt_changed.
                    self.sys.single_step(0);
                    self.sys.halt(0);
                    self.running = false;
                    // After step, the core re-enters Debug state. Set C_HALT
                    // in CoreDebug so that the next DHCSR write with C_HALT=0
                    // produces a 1→0 transition that triggers resume.
                    self.sys.core_debug[0].write_dhcsr(0xA05F_0003);
                } else if halt_changed {
                    if value & 0x02 != 0 {
                        // C_HALT set — halt the core
                        self.sys.halt(0);
                        self.running = false;
                    } else {
                        // C_HALT cleared (1→0) — resume execution
                        self.sys.resume(0);
                        self.running = true;
                    }
                }
                // ARMv6-M: "If C_DEBUGEN is cleared to 0 while the PE is
                // in Debug state, the PE exits Debug state."
                if value & 0x01 == 0
                    && (value & 0xFFFF_0000) == 0xA05F_0000
                    && DebugTarget::is_halted(&self.sys, 0)
                {
                    self.sys.resume(0);
                    self.running = true;
                }
            }
            core_debug::DCRSR_ADDR => match self.sys.core_debug[0].write_dcrsr(value) {
                DcrsrAction::ReadReg { reg } => {
                    if let Some(val) = self.sys.read_register(0, reg) {
                        self.sys.core_debug[0].set_dcrdr(val);
                    }
                }
                DcrsrAction::WriteReg { reg, value } => {
                    self.sys.write_register(0, reg, value);
                }
            },
            core_debug::DCRDR_ADDR => self.sys.core_debug[0].write_dcrdr(value),
            core_debug::DEMCR_ADDR => self.sys.core_debug[0].write_demcr(value),
            _ => {}
        }
    }

    fn handle_fpb_write(&mut self, addr: u32, value: u32) {
        match addr {
            core_debug::FP_CTRL_ADDR => self.sys.fpb.write_ctrl(value),
            a if a >= core_debug::FP_COMP_BASE => {
                let idx = ((a - core_debug::FP_COMP_BASE) / 4) as usize;
                self.sys.fpb.write_comp(idx, value);
            }
            _ => {}
        }
    }
}
