use super::*;
impl Rp2350System {
    // §5.4.8.10–11. The direct boot shim keeps XIP connected throughout.
    pub(super) fn direct_flash_call(&mut self, core_id: u32, code: [u8; 2]) -> Option<()> {
        let core = if core_id == 0 {
            &mut self.core0
        } else {
            &mut self.core1
        };
        let CpuCore::Arm(cpu) = core else { return None };
        let qmi = self.periph.qmi.as_mut()?;
        if qmi.xip_blocked() {
            return None;
        }
        let (offset, arg, len) = (cpu.reg.r[0] as usize, cpu.reg.r[1], cpu.reg.r[2] as usize);
        match &code {
            b"IF" | b"EX" | b"CX" => (),
            b"RE" => {
                let end = offset.checked_add(arg as usize)?;
                self.bus
                    .xip_mut()
                    .as_mut_slice()
                    .get_mut(offset..end)?
                    .fill(0xff);
                qmi.cache_maintenance();
            }
            b"RP" => {
                let end = offset.checked_add(len)?;
                let start = arg.checked_sub(RP2350_MEMORY_MAP.sram_base)? as usize;
                let src = self
                    .bus
                    .sram()
                    .as_slice()
                    .get(start..start.checked_add(len)?)?
                    .to_vec();
                let dst = self.bus.xip_mut().as_mut_slice().get_mut(offset..end)?;
                for (byte, data) in dst.iter_mut().zip(src) {
                    *byte &= data;
                }
                qmi.cache_maintenance();
            }
            _ => return None,
        }
        cpu.reg.set_pc(cpu.reg.lr() & !1);
        Some(())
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
        assert_eq!(sys.direct_flash_call(0, *b"FC"), Some(()));
        assert_eq!(sys.bus.xip().read8(0x100000ff), Some(0xaa));
    }
}
