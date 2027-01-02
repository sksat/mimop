use super::*;
use WriteKind::Normal;

const REF_HZ: u64 = 12_000_000;
const LOCK1: u16 = LOCK_WORDS + 1;

/// Firmware that drives the block as `varm_otp.c` of the boot ROM does.
struct Firmware {
    otp: Otp,
    now: u64,
    nonsecure: bool,
}

impl Firmware {
    fn new() -> Self {
        Self {
            otp: Otp::default(),
            now: 0,
            nonsecure: false,
        }
    }

    fn access(&self) -> Access {
        Access {
            now: self.now,
            nonsecure: self.nonsecure,
            e28: false,
            ref_hz: REF_HZ,
        }
    }

    fn read(&mut self, off: u32) -> u32 {
        let access = self.access();
        self.otp.read(off, access).unwrap()
    }

    fn write(&mut self, off: u32, value: u32) {
        let access = self.access();
        assert!(self.otp.write(off, value, Normal, access));
    }

    fn data(&mut self, offset: u32) -> Result<u32, ()> {
        let access = self.access();
        self.otp.read_data(0x4013_0000 + offset, 3, access)
    }

    fn raw(&mut self, row: u16) -> Result<u32, ()> {
        self.data(0x4000 + 4 * u32::from(row))
    }

    fn instruction(&mut self, word: u32) {
        self.write(SBPI_INSTR, EXEC | word);
        for _ in 0..1000 {
            if self.read(SBPI_STATUS) & INSTR_DONE != 0 {
                self.write(SBPI_STATUS, INSTR_DONE | INSTR_MISS);
                return;
            }
            self.now += 1;
        }
        panic!("the instruction does not finish");
    }

    fn write_byte(&mut self, target: u8, register: usize, value: u32) {
        let command = 0xc0 | register as u32;
        self.instruction(
            IS_WR | HAS_PAYLOAD | u32::from(target) << 16 | command << 8 | value & 0xff,
        );
    }

    fn read_byte(&mut self, target: u8, register: usize) -> u8 {
        let command = 0x80 | register as u32;
        self.instruction(HAS_PAYLOAD | u32::from(target) << 16 | command << 8);
        self.read(SBPI_RDATA) as u8
    }

    fn command(&mut self, command: u32) {
        self.instruction(IS_WR | u32::from(PMC) << 16 | command << 8);
    }

    /// Program through the raw path of the boot ROM, or let the macro compute the check bits.
    fn program(&mut self, row: u16, value: u32, ecc: bool) {
        self.write(USR, 0);
        self.write_byte(DAP, DAP_DPCR, u32::from(!ecc));
        self.write_byte(PMC, CQ, if ecc { 0 } else { 0x0a });
        self.write_byte(DAP, CQ, u32::from(row));
        self.write_byte(DAP, CQ + 1, u32::from(row >> 8));
        self.write_byte(DAP, DAP_DR0, value);
        self.write_byte(DAP, DAP_DR1, value >> 8);
        self.write_byte(DAP, DAP_ECC, value >> 16);
        self.command(1);
        while self.read_byte(PMC, PMC_STATUS) & PMC_BUSY != 0 {}
        self.command(2);
        self.write(USR, DCTRL);
    }

    fn program_majority(&mut self, row: u16, value: u8) {
        self.program(row, u32::from(value) * 0x01_0101, false);
    }

    fn program_critical(&mut self, flag: u32) {
        for row in CRIT1..CRIT1 + 8 {
            self.program(row, flag, false);
        }
    }

    fn program_key(&mut self, key: u16, value: [u16; 8]) {
        for (n, half) in (0..).zip(value) {
            self.program(KEYS + 8 * key + n, u32::from(half), true);
        }
        self.program_majority(KEY_FLAGS + key, 1);
    }

    fn enter_key(&mut self, value: [u16; 8]) {
        for (n, pair) in (0..).zip(value.as_chunks::<2>().0) {
            self.write(
                CRT_KEY + 4 * n,
                u32::from(pair[0]) | u32::from(pair[1]) << 16,
            );
        }
    }
}

// §13.5.5, table 1352.
#[test]
fn a_blank_device_has_its_factory_locks() {
    let mut f = Firmware::new();
    for (page, lock) in [
        (0, 0x5),
        (1, 0x4),
        (2, 0x4),
        (3, 0),
        (61, 0),
        (62, 4),
        (63, 4),
    ] {
        assert_eq!(f.read(4 * page), lock, "page {page}");
    }
    assert_eq!(f.raw(LOCK1), Ok(0x15_1515));
    assert_eq!(f.raw(0x100), Ok(0));
    assert_eq!(f.read(USR), DCTRL);
    assert_eq!(f.read(CRITICAL), 0);
}

// §13.10. Checked against `zlib.crc32` over rows 0x00 to 0x35.
#[test]
fn page_0_describes_the_device() {
    for (gpios, crc) in [(30, 0xbe88_3a63), (48, 0xbb9c_dcc9)] {
        let mut f = Firmware::new();
        f.otp.preload_info(gpios);
        let mut row = |row: u32| {
            let pair = f.data(2 * (row & !1))?;
            Ok::<_, ()>(pair >> (16 * (row & 1)) & 0xffff)
        };
        assert_eq!(row(0x10), Ok(11_000));
        assert_eq!(row(0x11), Ok(32_768));
        assert_eq!(row(0x18), Ok(gpios.into()));
        assert_eq!(row(0x36), Ok(crc & 0xffff));
        assert_eq!(row(0x37), Ok(crc >> 16));
    }
}

#[test]
fn data_apertures_use_their_own_row_width() {
    let mut f = Firmware::new();
    f.otp.preload_row(0, encode(0x5678));
    // Both apertures correct one wrong bit. Only the guarded one rejects two.
    f.otp.preload_row(1, encode(0xcdef) ^ 1 << 9);
    f.otp.preload_row(2, 0xab_0000 | 0x789a);
    for (offset, value) in [
        (0, Ok(0xcdef_5678)),
        (0x8000, Ok(0xcdef_5678)),
        (0x4000, Ok(encode(0x5678))),
        (0xc008, Ok(0xab_789a)),
        (4, Ok(0x789a)),
        (0x8004, Err(())),
    ] {
        assert_eq!(f.data(offset), value, "{offset:#x}");
    }
}

#[test]
fn programming_only_sets_bits_and_survives_a_reset() {
    let mut f = Firmware::new();
    f.program(0x200, 0x12_3456, false);
    assert!(f.now > PROGRAM_TIME);
    assert_eq!(f.raw(0x200), Ok(0x12_3456));
    f.program(0x200, 0x80_0001, false);
    assert_eq!(f.raw(0x200), Ok(0x92_3457));
    f.otp.reset_control(true);
    assert_eq!(f.raw(0x200), Ok(0x92_3457));
    assert_eq!(f.read(SBPI_STATUS), 0);
}

// §13.6. The second value needs a cleared bit, so the macro inverts the row.
#[test]
fn the_macro_adds_check_bits_and_repairs_the_polarity() {
    let mut f = Firmware::new();
    f.program(0x200, 0xbeef, true);
    assert_eq!(f.raw(0x200), Ok(encode(0xbeef)));
    assert_eq!(f.data(2 * 0x200).unwrap() & 0xffff, 0xbeef);
    f.program(0x202, 0x01_0000, false);
    let plain = encode(0x0003);
    assert_eq!(plain & 0x01_0000, 0, "choose a value that needs the repair");
    f.program(0x202, 0x0003, true);
    assert_eq!(f.raw(0x202), Ok(!plain & 0xff_ffff));
    assert_eq!(f.data(0x8000 + 2 * 0x202), Ok(0x0003));
}

#[test]
fn a_lock_rejects_programming_and_raises_the_interrupt() {
    let mut f = Firmware::new();
    f.write(4 * 8, 1);
    f.write(INTE, WR_FAIL);
    assert_eq!(f.otp.due(), u64::MAX);
    f.program(0x200, 1, false);
    assert_eq!(f.raw(0x200), Ok(0));
    assert_eq!(f.read(INTS), WR_FAIL);
    assert!(f.otp.irq());
    f.write(INTR, WR_FAIL);
    assert!(!f.otp.irq());
    // The locks only advance.
    f.write(4 * 8, 0);
    assert_eq!(f.read(4 * 8), 1);
    f.write(4 * 8, 2);
    assert_eq!(f.raw(0x200), Ok(u32::MAX));
    assert_eq!(f.data(0xc000 + 4 * 0x200), Err(()));
    assert_eq!(f.read(INTR), RD_SEC_FAIL);
}

#[test]
fn completion_raises_the_flag_until_the_controller_stops() {
    let mut f = Firmware::new();
    f.write(INTE, FLAG_IRQ);
    f.write(USR, 0);
    f.write_byte(DAP, CQ + 1, 2);
    f.command(1);
    assert!(f.otp.busy() && !f.otp.irq());
    let due = f.otp.due();
    f.now = due;
    assert_eq!(f.read(INTS), FLAG_IRQ);
    assert_eq!(f.read(SBPI_STATUS) & FLAG, FLAG);
    f.command(2);
    assert_eq!(f.read(INTR), 0);
}

// §13.3.2. DCTRL selects who owns the access port.
#[test]
fn reads_and_programming_exclude_each_other() {
    let mut f = Firmware::new();
    f.write_byte(DAP, DAP_DR0, 0x5a);
    assert_eq!(f.read_byte(DAP, DAP_DR0), 0);
    f.write(USR, 0);
    assert_eq!(f.raw(0x200), Err(()));
    assert_eq!(f.read(INTR), DCTRL_FAIL);
    f.write_byte(DAP, DAP_DR0, 0x5a);
    assert_eq!(f.read_byte(DAP, DAP_DR0), 0x5a);
    f.write(USR, DCTRL | PD);
    assert_eq!(f.raw(0x200), Ok(0));
    assert_eq!(f.data(0xc000 + 4 * 0x200), Err(()));
}

#[test]
fn long_payloads_use_the_data_registers() {
    let mut f = Firmware::new();
    f.write(USR, 0);
    for n in 0..4 {
        f.write(SBPI_WDATA + 4 * n, 0x0302_0100 + n * 0x0404_0404);
    }
    let size = |bytes: u32| (bytes - 1) << 24;
    let target = u32::from(DAP) << 16;
    f.instruction(IS_WR | HAS_PAYLOAD | size(16) | target | 0xc0 << 8);
    f.write(
        SBPI_INSTR,
        EXEC | HAS_PAYLOAD | size(6) | target | 0x84 << 8,
    );
    f.now += 1000;
    let status = f.read(SBPI_STATUS);
    assert_eq!(status & (RDATA_VLD | INSTR_DONE), RDATA_VLD | INSTR_DONE);
    assert_eq!(status >> 16, 9, "the last byte on the bus");
    assert_eq!(f.read(SBPI_RDATA), 0x0706_0504);
    assert_eq!(f.read(SBPI_RDATA + 4), 0x0908);
    assert_eq!(f.read(SBPI_RDATA), 0, "a read clears the register");
}

#[test]
fn an_instruction_is_missed_while_another_runs() {
    let mut f = Firmware::new();
    f.write(SBPI_INSTR, EXEC | u32::from(PMC) << 16);
    f.write(SBPI_INSTR, EXEC | u32::from(PMC) << 16);
    assert_eq!(f.read(SBPI_STATUS), INSTR_MISS);
    // Two bytes at 12 MHz.
    f.now = 2 * SYS_CLK_HZ / REF_HZ - 1;
    assert_eq!(f.read(SBPI_STATUS), INSTR_MISS);
    f.otp.defer(10);
    f.now += 10;
    assert_eq!(f.read(SBPI_STATUS), INSTR_MISS);
    f.now += 1;
    assert_eq!(f.read(SBPI_STATUS), INSTR_MISS | INSTR_DONE);
}

// §13.4. Three of eight copies suffice, and the register follows the next reset.
#[test]
fn critical_flags_are_latched_at_reset() {
    let mut f = Firmware::new();
    for (copies, expected) in [(2, 0), (3, 1 << 2)] {
        f.program(CRIT1 + copies, 1 << 2, false);
        f.program(CRIT1, 1 << 2, false);
        f.otp.reset_control(true);
        assert_eq!(f.read(CRITICAL), expected);
    }
    for copy in 0..3 {
        // Page 0 is read-only from the factory.
        f.program(CRIT0 + copy, 2, false);
        assert_eq!(f.raw(CRIT0 + copy), Ok(0));
        f.otp.preload_row(CRIT0 + copy, 2);
    }
    f.otp.reset_control(true);
    assert_eq!(f.read(CRITICAL), 1 << 17 | 1 << 2);
}

// §13.5.2.
#[test]
fn page_keys_grant_their_level() {
    const WRITE: [u16; 8] = [1, 2, 3, 4, 5, 6, 7, 0x8000];
    const READ: [u16; 8] = [0x100; 8];
    for hidden in [false, true] {
        let mut f = Firmware::new();
        f.program(0x200, 0x1234, false);
        f.program_key(1, WRITE);
        f.program_key(2, READ);
        let no_key = if hidden { 1 << 6 } else { 0 };
        f.program_majority(LOCK_WORDS + 2 * 8, 2 << 3 | 1 | no_key);
        assert_eq!(f.raw(0x200), Ok(0x1234), "the keys wait for a reset");
        f.otp.reset_control(true);
        assert_eq!(f.read(KEY_VALID), 0b110);
        assert_eq!(f.raw(KEYS + 8), Ok(u32::MAX), "valid keys are hidden");
        let locked = if hidden { u32::MAX } else { 0x1234 };
        assert_eq!(f.raw(0x200), Ok(locked));
        f.enter_key(READ);
        assert_eq!(f.read(CRT_KEY), 0);
        assert_eq!(f.raw(0x200), Ok(0x1234));
        f.program(0x200, 1 << 20, false);
        assert_eq!(f.raw(0x200), Ok(0x1234));
        f.enter_key(WRITE);
        f.program(0x200, 1 << 20, false);
        assert_eq!(f.raw(0x200), Ok(0x10_1234));
    }
}

// §13.7.
#[test]
fn the_rma_flag_hides_the_user_pages() {
    let mut f = Firmware::new();
    f.otp.preload_row(0xc0, 1);
    f.otp.preload_row(1, 1);
    assert_eq!(f.raw(0xc0), Ok(1));
    f.program_majority(LOCK_WORDS + 2 * 63, RMA);
    f.otp.reset_control(true);
    assert_eq!(f.raw(1), Ok(1));
    assert_eq!(f.raw(0xc0), Ok(u32::MAX));
    assert_eq!(f.raw(KEYS), Ok(u32::MAX));
    assert_eq!(f.read(DBG) >> 12 & 1, 1);
}

#[test]
fn nonsecure_accesses_only_reach_their_locks_and_rows() {
    let mut f = Firmware::new();
    f.otp.preload_row(0x200, 0x1234);
    f.nonsecure = true;
    f.write(4 * 8, 0xf);
    assert_eq!(f.read(4 * 8), 0xc);
    assert_eq!(f.raw(0x200), Ok(u32::MAX));
    let access = f.access();
    assert_eq!(f.otp.read(USR, access), None);
    assert!(!f.otp.write(USR, 0, Normal, access));
    f.nonsecure = false;
    assert_eq!(f.read(INTR), RD_NSEC_FAIL);
    assert_eq!(f.raw(0x200), Ok(0x1234));
}

#[test]
fn bootdis_outlives_one_reset() {
    let mut f = Firmware::new();
    f.write(BOOTDIS, 2);
    assert_eq!(f.read(BOOTDIS), 2);
    f.otp.reset_control(false);
    assert_eq!(f.read(BOOTDIS), 1);
    f.write(BOOTDIS, 1);
    assert_eq!(f.read(BOOTDIS), 0);
}

// §3.5.9.
#[test]
fn debug_follows_flags_keys_and_overrides() {
    const SECURE: [u16; 8] = [5; 8];
    const NONSECURE: [u16; 8] = [6; 8];
    let access = |core, secure, misc| DebugAccess {
        core: [core; 2],
        secure: [secure; 2],
        misc,
    };
    let open = access(true, true, true);
    let nonsecure = access(true, false, true);
    let closed = access(false, false, false);

    let mut f = Firmware::new();
    assert_eq!(f.otp.debug_access(None), open);
    f.program_critical(1 << 1);
    f.otp.reset_control(true);
    assert_eq!(f.otp.debug_access(None), nonsecure);
    f.write(DEBUGEN, 0b0010);
    assert_eq!(f.otp.debug_access(None).secure, [true, false]);
    f.program_critical(1 << 2);
    f.otp.reset_control(false);
    assert_eq!(
        f.otp.debug_access(None),
        closed,
        "DEBUGEN needs the core too"
    );
    f.write(DEBUGEN, 0x10f);
    assert_eq!(f.otp.debug_access(None), open);
    f.write(DEBUGEN_LOCK, 0x10f);
    f.write(DEBUGEN, 0);
    assert_eq!(f.otp.debug_access(None), open);
    f.otp.reset_control(true);
    assert_eq!(f.otp.debug_access(None), closed);

    let mut f = Firmware::new();
    f.program_key(6, NONSECURE);
    f.otp.reset_control(true);
    for (key, expected) in [
        (None, closed),
        (Some(SECURE), closed),
        (Some(NONSECURE), open),
    ] {
        assert_eq!(f.otp.debug_access(key), expected);
    }
    f.program_key(5, SECURE);
    f.otp.reset_control(true);
    for (key, expected) in [
        (None, closed),
        (Some(NONSECURE), nonsecure),
        (Some(SECURE), open),
    ] {
        assert_eq!(f.otp.debug_access(key), expected);
    }
}

/// §3.9. Critical flags, the stepping, the default architecture and whether it can change.
#[test]
fn critical_flags_restrict_the_architecture() {
    const NO_ARM: u32 = 1;
    const NO_RISCV: u32 = 2;
    const SECURE: u32 = 1;
    const BOOT_RISCV: u32 = 8;
    for (crit0, crit1, revision, expected) in [
        (0, 0, "A4", Some((0, true))),
        (0, BOOT_RISCV, "A4", Some((3, true))),
        (NO_RISCV, 0, "A4", Some((0, false))),
        (0, SECURE, "A4", Some((0, false))),
        (NO_ARM, 0, "A4", Some((0, true))),
        (NO_ARM, 0, "A2", Some((3, false))),
        (NO_ARM | NO_RISCV, 0, "A4", None),
        (NO_RISCV, BOOT_RISCV, "A4", None),
    ] {
        let mut otp = Otp::default();
        otp.set_stepping(revision);
        for copy in 0..8 {
            otp.preload_row(CRIT0 + copy, crit0);
            otp.preload_row(CRIT1 + copy, crit1);
        }
        let case = format!("{crit0} {crit1} {revision}");
        assert_eq!(otp.invalid_architecture(), expected.is_none(), "{case}");
        let Some((default, free)) = expected else {
            continue;
        };
        assert_eq!(otp.reg(ARCHSEL), default, "{case}");
        otp.select_architecture(default ^ 3);
        assert_eq!(otp.reg(ARCHSEL) != default, free, "{case}");
        otp.reset_control(false);
        assert_eq!(otp.reg(ARCHSEL) != default, free, "{case}");
        otp.reset_chip();
        assert_eq!(otp.reg(ARCHSEL), default, "{case}");
    }
}
