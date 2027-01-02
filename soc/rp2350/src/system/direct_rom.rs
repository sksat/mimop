//! Boot ROM functions that work without a ROM image when an ELF starts directly.
use super::*;
impl Rp2350System {
    /// Run the function for the core and return to its caller. `None` is a function or an argument
    /// that needs the ROM image.
    pub(super) fn direct_rom_call(&mut self, core_id: u32, code: [u8; 2]) -> Option<()> {
        let args = match self.core_mut(core_id) {
            CpuCore::Arm(cpu) => std::array::from_fn(|i| cpu.reg.r[i]),
            CpuCore::RiscV(h) => std::array::from_fn(|i| h.reg(10 + i)),
        };
        let result = match &code {
            b"OA" => {
                let [buffer, len, command, _] = args;
                Some(self.direct_otp_access(buffer, len, command))
            }
            b"RB" => match self.direct_reboot(core_id, args) {
                (0, true) => {
                    match self.core_mut(core_id) {
                        CpuCore::Arm(cpu) => cpu.reg.set_pc(bootrom::ARM_PARK),
                        CpuCore::RiscV(h) => h.set_pc(bootrom::hazard3::PARK),
                    }
                    return Some(());
                }
                (status, _) => Some(status),
            },
            _ => {
                self.direct_flash_function(code, args)?;
                None
            }
        };
        match self.core_mut(core_id) {
            CpuCore::Arm(cpu) => {
                if let Some(result) = result {
                    cpu.reg.r[0] = result as u32;
                }
                cpu.reg.set_pc(cpu.reg.lr() & !1);
            }
            // The ROM entry already retired its return instruction.
            CpuCore::RiscV(h) => {
                if let Some(result) = result {
                    h.set_reg(10, result as u32);
                }
            }
        }
        Some(())
    }

    fn core_mut(&mut self, core_id: u32) -> &mut CpuCore {
        if core_id == 0 {
            &mut self.core0
        } else {
            &mut self.core1
        }
    }

    // §5.4.8.10–11. The direct boot shim keeps XIP connected throughout.
    fn direct_flash_function(&mut self, code: [u8; 2], args: [u32; 4]) -> Option<()> {
        let qmi = self.periph.qmi.as_mut()?;
        if qmi.xip_blocked() {
            return None;
        }
        let (offset, arg, len) = (args[0] as usize, args[1], args[2] as usize);
        match &code {
            b"IF" | b"EX" | b"CX" => (),
            b"FC" => qmi.rom_flush(&mut self.bus),
            b"RE" => qmi.rom_update(&mut self.bus, offset, arg as usize, None)?,
            b"RP" => {
                let start = arg.checked_sub(RP2350_MEMORY_MAP.sram_base)? as usize;
                let src = self
                    .bus
                    .sram()
                    .as_slice()
                    .get(start..start.checked_add(len)?)?
                    .to_vec();
                qmi.rom_update(&mut self.bus, offset, len, Some(&src))?;
            }
            _ => return None,
        }
        Some(())
    }

    /// §5.4.8.24 and `s_varm_api_reboot`. Returns the status, and whether the function does not
    /// return after a success.
    fn direct_reboot(&mut self, core_id: u32, [flags, delay_ms, p0, p1]: [u32; 4]) -> (i32, bool) {
        const NOT_PERMITTED: i32 = -4;
        const MAGIC: u32 = 0xb007_c0d3;
        const NORMAL: u32 = 0;
        const PC_SP: u32 = 13;
        const SCRATCH: u32 = 0x400d_800c;
        const TICKS: u32 = 0x4010_8030;

        let kind = flags & 15;
        if !matches!(kind, NORMAL | 2..=4 | PC_SP) {
            return (NOT_PERMITTED, false);
        }
        let otp = &mut self.periph.sysctrl.rom.otp;
        if flags & 0x30 != 0 {
            let riscv = flags & 0x20 != 0;
            otp.select_architecture(if riscv { 3 } else { 0 });
            if otp.selects_riscv(0) != riscv {
                return (NOT_PERMITTED, false);
            }
        }
        let ticking = self.periph.sysctrl.ticks.read(0x30, self.current_tick.0) & 1 != 0;
        let mut store = |address: u32, value: u32| {
            self.debug_store(core_id as u8, address, &value.to_le_bytes());
        };
        store(0x400d_8000, 0);
        // Everything but the processor cold reset.
        store(0x4001_8008, !1);
        let (pc, sp) = if kind == PC_SP {
            (p0, p1)
        } else {
            store(SCRATCH + 8, p0);
            store(SCRATCH + 12, p1);
            (MAGIC, kind)
        };
        store(SCRATCH + 16, 0);
        if kind != NORMAL {
            store(SCRATCH + 20, pc ^ MAGIC.wrapping_neg());
            store(SCRATCH + 24, sp);
            store(SCRATCH + 28, pc);
            store(SCRATCH + 16, MAGIC);
        }
        store(0x400d_8004, delay_ms.wrapping_mul(1000));
        if !ticking {
            // The ring oscillator runs at about 12 MHz after a cold boot.
            store(TICKS + 4, 12);
            store(TICKS, 1);
        }
        store(0x400d_8000, 1 << 30);
        (0, flags & 0x100 != 0)
    }

    /// §5.4.8.21 and `s_varm_api_hx_otp_access`. Returns the status code.
    fn direct_otp_access(&mut self, buffer: u32, len: u32, command: u32) -> i32 {
        const ROWS: u32 = 0xffff;
        const WRITE: u32 = 1 << 16;
        const ECC: u32 = 1 << 17;
        const INVALID_ARG: i32 = -5;
        const INVALID_ADDRESS: i32 = -10;
        const BAD_ALIGNMENT: i32 = -11;

        let ecc = command & ECC != 0;
        let size = if ecc { 2 } else { 4 };
        let first = command & ROWS;
        if command >> 18 != 0 || first + len / size > u32::from(sysctrl::OTP_ROWS) {
            return INVALID_ARG;
        }
        if !(buffer | len).is_multiple_of(size) {
            return BAD_ALIGNMENT;
        }
        let access = sysctrl::RomOtpAccess {
            ecc,
            write: command & WRITE != 0,
            e15: self.errata.has(crate::errata::RP2350_E15),
            e28: self.periph.e28,
        };
        let mut bytes = [0; 4];
        let bytes = &mut bytes[..size as usize];
        for n in 0..len / size {
            let address = buffer + n * size;
            if access.write && self.read_memory(address, bytes) != bytes.len() {
                return INVALID_ADDRESS;
            }
            let otp = &mut self.periph.sysctrl.rom.otp;
            if let Err(status) = otp.rom_access((first + n) as u16, bytes, access) {
                return status;
            }
            if !access.write && self.write_memory(address, bytes) != bytes.len() {
                return INVALID_ADDRESS;
            }
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rom_erase_and_program_share_xip_storage() {
        let mut sys = Rp2350System::new();
        sys.bus.sram_mut().load(0x2000_0000, &[0xaa; 256]);
        for (code, args, expected) in [
            (*b"RE", [0, 4096, 0], 0xff),
            (*b"RP", [0, 0x2000_0000, 256], 0xaa),
        ] {
            let pc = (0x400..0x500)
                .find(|pc| bootrom::unimplemented_function_at(*pc).is_some_and(|(c, _)| c == code))
                .unwrap();
            let CpuCore::Arm(cpu) = &mut sys.core0 else {
                unreachable!()
            };
            cpu.reg.r[..3].copy_from_slice(&args);
            cpu.reg.set_lr(0x2000_0001);
            cpu.reg.set_pc(pc);
            sys.step_one();
            assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
            // RP2350 §4.4.1.1. Both ROM calls precede a single cache flush.
            let q = sys.periph.qmi.as_mut().unwrap();
            assert_eq!(q.plain_bytes(&sys.bus)[255], expected);
            assert_eq!(q.read_alias::<1>(&mut sys.bus, 0x100000ff), Some([0]));
        }
        assert_eq!(sys.direct_rom_call(0, *b"FC"), Some(()));
        assert_eq!(sys.bus.xip().read8(0x100000ff), Some(0xaa));
    }

    /// §5.4.8.24. The vector is valid for the other architecture after the watchdog reset.
    #[test]
    fn arm_reboots_into_a_riscv_vector() {
        let mut sys = Rp2350System::new();
        // li a0,42; j .
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &[0x13, 0x05, 0xa0, 0x02, 0x6f, 0, 0, 0]);
        let CpuCore::Arm(cpu) = &mut sys.core0 else {
            unreachable!()
        };
        cpu.reg.r[..4].copy_from_slice(&[0x12d, 1, 0x2000_0000, 0x2000_1000]);
        assert_eq!(sys.direct_rom_call(0, *b"RB"), Some(()));
        sys.run_until(Tick(200_000));
        assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
        let CpuCore::RiscV(h) = &sys.core0 else {
            panic!("the core is still an Arm core");
        };
        assert_eq!([h.reg(10), h.reg(2)], [42, 0x2000_1000]);
    }

    #[test]
    fn reboot_returns_an_error_for_what_the_chip_cannot_do() {
        let mut sys = Rp2350System::new();
        for copy in 0..8 {
            // CRIT0.RISCV_DISABLE
            sys.periph.sysctrl.rom.otp.preload_row(0x38 + copy, 2);
        }
        for flags in [0x20, 0x21, 1, 15] {
            assert_eq!(sys.direct_reboot(0, [flags, 1, 0, 0]), (-4, false));
        }
        assert_eq!(sys.direct_reboot(0, [0x10, 1, 0, 0]), (0, false));
    }
}
