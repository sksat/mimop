//! RP2040 §2.8.3.1. Guest Thumb routines keep memory accesses, exceptions
//! and interruption points visible to both execution paths.
mod float;
use crate::bus::FlatMemory;

const LOOKUP: &[u16] = &[
    0x8802, 0x2a00, 0xd003, 0x428a, 0xd003, 0x3004, 0xe7f8, 0x2000, 0x4770, 0x8840, 0x4770,
];
const COPY: &[u16] = &[
    0xb411, 0x2a00, 0xd005, 0x780b, 0x7003, 0x3001, 0x3101, 0x3a01, 0xd1f9, 0xbc11, 0x4770,
];
const FILL: &[u16] = &[
    0x4603, 0x2a00, 0xd003, 0x7019, 0x3301, 0x3a01, 0xd1fb, 0x4770,
];
const POPCOUNT: &[u16] = &[
    0x2100, 0x2200, 0x0840, 0x4151, 0x2800, 0xd1fb, 0x4608, 0x4770,
];
const REVERSE: &[u16] = &[
    0x2120, 0x2200, 0x0840, 0x4152, 0x3901, 0xd1fb, 0x4610, 0x4770,
];
const CLZ: &[u16] = &[
    0x2100, 0x0040, 0xd202, 0x3101, 0x2920, 0xd1fa, 0x4608, 0x4770,
];
const CTZ: &[u16] = &[
    0x2100, 0x0840, 0xd202, 0x3101, 0x2920, 0xd1fa, 0x4608, 0x4770,
];
const RETURN: &[u16] = &[0x4770];
const STOP: &[u16] = &[0xbe00, 0x4770];
const FUNCTIONS: &[(&[u8; 2], &str, &[u16])] = &[
    (b"MC", "memcpy", COPY),
    (b"C4", "memcpy44", COPY),
    (b"MS", "memset", FILL),
    (b"S4", "memset4", FILL),
    (b"P3", "popcount32", POPCOUNT),
    (b"R3", "reverse32", REVERSE),
    (b"L3", "clz32", CLZ),
    (b"T3", "ctz32", CTZ),
    (b"IF", "connect_internal_flash", RETURN),
    (b"EX", "flash_exit_xip", STOP),
    (b"CX", "flash_enter_cmd_xip", RETURN),
    (b"FC", "flash_flush_cache", STOP),
    (b"RE", "flash_range_erase", STOP),
    (b"RP", "flash_range_program", STOP),
    (b"UB", "reset_usb_boot", STOP),
];

const CODE: u32 = 0x200;
const STRIDE: u32 = 32;
/// `reset_usb_boot`, the last function.
pub(crate) const USB_BOOT: u32 = CODE + (FUNCTIONS.len() as u32 - 1) * STRIDE;
const FLOAT: u32 = 0x600;

pub(crate) fn install(rom: &mut FlatMemory, version: u8) {
    let words = |rom: &mut FlatMemory, addr: u32, values: &[u16]| {
        for (i, v) in values.iter().enumerate() {
            rom.load(addr + i as u32 * 2, &v.to_le_bytes());
        }
    };
    rom.load(0x10, &[b'M', b'u', 1, version]);
    words(rom, 0x14, &[0x100, 0x180, 0x81]);
    words(rom, 0x80, LOOKUP);
    for (index, (code, _, body)) in FUNCTIONS.iter().enumerate() {
        let pc = CODE + index as u32 * STRIDE;
        words(
            rom,
            0x100 + index as u32 * 4,
            &[u16::from_le_bytes(**code), pc as u16 | 1],
        );
        words(rom, pc, body);
    }
    for (i, code) in [b"SF", b"SD"].iter().enumerate() {
        if version == 1 && i == 1 {
            break;
        }
        let table = 0x400 + i as u32 * 0x100;
        words(
            rom,
            0x180 + i as u32 * 4,
            &[u16::from_le_bytes(**code), table as u16],
        );
        let size = if version == 1 { 21 } else { 32 };
        words(rom, table - 2, &[size as u16]);
        for slot in 0..size {
            if matches!(slot, 4 | 5) || slot == 18 && version < 3 {
                continue;
            }
            let pc = FLOAT + i as u32 * 128 + slot * 4;
            rom.load(table + slot * 4, &(pc | 1).to_le_bytes());
            words(rom, pc, STOP);
        }
    }
}

fn flash_call(
    bus: &mut crate::bus::ArbitratedBus,
    q: &mut crate::qspi::Qspi,
    name: &str,
    args: [u32; 3],
) -> Option<()> {
    let [offset, source, count] = args;
    if name == "flash_flush_cache" {
        q.rom_flush();
    } else {
        let (len, program) = match name {
            "flash_range_erase" => (source as usize, None),
            "flash_range_program" => {
                let start = source.checked_sub(bus.sram().base())? as usize;
                (
                    count as usize,
                    Some(
                        bus.sram()
                            .as_slice()
                            .get(start..start.checked_add(count as usize)?)?
                            .to_vec(),
                    ),
                )
            }
            _ => return None,
        };
        mimop_rp_common::xip::rom_update(
            &mut q.flash,
            bus.flash_storage_mut().as_mut_slice(),
            offset as usize,
            len,
            program.as_deref(),
        )?;
    }
    bus.mark_all_stale();
    bus.set_xip_gate(!q.needs_lookup());
    Some(())
}

impl crate::system::Rp2040System {
    pub(crate) fn rom_call(&mut self, core_id: usize) -> Option<Result<(), String>> {
        let cpu = if core_id == 0 {
            &mut self.core0.cpu
        } else {
            &mut self.core1.cpu
        };
        if (FLOAT..FLOAT + 256).contains(&cpu.pc) {
            let version = self.bus.rom().read8(0x13)?;
            let slot = (cpu.pc - FLOAT) % 128 / 4;
            let call = if cpu.pc < FLOAT + 128 {
                float::single
            } else {
                float::double
            };
            cpu.pc += 2;
            return Some(call(&mut cpu.r, slot, version));
        }
        let name = trap(cpu.pc)?;
        if cpu.pc == USB_BOOT {
            let disable = cpu.r[1];
            return Some(self.reboot_to_usb(core_id, disable));
        }
        if name == "flash_exit_xip" {
            cpu.pc += 2;
            self.init_flash_spi();
            return Some(Ok(()));
        }
        if flash_call(
            &mut self.bus,
            &mut self.periph.qspi,
            &name,
            [cpu.r[0], cpu.r[1], cpu.r[2]],
        )
        .is_some()
        {
            cpu.pc += 2;
            Some(Ok(()))
        } else {
            Some(Err(format!("RP2040 boot ROM: {name}")))
        }
    }
}

fn trap(pc: u32) -> Option<String> {
    let offset = pc.checked_sub(CODE)?;
    let (_, name, body) = FUNCTIONS.get((offset / STRIDE) as usize)?;
    (offset.is_multiple_of(STRIDE) && *body == STOP).then(|| name.to_string())
}
#[cfg(test)]
mod tests {
    use crate::system::Rp2040System;

    fn call(sys: &mut Rp2040System, ptr: u32, args: [u32; 3]) -> u32 {
        assert_eq!(ptr & 1, 1);
        let cpu = &mut sys.core0.cpu;
        cpu.pc = ptr - 1;
        cpu.lr = 0x2000_0001;
        cpu.sp_main = 0x2000_1000;
        cpu.r[..3].copy_from_slice(&args);
        for _ in 0..512 {
            sys.step_one();
            if sys.core0.cpu.pc == 0x2000_0000 {
                return sys.core0.cpu.r[0];
            }
            assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
        }
        panic!("ROM did not return")
    }
    fn lookup(sys: &mut Rp2040System, offset: u32, code: &[u8; 2]) -> u32 {
        let ptr = sys.bus.rom().read16(0x18).unwrap();
        let table = sys.bus.rom().read16(offset).unwrap();
        call(
            sys,
            ptr.into(),
            [table.into(), u16::from_le_bytes(*code).into(), 0],
        )
    }
    // RP2040 §2.8.3.2 Tables 170–171. Enter through the SDK data lookup.
    #[test]
    fn float_abi() {
        let mut s = Rp2040System::new();
        let sf = lookup(&mut s, 0x16, b"SF");
        let sd = lookup(&mut s, 0x16, b"SD");
        for (off, x, y, want) in [
            (0, 1f32.to_bits(), 2f32.to_bits(), 3f32.to_bits()),
            (8, 1, 2f32.to_bits(), 0),
            (0x18, (-1f32).to_bits(), 0, f32::NEG_INFINITY.to_bits()),
            (0x1c, (-1.5f32).to_bits(), 0, (-2i32) as u32),
            (0x20, 0.5f32.to_bits(), 16, 32768),
            (0x24, f32::NAN.to_bits(), 0, u32::MAX),
            (0x54, 0, 1f32.to_bits(), u32::MAX),
        ] {
            let ptr = s.bus.rom().read32(sf + off).unwrap();
            assert_eq!(call(&mut s, ptr, [x, y, 0]), want);
        }
        let ptr = s.bus.rom().read32(sd + 0xc).unwrap();
        s.core0.cpu.r[3] = 0x40000000;
        assert_eq!(call(&mut s, ptr, [0, 0x40180000, 0]), 0);
        assert_eq!(s.core0.cpu.r[1], 0x40080000);
        let ptr = s.bus.rom().read32(sd + 0x48).unwrap();
        call(&mut s, ptr, [0; 3]);
        assert_eq!(s.core0.cpu.r[..4], [0, 0, 0, 0x3ff00000]);
    }
    #[test]
    fn exit_xip_selects_flash_for_boot2() {
        let mut s = Rp2040System::new();
        let exit = lookup(&mut s, 0x14, b"EX");
        call(&mut s, exit, [0; 3]);
        for (offset, value) in [(0x10, 1), (0x14, 6), (0, 7 << 16), (8, 1)] {
            assert_eq!(s.periph.qspi.ssi.peek_reg(offset), value);
        }
    }
    #[test]
    fn sdk_lookup_and_calls() {
        let mut s = Rp2040System::new();
        assert_eq!(lookup(&mut s, 0x14, b"ZZ"), 0);
        assert_eq!(lookup(&mut s, 0x16, b"MC"), 0);
        for code in [b"SF", b"SD"] {
            let addr = lookup(&mut s, 0x16, code);
            assert_ne!(addr, 0);
            assert_eq!(s.bus.rom().read32(addr).unwrap() & 1, 1);
        }
        for (code, x, y) in [
            (b"P3", 0x1234, 5),
            (b"R3", 1, 1 << 31),
            (b"L3", 2, 30),
            (b"T3", 16, 4),
            (b"L3", 0, 32),
            (b"T3", 0, 32),
        ] {
            let ptr = lookup(&mut s, 0x14, code);
            assert_eq!(call(&mut s, ptr, [x, 0, 0]), y);
        }
        let src = 0x2000_0020;
        for (fill, copy) in [(b"MS", b"MC"), (b"S4", b"C4")] {
            let ptr = lookup(&mut s, 0x14, fill);
            assert_eq!(call(&mut s, ptr, [src, 0x75, 7]), src);
            let ptr = lookup(&mut s, 0x14, copy);
            assert_eq!(call(&mut s, ptr, [src + 8, src, 7]), src + 8);
            assert_eq!(s.bus.sram().read32(src + 12), Some(0x00757575));
        }
        let erase = lookup(&mut s, 0x14, b"RE");
        call(&mut s, erase, [0, 4096, 0]);
        let program = lookup(&mut s, 0x14, b"RP");
        call(&mut s, program, [0, src, 256]);
        assert_eq!(s.bus.flash().read32(0x1000_0000), Some(0x75757575));
        // RP2040 §2.6.3.2. FC publishes the modified data.
        let flush = lookup(&mut s, 0x14, b"FC");
        call(&mut s, flush, [0; 3]);
        assert_eq!(s.bus.xip().read32(0x10000000), Some(0x75757575));
        let ptr = lookup(&mut s, 0x14, b"UB");
        assert_eq!(ptr, super::USB_BOOT | 1);
    }
}
