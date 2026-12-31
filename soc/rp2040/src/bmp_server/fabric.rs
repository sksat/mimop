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
            0xE000_ED08 => (if self.selected == 0 {
                &self.sys.core0
            } else {
                &self.sys.core1
            })
            .scs
            .peek(0xE000_ED08, self.sys.current_tick().0)
            .unwrap_or(0),
            // AIRCR (Application Interrupt and Reset Control): 0xE000_ED0C
            // Return ENDIANNESS=0 (little-endian), VECTKEY placeholder
            0xE000_ED0C => 0xFA05_0000,
            core_debug::DFSR_ADDR => self.dfsr[self.selected],
            core_debug::DHCSR_ADDR => {
                let halted = DebugTarget::is_halted(&self.sys, self.selected as u8);
                // Before its launch, core 1 sleeps in the boot ROM.
                let sleeping = self.sys.is_sleeping(self.selected)
                    || self.selected == 1 && !self.sys.core1.is_running();
                self.sys.core_debug[self.selected].read_dhcsr(halted, sleeping)
            }
            core_debug::DCRDR_ADDR => self.sys.core_debug[self.selected].read_dcrdr(),
            core_debug::DEMCR_ADDR => self.sys.core_debug[self.selected].read_demcr(),
            core_debug::FP_CTRL_ADDR => self.selected_fpb().read_ctrl(),
            a if (core_debug::FP_COMP_BASE..core_debug::FP_COMP_BASE + 32 * 4).contains(&a)
                && (a & 3) == 0 =>
            {
                let idx = ((a - core_debug::FP_COMP_BASE) / 4) as usize;
                self.selected_fpb().read_comp(idx).unwrap_or(0)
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
            core_debug::DFSR_ADDR => self.dfsr[self.selected] &= !value,
            // VTOR: store via NVIC (which manages the vector table offset)
            0xE000_ED08 => {
                self.sys.write_ppb(self.selected, addr, value);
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
                    // Programming may have replaced both boot2 and the application vectors.
                    if let Ok(table) =
                        crate::boot2::select_vector_table(&self.sys.bus, true, &[0x10000000])
                    {
                        self.sys
                            .set_boot_params(table.entry_point, table.initial_sp, table.vtor);
                    }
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
            // Other SCS registers (SCR, etc.) are accepted but not
            // persisted — they are computed dynamically on read.
            _ => {}
        }
    }

    fn handle_core_debug_write(&mut self, addr: u32, value: u32) {
        let core = self.selected as u8;
        match addr {
            core_debug::DHCSR_ADDR => {
                use core_debug::{DHCSR_DBGKEY, DHCSR_DBGKEY_MASK, dhcsr};
                if value & DHCSR_DBGKEY_MASK != DHCSR_DBGKEY {
                    return;
                }
                let regs = &mut self.sys.core_debug[self.selected];
                let (changed, step) = regs.write_dhcsr(value);
                if !regs.debug_enabled() {
                    if !DebugTarget::is_halted(&self.sys, core) {
                        return;
                    }
                    self.sys.resume(core);
                } else if step {
                    self.dfsr[self.selected] |= if self.sys.current_tick.0 < self.limit
                        && matches!(
                            self.sys.single_step(core),
                            mimop::debug::StopReason::Breakpoint(_)
                        ) {
                        core_debug::DFSR_BKPT
                    } else {
                        core_debug::DFSR_HALTED
                    };
                    // Preserve the halt transition for the next resume.
                    self.sys.core_debug[self.selected]
                        .write_dhcsr(DHCSR_DBGKEY | dhcsr::C_DEBUGEN | dhcsr::C_HALT);
                } else if regs.is_c_halt() {
                    self.dfsr[self.selected] |= core_debug::DFSR_HALTED;
                    self.sys.halt(core);
                } else if changed {
                    self.sys.resume(core);
                } else {
                    return;
                }
                self.running = self.any_running();
            }
            core_debug::DCRSR_ADDR => match self.sys.core_debug[self.selected].write_dcrsr(value) {
                DcrsrAction::ReadReg { reg } => {
                    if let Some(val) = self.sys.read_register(core, reg) {
                        self.sys.core_debug[self.selected].set_dcrdr(val);
                    }
                }
                DcrsrAction::WriteReg { reg, value } => {
                    self.sys.write_register(core, reg, value);
                }
            },
            core_debug::DCRDR_ADDR => self.sys.core_debug[self.selected].write_dcrdr(value),
            core_debug::DEMCR_ADDR => self.sys.core_debug[self.selected].write_demcr(value),
            _ => {}
        }
    }

    fn selected_fpb(&mut self) -> &mut Rp2040FpbUnit {
        if self.selected == 0 {
            &mut self.sys.fpb
        } else {
            &mut self.core1_fpb
        }
    }

    fn handle_fpb_write(&mut self, addr: u32, value: u32) {
        match addr {
            core_debug::FP_CTRL_ADDR => self.selected_fpb().write_ctrl(value),
            a if a >= core_debug::FP_COMP_BASE => {
                let idx = ((a - core_debug::FP_COMP_BASE) / 4) as usize;
                self.selected_fpb().write_comp(idx, value);
            }
            _ => {}
        }
    }
}
