//! USB boot, or BOOTSEL mode (RP2040 §2.8.4). With a mask ROM image the ROM provides the drive.
//! Without one, core 0 sleeps at the ROM function that starts USB boot, and `mimop` does what the
//! drive does with a UF2 file.
use super::{Rp2040System, WriteKind};
use crate::bootrom::{BootMode, direct::USB_BOOT};
use mimop::{
    board::LoadResult,
    time::Tick,
    usb::{Status, UsbHost},
};
use mimop_rp_common::usb::{boot, uf2};

const FLASH: u32 = 0x1000_0000;
const RULES: uf2::Rules = uf2::Rules {
    chip: "RP2040",
    families: &[0xe48b_ff56],
    flash: FLASH..0x1100_0000,
    ram: 0x2000_0000..0x2004_2000,
    skips_marked: false,
};
const STACK: u32 = 0x2004_2000;
const MAGIC: u32 = 0xb007_c0d3;

impl Rp2040System {
    /// The name of the USB drive, while the chip is in BOOTSEL mode.
    pub fn boot_drive(&self) -> Option<&'static str> {
        if self.periph.xosc.power.held() {
            return None;
        }
        let cpu = &self.core0.cpu;
        let shown = match self.boot_mode {
            BootMode::DirectElf => {
                cpu.pc == USB_BOOT && self.core0.is_sleeping() && !self.periph.watchdog.forced()
            }
            BootMode::RomFlash(_) => self.bus.rom().contains(cpu.pc) && boot::drive_ready(self),
        };
        shown.then_some("RPI-RP2")
    }

    /// Copies a UF2 file to the drive. The chip then restarts into the new firmware.
    pub fn copy_to_boot_drive(&mut self, file: &[u8]) -> Result<(), String> {
        if self.boot_drive().is_none() {
            return Err("the RP2040 is not in BOOTSEL mode".into());
        }
        if matches!(self.boot_mode, BootMode::RomFlash(_)) {
            let held = self.bootsel();
            return self.copy_to_rom(file, held);
        }
        let binary = uf2::read(file, &RULES)?;
        self.store(&binary)?;
        if !binary.ram {
            self.boot_params = self.flash_program();
        }
        self.reboot(binary.ram.then(|| binary.start()));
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
        let binary = uf2::read(file, &RULES)?;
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
        let start = if binary.ram {
            super::BootParams {
                entry_point: binary.start() & !1,
                initial_sp: STACK,
                vtor: 0,
            }
        } else {
            self.flash_program()
                .ok_or("the UF2 file has no RP2040 program")?
        };
        let cpu = &mut self.core0.cpu;
        (cpu.pc, cpu.sp_main) = (start.entry_point, start.initial_sp);
        let now = self.current_tick.0;
        self.core0.scs.write(0xe000_ed08, start.vtor, now);
        self.set_boot_params(start.entry_point, start.initial_sp, start.vtor);
        self.refresh_system_deadline();
        result.entry_point = start.entry_point;
        Ok(result)
    }

    fn flash_program(&self) -> Option<super::BootParams> {
        let table =
            crate::boot2::select_vector_table(&self.bus, true, &[FLASH, FLASH + 0x100]).ok()?;
        Some(super::BootParams {
            entry_point: table.entry_point,
            initial_sp: table.initial_sp,
            vtor: table.vtor,
        })
    }

    fn store(&mut self, binary: &uf2::Binary) -> Result<(), String> {
        if binary.ram {
            for (address, page) in &binary.pages {
                self.bus.sram_mut().load(*address, page.as_slice());
            }
        } else {
            let size = self.bus.flash().size();
            if !self.image_loaded {
                // Blank flash. An ELF file for the same chip starts from zeros.
                self.bus.flash_storage_mut().as_mut_slice().fill(0xff);
            }
            let flash = &mut self.periph.qspi.flash;
            let array = self.bus.flash_storage_mut().as_mut_slice();
            binary
                .program(FLASH, size, |offset, len, data| {
                    mimop_rp_common::xip::rom_update(flash, array, offset, len, data)
                })
                .ok_or("the UF2 file does not fit the flash")?;
            self.periph.qspi.rom_flush();
            self.bus.mark_all_stale();
        }
        self.image_loaded = true;
        if let Some(store) = &mut self.lenient_mmio {
            store.clear_all();
        }
        self.flush_code_caches();
        Ok(())
    }

    /// The watchdog resets all but the oscillators. `start` is an address in RAM, `None` boots
    /// from flash.
    fn reboot(&mut self, start: Option<u32>) {
        let now = self.current_tick.0;
        self.periph.psm.write(8, 0x1fffc, WriteKind::Normal);
        let watchdog = &mut self.periph.watchdog;
        watchdog.set_scratch(4, start.map_or(0, |_| MAGIC));
        if let Some(pc) = start {
            watchdog.set_scratch(5, (pc | 1) ^ MAGIC.wrapping_neg());
            watchdog.set_scratch(6, STACK);
            watchdog.set_scratch(7, pc | 1);
        }
        watchdog.write(0, 1 << 31, WriteKind::Set, now);
        self.refresh_system_deadline();
    }

    /// `reset_usb_boot()`. The reset enters USB boot.
    pub(crate) fn reboot_to_usb(&mut self, core: usize, disable: u32) -> Result<(), String> {
        if disable & 1 != 0 {
            return Err("reset_usb_boot without the USB drive needs the boot ROM".into());
        }
        // Waking the core runs the ROM function again.
        if !self.periph.watchdog.forced() {
            self.reboot(Some(USB_BOOT));
        }
        let core = if core == 0 {
            &mut self.core0
        } else {
            &mut self.core1
        };
        core.set_wfi_sleeping(true);
        Ok(())
    }

    pub(super) fn start_usb_boot(&mut self) {
        self.core0.cpu.pc = USB_BOOT;
        self.core0.cpu.sp_main = STACK;
        self.core0.set_wfi_sleeping(true);
    }
}
