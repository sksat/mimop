//! Boot ROM functions that work without a ROM image when an ELF starts directly.
use super::*;
impl Rp2350System {
    // §5.4.8.10–11. The direct boot shim keeps XIP connected throughout.
    pub(super) fn direct_rom_call(&mut self, core_id: u32, code: [u8; 2]) -> Option<()> {
        let core = if core_id == 0 {
            &mut self.core0
        } else {
            &mut self.core1
        };
        let CpuCore::Arm(cpu) = core else { return None };
        if &code == b"OA" {
            let [buffer, len, command, ..] = cpu.reg.r;
            let result = self.direct_otp_access(buffer, len, command);
            let cpu = if core_id == 0 {
                &mut self.core0
            } else {
                &mut self.core1
            };
            let CpuCore::Arm(cpu) = cpu else { return None };
            cpu.reg.r[0] = result as u32;
            cpu.reg.set_pc(cpu.reg.lr() & !1);
            return Some(());
        }
        let qmi = self.periph.qmi.as_mut()?;
        if qmi.xip_blocked() {
            return None;
        }
        let (offset, arg, len) = (cpu.reg.r[0] as usize, cpu.reg.r[1], cpu.reg.r[2] as usize);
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
        cpu.reg.set_pc(cpu.reg.lr() & !1);
        Some(())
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
}
