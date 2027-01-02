//! OTP array, its programming interface and its access control, datasheet §13.
//!
//! Rows survive every reset. The power-up state machine copies the critical flags, the access
//! keys and the page locks out of the array, so programming them takes effect at the next reset
//! of the block (§3.5.9, §13.3.4).
//!
//! The registers behind the SBPI bridge belong to an IP block without public documentation. Their
//! numbers and the programming sequence follow `varm_otp.c` and `bootrom_otp.h` of the boot ROM.
//! The durations are this emulator's choice.
use crate::timer::SYS_CLK_HZ;
use mimop_rp_common::write_kind::WriteKind;
use std::collections::BTreeMap;

const SBPI_INSTR: u32 = 0x100;
const SBPI_WDATA: u32 = 0x104;
const SBPI_RDATA: u32 = 0x114;
const SBPI_STATUS: u32 = 0x124;
const USR: u32 = 0x128;
const DBG: u32 = 0x12c;
const BIST: u32 = 0x134;
const CRT_KEY: u32 = 0x138;
const CRITICAL: u32 = 0x148;
const KEY_VALID: u32 = 0x14c;
const DEBUGEN: u32 = 0x150;
const DEBUGEN_LOCK: u32 = 0x154;
const ARCHSEL: u32 = 0x158;
const ARCHSEL_STATUS: u32 = 0x15c;
const BOOTDIS: u32 = 0x160;
const INTR: u32 = 0x164;
const INTE: u32 = 0x168;
const INTF: u32 = 0x16c;
const INTS: u32 = 0x170;

const EXEC: u32 = 1 << 30;
const IS_WR: u32 = 1 << 29;
const HAS_PAYLOAD: u32 = 1 << 28;

const RDATA_VLD: u32 = 1;
const INSTR_DONE: u32 = 1 << 4;
const INSTR_MISS: u32 = 1 << 8;
const FLAG: u32 = 1 << 12;

const DCTRL: u32 = 1;
const PD: u32 = 1 << 4;

const FLAG_IRQ: u32 = 1;
const WR_FAIL: u32 = 1 << 1;
const DCTRL_FAIL: u32 = 1 << 2;
const RD_SEC_FAIL: u32 = 1 << 3;
const RD_NSEC_FAIL: u32 = 1 << 4;

const DAP: u8 = 0x02;
const PMC: u8 = 0x3a;
const DAP_DR0: usize = 0x00;
const DAP_DR1: usize = 0x01;
const DAP_ECC: usize = 0x20;
const DAP_DPCR: usize = 0x3a;
/// The row address on the DAP, the stage selection on the PMC.
const CQ: usize = 0x3c;
const PMC_STATUS: usize = 0x3f;
const PMC_BUSY: u8 = 0x80;
/// PMC CQ bits that skip the ECC and polarity stages.
const SKIP_ENCODING: u8 = 0x0a;
const ECC_DISABLE: u8 = 1;

/// Time to program one row.
const PROGRAM_TIME: u64 = SYS_CLK_HZ / 20_000;

const KEYS: u16 = 0xf40;
const KEY_FLAGS: u16 = 0xf78;
const LOCK_WORDS: u16 = 0xf80;
const CRIT0: u16 = 0x38;
const CRIT1: u16 = 0x40;
const RMA: u8 = 1 << 7;
pub(crate) const ROWS: u16 = 4096;

const INACCESSIBLE: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Instruction {
    done: u64,
    word: u32,
    data: [u8; 16],
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Programming {
    done: u64,
    row: u16,
    value: u32,
}

/// What the power-up state machine keeps outside the register file.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Boot {
    /// The key fields of each page lock word.
    keys_of_page: Vec<u8>,
    /// Keys 1 to 6 whose valid flag was set.
    keys: [Option<[u16; 8]>; 6],
}

/// Who accesses the block, and when.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Access {
    pub now: u64,
    pub nonsecure: bool,
    /// Errata RP2350-E28.
    pub e28: bool,
    /// The clock of the SBPI bridge.
    pub ref_hz: u64,
}

/// How `otp_access()` of the boot ROM treats a row.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RomAccess {
    pub write: bool,
    pub ecc: bool,
    /// Errata RP2350-E15.
    pub e15: bool,
    /// Errata RP2350-E28.
    pub e28: bool,
}

/// Debug features left enabled by the OTP flags, keys and `DEBUGEN`, §3.5.9.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DebugAccess {
    /// The Mem-AP of each core works at all.
    pub core: [bool; 2],
    /// It may issue Secure accesses and halt Secure code.
    pub secure: [bool; 2],
    /// The CTI and the APB-AP of the RISC-V Debug Module.
    pub misc: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Otp {
    regs: Vec<u32>,
    rows: BTreeMap<u16, u32>,
    boot: Boot,
    dap: Vec<u8>,
    pmc: Vec<u8>,
    instruction: Option<Instruction>,
    programming: Option<Programming>,
    /// The PMC signals completion until it is stopped.
    flag: bool,
    /// Stepping A2, where `ARM_DISABLE` still works.
    arm_disable: bool,
}

/// The architectures that the critical flags leave to `ARCHSEL`, §3.9.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArchRule {
    Free {
        default: u32,
    },
    Forced(u32),
    /// Decoded as invalid since stepping A3. The chip does not boot.
    Invalid,
}

impl Default for Otp {
    fn default() -> Self {
        let mut rows = BTreeMap::new();
        // §13.5.5. Locks programmed during manufacturing test.
        for (page, locks) in [(0, 0x15), (1, 0x04), (2, 0x04), (62, 0x04), (63, 0x14)] {
            rows.insert(LOCK_WORDS + 2 * page + 1, locks * 0x01_0101);
        }
        let mut otp = Self {
            regs: vec![0; 256],
            rows,
            boot: Boot::default(),
            dap: vec![0; 64],
            pmc: vec![0; 64],
            instruction: None,
            programming: None,
            flag: false,
            arm_disable: false,
        };
        otp.reset_chip();
        otp
    }
}

fn page_of(row: u16) -> usize {
    usize::from(if row >= LOCK_WORDS {
        (row - LOCK_WORDS) / 2
    } else {
        row / 64
    })
}

/// §13.6.2. Six check bits above the data.
pub(crate) fn encode(data: u16) -> u32 {
    const PARITY: [u32; 6] = [0xad5b, 0x366d, 0xc78e, 0x07f0, 0xf800, 0x1f_ffff];
    PARITY
        .iter()
        .enumerate()
        .fold(u32::from(data), |word, (i, mask)| {
            word | ((word & mask).count_ones() & 1) << (16 + i)
        })
}

/// §13.6.1. Invert the row when a bit that must be clear is already set.
pub(crate) fn repair_polarity(word: u32, present: u32) -> u32 {
    if present & !word != 0 {
        !word & 0xff_ffff
    } else {
        word
    }
}

impl Otp {
    fn reg(&self, offset: u32) -> u32 {
        self.regs[(offset / 4) as usize]
    }

    fn reg_mut(&mut self, offset: u32) -> &mut u32 {
        &mut self.regs[(offset / 4) as usize]
    }

    pub(crate) fn raw(&self, row: u16) -> u32 {
        self.rows.get(&row).copied().unwrap_or(0) & 0xff_ffff
    }

    // §13.6.1–2. Undo polarity repair before checking the shortened Hamming code.
    pub(crate) fn ecc(&self, row: u16) -> Option<u16> {
        let raw = self.raw(row);
        let code = if raw & 0xc0_0000 == 0xc0_0000 {
            !raw
        } else {
            raw
        } & 0x3f_ffff;
        let syndrome = (encode(code as u16) ^ code) >> 16 & 31;
        let odd = code.count_ones() & 1 != 0;
        match (syndrome, odd) {
            (0, _) => Some(code as u16),
            (_, false) => None,
            (s, true) if s.is_power_of_two() => Some(code as u16),
            (s, true) => (0..16)
                .find(|i| encode(1 << i) >> 16 & 31 == s)
                .map(|i| code as u16 ^ 1 << i),
        }
    }

    fn majority(&self, row: u16) -> u8 {
        let x = self.raw(row);
        let (a, b, c) = (x, x >> 8, x >> 16);
        ((a & b) | (b & c) | (a & c)) as u8
    }

    /// §13.4. A flag is set when at least three of its eight copies are.
    fn critical(&self, row: u16, bits: u32) -> u32 {
        (0..bits)
            .filter(|bit| (0..8).filter(|i| self.raw(row + i) >> bit & 1 != 0).count() >= 3)
            .map(|bit| 1 << bit)
            .sum()
    }

    /// The register effects of the power-up state machine, §13.3.4.
    fn power_up(&mut self) {
        *self.reg_mut(CRITICAL) = self.critical(CRIT1, 7) | self.critical(CRIT0, 2) << 16;
        for i in 0..6 {
            let valid = self.majority(KEY_FLAGS + 1 + i) & 1 != 0;
            self.boot.keys[usize::from(i)] = valid.then(|| {
                std::array::from_fn(|n| self.ecc(KEYS + 8 * (i + 1) + n as u16).unwrap_or(0))
            });
        }
        *self.reg_mut(KEY_VALID) = (1..=6)
            .filter(|&i| self.boot.keys[i - 1].is_some())
            .map(|i| 1 << i)
            .sum();
        self.boot.keys_of_page = (0..64)
            .map(|page| self.majority(LOCK_WORDS + 2 * page))
            .collect();
        for page in 0..64 {
            self.regs[usize::from(page)] =
                u32::from(self.majority(LOCK_WORDS + 2 * page + 1)) & 0xf;
        }
    }

    /// The reset of the switched core power domain.
    pub fn reset_chip(&mut self) {
        self.reset_control(true);
        *self.reg_mut(ARCHSEL) = match self.arch_rule() {
            ArchRule::Free { default } | ArchRule::Forced(default) => default,
            ArchRule::Invalid => 0,
        };
    }

    pub(crate) fn set_stepping(&mut self, revision: &str) {
        self.arm_disable = revision == "A2";
    }

    fn arch_rule(&self) -> ArchRule {
        const ARM: u32 = 0;
        const RISCV: u32 = 3;
        let set = |bit: u32| self.reg(CRITICAL) >> bit & 1 != 0;
        let [secure_boot, boot_riscv, no_arm, no_riscv] = [0, 3, 16, 17].map(set);
        if self.arm_disable && no_arm {
            ArchRule::Forced(RISCV)
        } else if !self.arm_disable && no_riscv && (no_arm || boot_riscv) {
            ArchRule::Invalid
        } else if no_riscv || secure_boot {
            ArchRule::Forced(ARM)
        } else {
            let default = if boot_riscv { RISCV } else { ARM };
            ArchRule::Free { default }
        }
    }

    pub(crate) fn invalid_architecture(&self) -> bool {
        self.arch_rule() == ArchRule::Invalid
    }

    /// Write `ARCHSEL`. Values that the flags forbid have no effect.
    pub(crate) fn select_architecture(&mut self, value: u32) {
        *self.reg_mut(ARCHSEL) = match self.arch_rule() {
            ArchRule::Free { .. } => value & 3,
            ArchRule::Forced(value) => value,
            ArchRule::Invalid => 0,
        };
    }

    /// The cores already run in this architecture, as after the restart that the boot ROM does for
    /// an image of the other one.
    pub(crate) fn start_as(&mut self, value: u32) {
        self.select_architecture(value);
        *self.reg_mut(ARCHSEL_STATUS) = value;
    }

    /// Whether `ARCHSEL` selects RISC-V for a core.
    pub(crate) fn selects_riscv(&self, core: usize) -> bool {
        self.reg(ARCHSEL) >> core & 1 != 0
    }

    /// The warm reset of a core ends.
    pub(crate) fn sample_architecture(&mut self, core: usize) {
        let bit = 1 << core;
        let selected = self.reg(ARCHSEL) & bit;
        let status = self.reg_mut(ARCHSEL_STATUS);
        *status = *status & !bit | selected;
    }

    /// Reset the block and read its configuration again. `cold` is the processor cold reset,
    /// which alone resets `DEBUGEN` and `DEBUGEN_LOCK`. `ARCHSEL` keeps its value, because the
    /// cores sample it on the way out of this reset.
    pub fn reset_control(&mut self, cold: bool) {
        let debug = [DEBUGEN, DEBUGEN_LOCK].map(|r| (r, if cold { 0 } else { self.reg(r) }));
        let arch = [ARCHSEL, ARCHSEL_STATUS].map(|r| (r, self.reg(r)));
        let keep = debug.into_iter().chain(arch);
        let keep: Vec<_> = keep.collect();
        let bootdis = self.reg(BOOTDIS);
        self.regs.fill(0);
        for (register, value) in keep {
            *self.reg_mut(register) = value;
        }
        // BOOTDIS outlives the power-down that it protects.
        *self.reg_mut(BOOTDIS) = (bootdis | bootdis >> 1) & 1;
        *self.reg_mut(USR) = DCTRL;
        *self.reg_mut(BIST) = 0x0fff_0000;
        self.dap.fill(0);
        self.pmc.fill(0);
        self.instruction = None;
        self.programming = None;
        self.flag = false;
        self.power_up();
        self.select_architecture(self.reg(ARCHSEL));
    }

    /// Reset only what belongs to the processor cold reset.
    pub fn reset_processor_controls(&mut self) {
        *self.reg_mut(DEBUGEN) = 0;
        *self.reg_mut(DEBUGEN_LOCK) = 0;
    }

    /// The device information that manufacturing test leaves in page 0. The IDs stay zero.
    pub(crate) fn preload_info(&mut self, gpios: u16) {
        const ROSC_CALIB: u16 = 0x10;
        const LPOSC_CALIB: u16 = 0x11;
        const NUM_GPIOS: u16 = 0x18;
        const INFO_CRC0: u16 = 0x36;

        let mut set = |row, value| self.set_row(row, encode(value));
        set(ROSC_CALIB, (super::clocks::ROSC_HZ / 1000) as u16);
        set(LPOSC_CALIB, super::clocks::LPOSC_HZ as u16);
        set(NUM_GPIOS, gpios);
        let info = (0..INFO_CRC0).flat_map(|row| (self.raw(row) as u16).to_le_bytes());
        let crc = !info.fold(u32::MAX, |crc, byte| {
            (0..8).fold(crc ^ u32::from(byte), |crc, _| {
                (crc >> 1) ^ (0xedb8_8320 * (crc & 1))
            })
        });
        self.set_row(INFO_CRC0, encode(crc as u16));
        self.set_row(INFO_CRC0 + 1, encode((crc >> 16) as u16));
    }

    /// Set a row as if it had been programmed before power-up.
    pub fn preload_row(&mut self, row: u16, value: u32) {
        self.set_row(row, value);
        self.reset_chip();
    }

    fn set_row(&mut self, row: u16, value: u32) {
        if value == 0 {
            self.rows.remove(&row);
        } else {
            self.rows.insert(row, value);
        }
    }

    fn key_entered(&self, key: u8) -> bool {
        let Some(Some(key)) = usize::from(key)
            .checked_sub(1)
            .and_then(|i| self.boot.keys.get(i))
        else {
            return false;
        };
        (0..8).all(|n| (self.regs[CRT_KEY as usize / 4 + n / 2] >> (16 * (n % 2))) as u16 == key[n])
    }

    /// §13.5.2. The level that a page's keys leave, whatever its locks say.
    fn key_level(&self, page: usize) -> u32 {
        let lock = self.boot.keys_of_page[page];
        let (write, read) = (lock & 7, lock >> 3 & 7);
        if write == 0 && read == 0 || self.key_entered(write) {
            0
        } else if self.key_entered(read) || lock & 0x40 == 0 {
            1
        } else {
            INACCESSIBLE
        }
    }

    /// 0: read/write, 1: read-only, 2: inaccessible, §13.5.1.
    fn level(&self, row: u16, nonsecure: bool, e28: bool) -> u32 {
        let page = page_of(row);
        let lock = self.regs[page] >> if nonsecure { 2 } else { 0 } & 3;
        let lock = lock.min(INACCESSIBLE);
        if row >= LOCK_WORDS {
            // §13.5.4. Locks never hide a lock word. Keys can.
            let key_page = if e28 { usize::from(row / 64) } else { page };
            return lock.min(1).max(self.key_level(key_page));
        }
        let key = (row.wrapping_sub(KEYS) / 8).wrapping_sub(1);
        let hidden = row >= KEYS
            && self
                .boot
                .keys
                .get(usize::from(key))
                .is_some_and(Option::is_some);
        // The register description of the flag names pages 3 through 61. §13.7 exempts 61 once.
        let decommissioned = self.boot.keys_of_page[63] & RMA != 0 && (3..=61).contains(&page);
        if hidden || decommissioned {
            return INACCESSIBLE;
        }
        lock.max(self.key_level(page))
    }

    /// Read through one of the data apertures. `lanes` names the 16-bit halves that matter to a
    /// guarded read. The error is a bus fault.
    pub(crate) fn read_data(
        &mut self,
        address: u32,
        lanes: u32,
        Access {
            now,
            nonsecure,
            e28,
            ..
        }: Access,
    ) -> Result<u32, ()> {
        self.sync(now, e28);
        if self.reg(USR) & DCTRL == 0 {
            *self.reg_mut(INTR) |= DCTRL_FAIL;
            return Err(());
        }
        let raw = address & 0x4000 != 0;
        let guarded = address & 0x8000 != 0;
        let row = ((address & 0x3ffc) / if raw { 4 } else { 2 }) as u16;
        if row >= ROWS {
            return Ok(0);
        }
        if self.reg(USR) & PD != 0 {
            // No reference current: the consistency check of a guarded read fails.
            return if guarded { Err(()) } else { Ok(0) };
        }
        if self.level(row, nonsecure, e28) >= INACCESSIBLE {
            *self.reg_mut(INTR) |= if nonsecure { RD_NSEC_FAIL } else { RD_SEC_FAIL };
            return if guarded { Err(()) } else { Ok(u32::MAX) };
        }
        if raw {
            return Ok(self.raw(row));
        }
        let mut word = 0;
        for lane in 0..2 {
            let half = match self.ecc(row + lane) {
                Some(value) => value,
                None if guarded && lanes >> lane & 1 != 0 => return Err(()),
                None => self.raw(row + lane) as u16,
            };
            word |= u32::from(half) << (16 * lane);
        }
        Ok(word)
    }

    /// `None` is a bus fault.
    pub(crate) fn read(&mut self, off: u32, access: Access) -> Option<u32> {
        self.sync(access.now, access.e28);
        // §13.3.2. Both security domains can read the locks. The rest is Secure.
        if access.nonsecure && off >= SBPI_INSTR {
            return None;
        }
        Some(match off {
            SBPI_RDATA..SBPI_STATUS => std::mem::take(self.reg_mut(off)),
            CRT_KEY..CRITICAL => 0,
            SBPI_STATUS => self.reg(off) | if self.flag { FLAG } else { 0 },
            DBG => {
                // The ring oscillator stops when the power-up state machine is done.
                self.reg(off) | 0b11 | u32::from(self.boot.keys_of_page[63] & RMA != 0) << 12
            }
            INTR => self.raised(),
            INTS => self.asserted(),
            _ => self.reg(off),
        })
    }

    pub(crate) fn critical_flags(&self) -> u32 {
        self.reg(CRITICAL)
    }

    /// False is a bus fault.
    pub(crate) fn write(&mut self, off: u32, value: u32, kind: WriteKind, access: Access) -> bool {
        self.sync(access.now, access.e28);
        if access.nonsecure && off >= SBPI_INSTR {
            return false;
        }
        let old = self.reg(off);
        let new = kind.apply(old, value);
        *self.reg_mut(off) = match off {
            0..SBPI_INSTR => old | new & if access.nonsecure { 0xc } else { 0xf },
            SBPI_INSTR => {
                if new & EXEC != 0 {
                    self.start_instruction(new, access);
                }
                new & 0x3fff_ffff
            }
            SBPI_STATUS => self.reg(off) & !(value & (RDATA_VLD | INSTR_DONE | INSTR_MISS)),
            USR => new & (DCTRL | PD),
            DBG => old & !(value & 1 << 2),
            // Nothing leaks in an ideal array, so the count stays zero.
            BIST => new & 0x1fff_0000,
            SBPI_WDATA..SBPI_RDATA | CRT_KEY..CRITICAL => new,
            DEBUGEN => {
                let locked = self.reg(DEBUGEN_LOCK);
                old & locked | new & 0x10f & !locked
            }
            DEBUGEN_LOCK => old | new & 0x10f,
            ARCHSEL => {
                self.select_architecture(new);
                self.reg(ARCHSEL)
            }
            BOOTDIS => (old | new & 2) & !(value & 1),
            INTR => old & !(value & 0x1e),
            INTE | INTF => new & 0x1f,
            _ => old,
        };
        true
    }

    fn raised(&self) -> u32 {
        // The PMC raises its flag to signal completion (§13.3.2).
        self.reg(INTR) | if self.flag { FLAG_IRQ } else { 0 }
    }

    fn asserted(&self) -> u32 {
        (self.raised() | self.reg(INTF)) & self.reg(INTE)
    }

    pub(crate) fn irq(&self) -> bool {
        self.asserted() != 0
    }

    /// When the interrupt line next needs attention.
    #[inline]
    pub(crate) fn due(&self) -> u64 {
        if self.reg(INTE) == 0 {
            return u64::MAX;
        }
        if self.irq() {
            return 0;
        }
        if self.reg(INTE) & (FLAG_IRQ | WR_FAIL) == 0 {
            return u64::MAX;
        }
        self.next().unwrap_or(u64::MAX)
    }

    fn next(&self) -> Option<u64> {
        let instruction = self.instruction.as_ref().map(|i| i.done);
        let programming = self.programming.as_ref().map(|p| p.done);
        instruction.into_iter().chain(programming).min()
    }

    /// Whether the bridge or the array needs its clock.
    pub(crate) fn busy(&self) -> bool {
        self.next().is_some()
    }

    /// The clock stood still for `time`.
    pub(crate) fn defer(&mut self, time: u64) {
        if let Some(i) = &mut self.instruction {
            i.done += time;
        }
        if let Some(p) = &mut self.programming {
            p.done += time;
        }
    }

    pub(crate) fn sync(&mut self, now: u64, e28: bool) {
        while let Some(at) = self.next().filter(|&at| at <= now) {
            if let Some(i) = self.instruction.take_if(|i| i.done == at) {
                self.execute(i);
            } else if let Some(p) = self.programming.take() {
                // The lock shim treats the bridge as Secure (§13.3.1).
                if self.reg(USR) & PD == 0 && self.level(p.row, false, e28) == 0 {
                    self.set_row(p.row, self.raw(p.row) | p.value);
                } else {
                    *self.reg_mut(INTR) |= WR_FAIL;
                }
                self.flag = true;
            }
        }
    }

    fn start_instruction(&mut self, word: u32, access: Access) {
        if self.instruction.is_some() {
            *self.reg_mut(SBPI_STATUS) |= INSTR_MISS;
            return;
        }
        let size = (word >> 24 & 15) as usize + 1;
        let mut data = [0; 16];
        if size == 1 {
            data[0] = word as u8;
        } else {
            let first = SBPI_WDATA as usize / 4;
            for (bytes, register) in data.chunks_mut(4).zip(&self.regs[first..first + 4]) {
                bytes.copy_from_slice(&register.to_le_bytes());
            }
        }
        // One clock for each byte on the bus: the target, the command and the payload.
        let bytes = 2 + if word & HAS_PAYLOAD != 0 {
            size as u64
        } else {
            0
        };
        self.instruction = Some(Instruction {
            done: access.now + (bytes * SYS_CLK_HZ).div_ceil(access.ref_hz.max(1)),
            word,
            data,
        });
    }

    fn execute(&mut self, Instruction { done, word, data }: Instruction) {
        *self.reg_mut(SBPI_STATUS) |= INSTR_DONE;
        let write = word & IS_WR != 0;
        let payload = word & HAS_PAYLOAD != 0;
        let size = (word >> 24 & 15) as usize + 1;
        let target = (word >> 16) as u8;
        let command = (word >> 8) as u8;
        let first = usize::from(command & 0x3f);
        // While DCTRL is set, the data interface owns the access port.
        let connected = self.reg(USR) & DCTRL == 0;
        let busy = self.programming.is_some();
        let registers = match target {
            DAP if connected => Some(&mut self.dap),
            PMC if connected => Some(&mut self.pmc),
            _ => None,
        };
        if !payload {
            if target == PMC && connected && write {
                match command {
                    1 => self.start_programming(done),
                    2 => {
                        self.programming = None;
                        self.flag = false;
                    }
                    _ => {}
                }
            }
            return;
        }
        if write {
            if let Some(registers) = registers.filter(|_| command >> 6 == 3) {
                for (i, &byte) in data[..size].iter().enumerate() {
                    registers[(first + i) % 64] = byte;
                }
            }
            return;
        }
        let mut reply = [0; 16];
        if let Some(registers) = registers.filter(|_| command >> 6 == 2) {
            for (i, byte) in reply[..size].iter_mut().enumerate() {
                let register = (first + i) % 64;
                *byte = match (target, register) {
                    (PMC, PMC_STATUS) if busy => PMC_BUSY,
                    (PMC, PMC_STATUS) => 0,
                    _ => registers[register],
                };
            }
        }
        for (i, bytes) in reply.chunks(4).enumerate() {
            *self.reg_mut(SBPI_RDATA + 4 * i as u32) =
                u32::from_le_bytes(bytes.try_into().unwrap());
        }
        let status = self.reg_mut(SBPI_STATUS);
        *status = *status & !0xff_0000 | RDATA_VLD | u32::from(reply[size - 1]) << 16;
    }

    fn start_programming(&mut self, now: u64) {
        if self.programming.is_some() {
            return;
        }
        self.flag = false;
        let row = u16::from_le_bytes([self.dap[CQ], self.dap[CQ + 1]]) % ROWS;
        let data = u16::from_le_bytes([self.dap[DAP_DR0], self.dap[DAP_DR1]]);
        let raw = self.pmc[CQ] & SKIP_ENCODING != 0 || self.dap[DAP_DPCR] & ECC_DISABLE != 0;
        let value = if raw {
            u32::from(data) | u32::from(self.dap[DAP_ECC]) << 16
        } else {
            repair_polarity(encode(data), self.raw(row))
        };
        self.programming = Some(Programming {
            done: now + PROGRAM_TIME,
            row,
            value,
        });
    }

    /// One row of `s_varm_api_hx_otp_access`, without the time that programming takes. The error
    /// is a status code of the boot ROM.
    pub(crate) fn rom_access(
        &mut self,
        row: u16,
        bytes: &mut [u8],
        RomAccess {
            write,
            ecc,
            e15,
            e28,
        }: RomAccess,
    ) -> Result<(), i32> {
        const NOT_PERMITTED: i32 = -4;
        const UNSUPPORTED_MODIFICATION: i32 = -18;

        let page = if e15 {
            usize::from(row / 64)
        } else {
            page_of(row)
        };
        let lock = self.regs[page] & if write { 3 } else { 2 };
        if lock != 0 || self.level(row, false, e28) >= INACCESSIBLE {
            return Err(NOT_PERMITTED);
        }
        let current = self.raw(row);
        if !write {
            if ecc {
                let value = self.ecc(row).unwrap_or(current as u16);
                bytes.copy_from_slice(&value.to_le_bytes());
            } else {
                bytes.copy_from_slice(&current.to_le_bytes());
            }
            return Ok(());
        }
        let value = if ecc {
            repair_polarity(encode(u16::from_le_bytes([bytes[0], bytes[1]])), current)
        } else {
            u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0])
        };
        if current & !value != 0 {
            return Err(UNSUPPORTED_MODIFICATION);
        }
        // The ROM does not look at the write failure flag.
        if self.level(row, false, e28) == 0 {
            self.set_row(row, value);
        } else {
            *self.reg_mut(INTR) |= WR_FAIL;
        }
        Ok(())
    }

    /// §3.5.9. `entered` is the key that the debug host pushed through the RP-AP.
    pub(crate) fn debug_access(&self, entered: Option<[u16; 8]>) -> DebugAccess {
        let [secure_key, nonsecure_key] = [4, 5].map(|i| self.boot.keys[i]);
        let matches = |key: Option<[u16; 8]>| key.is_some() && key == entered;
        let locked = (secure_key.is_some() || nonsecure_key.is_some())
            && !matches(secure_key)
            && !matches(nonsecure_key);
        let secure_locked = if secure_key.is_some() {
            !matches(secure_key)
        } else {
            locked
        };
        let critical = self.reg(CRITICAL);
        let disabled = critical & 4 != 0 || locked;
        let secure_disabled = disabled || critical & 2 != 0 || secure_locked;
        let enable = |bit: u32| self.reg(DEBUGEN) >> bit & 1 != 0;
        let core = [0, 2].map(|bit| !disabled || enable(bit));
        DebugAccess {
            core,
            secure: [0, 1].map(|i| core[i] && (!secure_disabled || enable(2 * i as u32 + 1))),
            misc: !disabled || enable(8),
        }
    }
}

impl mimop::state::RestoreState for Otp {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        let shape = self.regs.len() == 256
            && self.dap.len() == 64
            && self.pmc.len() == 64
            && self.boot.keys_of_page.len() == 64
            && self.rows.keys().all(|&row| row < ROWS)
            && self.programming.as_ref().is_none_or(|p| p.row < ROWS);
        if shape {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState("OTP".into()))
        }
    }
    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
#[path = "otp_tests.rs"]
mod tests;
