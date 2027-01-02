//! What the boot ROM starts after a reset (RP2350 §5.2), and USB boot, or BOOTSEL mode (§5.2.8).
//! With a mask ROM image the ROM provides the USB drive. Without one, core 0 sleeps in the ROM, and
//! `mimop` does what the drive does with a UF2 file.
use super::{Arch, CpuCore, Rp2350System, WriteKind};
use crate::{
    bootrom::{ARM_PARK, BootMode, hazard3},
    image_def::{self, BootTarget},
};
use mimop::{
    board::LoadResult,
    time::Tick,
    usb::{Status, UsbHost},
};
use mimop_rp_common::usb::{boot, uf2};

const FLASH: u32 = 0x1000_0000;
const SRAM: u32 = 0x2000_0000;
const STACK: u32 = 0x2008_2000;
const ABSOLUTE: u32 = 0xe48b_ff57;
const ARM: u32 = 0xe48b_ff59;
const RISCV: u32 = 0xe48b_ff5a;
const RULES: uf2::Rules = uf2::Rules {
    chip: "RP2350",
    // Absolute, data, Arm Secure and RISC-V. Without a partition table the ROM refuses images for
    // the Non-secure state (§5.5.3).
    families: &[ABSOLUTE, 0xe48b_ff58, ARM, RISCV],
    flash: FLASH..0x1200_0000,
    ram: SRAM..STACK,
    skips_marked: true,
};
const MAGIC: u32 = 0xb007_c0d3;
const RAM_IMAGE: u32 = 3;
const FLASH_UPDATE: u32 = 4;

#[derive(Clone, Copy)]
pub(super) enum Boot {
    Start(BootTarget),
    Usb,
    Halt(&'static str),
}

impl Rp2350System {
    /// The boot path of core 0 without a mask ROM image.
    pub(super) fn direct_boot(&mut self) -> Boot {
        let bootsel = self.bootsel();
        let w = &mut self.periph.sysctrl.watchdog;
        let magic = w.scratch(4) == MAGIC;
        if magic {
            w.set_scratch(4, 0);
        }
        let [p0, p1, check, sp, pc] = [2, 3, 5, 6, 7].map(|i| w.scratch(i));
        let riscv = self.periph.sysctrl.rom.otp.selects_riscv(0);
        let (vector, kind) = match magic && check == pc ^ 0x4ff8_3f2d {
            true if pc == MAGIC => (false, sp),
            vector => (vector, FLASH_UPDATE),
        };
        if vector {
            if riscv && pc & 1 != 0 {
                return Boot::Halt("unsupported watchdog boot target");
            }
            if !riscv && pc & 1 == 0 {
                // The ROM hangs this Arm core on a RISC-V-style PC.
                return Boot::Halt("watchdog boot vector lacks Thumb bit");
            }
            // The ROM resumes flash boot if this vector returns; this HLE entry does not model
            // that return path.
            return Boot::Start(BootTarget {
                pc: pc & !1,
                sp,
                vtor: 0,
                msplim: None,
                arch: if riscv { Arch::RiscV } else { Arch::Arm },
            });
        }
        let target = match kind {
            FLASH_UPDATE if !bootsel => self.boot_target,
            FLASH_UPDATE => None,
            2 if p0 & 1 != 0 => {
                return Boot::Halt("BOOTSEL mode without the USB drive needs the boot ROM");
            }
            2 => None,
            RAM_IMAGE => self.ram_image(p0, p1, riscv),
            _ => return Boot::Halt("unknown watchdog boot type"),
        };
        target.map_or(Boot::Usb, Boot::Start)
    }

    fn ram_image(&self, base: u32, size: u32, riscv: bool) -> Option<BootTarget> {
        let start = base.checked_sub(SRAM)? as usize;
        let sram = self.bus.sram().as_slice();
        let end = start.saturating_add(size as usize).min(sram.len());
        image_def::bootable(sram.get(start..end)?, base, riscv)
    }

    pub(super) fn start_core0(&mut self, boot: Boot) {
        match boot {
            Boot::Start(target) => match &mut self.core0 {
                CpuCore::Arm(core) if target.arch == Arch::Arm => {
                    core.reg.set_pc(target.pc);
                    core.reg.set_sp_main(target.sp);
                    core.reg.msplim = target.msplim.unwrap_or(0);
                    self.scs0.write(0xd08, target.vtor);
                }
                CpuCore::RiscV(hart) if target.arch == Arch::RiscV => {
                    hart.set_pc(target.pc);
                    hart.set_reg(2, target.sp);
                }
                CpuCore::Arm(_) => {
                    self.halt("the image is for the RISC-V cores, and the chip starts Arm");
                }
                CpuCore::RiscV(_) => {
                    self.halt("the image is for the Arm cores, and the chip starts RISC-V");
                }
            },
            Boot::Usb => {
                // §5.2.2: preparing for BOOTSEL erases the SRAM.
                self.bus.sram_mut().as_mut_slice().fill(0);
                match &mut self.core0 {
                    CpuCore::Arm(core) => {
                        core.reg.set_pc(ARM_PARK);
                        core.reg.set_sp_main(STACK);
                    }
                    CpuCore::RiscV(hart) => hart.set_pc(hazard3::PARK),
                }
                self.wfi_sleeping[0] = true;
            }
            Boot::Halt(reason) => self.halt(reason),
        }
    }

    fn halt(&mut self, reason: &str) {
        self.halted = true;
        self.halt_reason = Some(reason.into());
    }

    /// The name of the USB drive, while the chip is in BOOTSEL mode.
    pub fn boot_drive(&self) -> Option<&'static str> {
        if self.periph.sysctrl.xosc.power.held() {
            return None;
        }
        let (pc, park) = match &self.core0 {
            CpuCore::Arm(core) => (core.reg.pc(), ARM_PARK),
            CpuCore::RiscV(hart) => (hart.pc(), hazard3::PARK),
        };
        let shown = match self.boot_mode {
            // A core that waits for its reboot has executed the instruction at `park`.
            BootMode::DirectElf => {
                pc == park
                    && self.wfi_sleeping[0]
                    && self.periph.sysctrl.watchdog.watchdog_deadline() == u64::MAX
            }
            BootMode::RomFlash(_) => {
                pc < crate::bootrom::ROM_SIZE as u32 && boot::drive_ready(self)
            }
        };
        shown.then_some("RP2350")
    }

    /// Copies a UF2 file to the drive. The chip then restarts into the new firmware.
    pub fn copy_to_boot_drive(&mut self, file: &[u8]) -> Result<(), String> {
        if self.boot_drive().is_none() {
            return Err("the RP2350 is not in BOOTSEL mode".into());
        }
        if matches!(self.boot_mode, BootMode::RomFlash(_)) {
            let held = self.bootsel();
            return self.copy_to_rom(file, held);
        }
        let binary = self.read_uf2(file)?;
        self.store(&binary)?;
        let (kind, p0, p1) = if binary.ram {
            let start = binary.start() & !3;
            (RAM_IMAGE, start, (binary.end() - start).next_multiple_of(4))
        } else {
            self.find_program(binary.family)?;
            (FLASH_UPDATE, binary.start(), 0)
        };
        let now = self.current_tick.0;
        let s = &mut self.periph.sysctrl;
        if let Some(value) = core_selection(binary.family) {
            s.rom.otp.select_architecture(value);
        }
        // Everything but the processor cold reset, as in `reboot()`.
        s.psm.write(8, !1, WriteKind::Normal);
        let w = &mut s.watchdog;
        for (i, value) in [(2, p0), (3, p1), (4, MAGIC), (6, kind), (7, MAGIC)] {
            w.set_scratch(i, value);
        }
        w.set_scratch(5, MAGIC ^ 0x4ff8_3f2d);
        w.write(0, 1 << 31, WriteKind::Set, now);
        Ok(())
    }

    /// Starts the chip with BOOTSEL held and copies a UF2 file to the USB drive.
    pub fn boot_from_usb_drive(&mut self, file: &[u8]) -> Result<(), String> {
        let held = self.bootsel();
        self.set_bootsel(true);
        self.run_pin_reset();
        let result = if matches!(self.boot_mode, BootMode::RomFlash(_)) {
            self.copy_to_rom(file, held)
        } else {
            self.set_bootsel(held);
            self.copy_to_boot_drive(file)
        };
        self.set_bootsel(held);
        result
    }

    fn copy_to_rom(&mut self, file: &[u8], held: bool) -> Result<(), String> {
        boot::copy_uf2(self, file, |chip| {
            if chip.status() != Status::Detached {
                chip.set_bootsel(held);
            }
            chip.run_until_time(Tick(chip.time().0 + crate::timer::SYS_CLK_HZ / 1_000));
            if chip.is_halted() {
                return Err(chip.debug_summary());
            }
            Ok(())
        })
    }

    /// Loads a UF2 file before the first instruction, like [`load_elf`](Self::load_elf).
    pub fn load_uf2(&mut self, file: &[u8]) -> Result<LoadResult, String> {
        let binary = self.read_uf2(file)?;
        let rom = matches!(self.boot_mode, BootMode::RomFlash(_));
        if rom && binary.ram {
            return Err("the boot ROM starts a UF2 file for RAM only from its USB drive".into());
        }
        self.store(&binary)?;
        let mut result = LoadResult {
            segments_loaded: 1,
            bytes_loaded: binary.size(),
            entry_point: 0,
        };
        if rom {
            return Ok(result);
        }
        if binary.ram {
            let start = binary.start() & !3;
            let riscv = binary.family == RISCV;
            self.boot_target = self.ram_image(start, binary.end() - start, riscv);
        } else {
            self.find_program(binary.family)?;
        }
        let target = self
            .boot_target
            .ok_or("the UF2 file has no RP2350 program: it has no IMAGE_DEF")?;
        let riscv = target.arch == Arch::RiscV;
        self.periph
            .sysctrl
            .rom
            .otp
            .start_as(if riscv { 3 } else { 0 });
        for core in 0..2 {
            self.connect_core(core);
        }
        self.start_core0(Boot::Start(target));
        result.entry_point = target.pc;
        Ok(result)
    }

    fn read_uf2<'a>(&self, file: &'a [u8]) -> Result<uf2::Binary<'a>, String> {
        let rules = uf2::Rules {
            skips_marked: !self.errata.has(crate::errata::RP2350_E10),
            ..RULES
        };
        let binary = uf2::read(file, &rules)?;
        if !binary.ram
            && binary.family != ABSOLUTE
            && self.image_loaded
            && image_def::has_partition_table(self.bus.xip().as_slice())
        {
            return Err("the flash has a partition table: only the boot ROM can find the partition for the UF2 file".into());
        }
        Ok(binary)
    }

    /// Looks for an image in flash, like the boot ROM after the next reset.
    fn find_program(&mut self, family: u32) -> Result<(), String> {
        let otp = &self.periph.sysctrl.rom.otp;
        let riscv = core_selection(family).map_or(otp.selects_riscv(0), |v| v != 0);
        let flash = self.bus.xip().as_slice();
        self.boot_target = None;
        if let Some(defect) = image_def::direct_boot_defect(flash, riscv, self.errata) {
            return Err(defect.into());
        }
        self.boot_target = image_def::bootable(flash, FLASH, riscv);
        // SDK flash helpers copy the XIP re-entry routine from BOOTRAM.
        let bx_lr = 0x4770;
        let bootram = &mut self.periph.sysctrl.bootram;
        bootram.write(0, bx_lr, WriteKind::Normal);
        Ok(())
    }

    fn store(&mut self, binary: &uf2::Binary) -> Result<(), String> {
        if binary.ram {
            for (address, page) in &binary.pages {
                self.bus.sram_mut().load(*address, page.as_slice());
            }
        } else {
            let size = self.bus.xip().size();
            if !self.image_loaded {
                // Blank flash. An ELF file for the same chip starts from zeros.
                self.bus.flash_array_mut().as_mut_slice().fill(0xff);
            }
            let qmi = self.periph.qmi.as_mut().ok_or("the RP2350 has no flash")?;
            binary
                .program(FLASH, size, |offset, len, data| {
                    qmi.rom_update(&mut self.bus, offset, len, data)
                })
                .ok_or("the UF2 file does not fit the flash")?;
            qmi.rom_flush(&mut self.bus);
        }
        self.image_loaded = true;
        if let Some(store) = &mut self.lenient_mmio {
            store.clear_all();
        }
        self.decode_cache = super::DecodeCache::new();
        self.clear_block_cache();
        Ok(())
    }
}

/// The value of `ARCHSEL` that the drive selects for a family.
fn core_selection(family: u32) -> Option<u32> {
    match family {
        ARM => Some(0),
        RISCV => Some(3),
        _ => None,
    }
}
