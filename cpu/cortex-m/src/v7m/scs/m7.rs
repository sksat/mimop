use super::*;
use crate::v7m::CortexM7;

/// STM32H743 Cortex-M7 r1p1 (PM0253).
///
/// Stage 1 keeps memory coherent regardless of CCR.IC/DC, with no cache timing.
/// ITCM, DTCM and the AHB peripheral port stay enabled.
///
/// PM0253 Rev 6 Tables 50, 58 pp.192, 201 (BP reads high), Tables 77, 81
/// pp.217, 220 (16 KiB caches), Tables 104–106 pp.245–248 (access control).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CortexM7r1p1Scs {
    fp: FpRegisters,
    actlr: u32,
    csselr: u32,
    itcm_options: u32,
    dtcm_options: u32,
    cacr: u32,
    ahbscr: u32,
    mpu: Pmsa<16>,
    dwt_locked: bool,
}

impl Default for CortexM7r1p1Scs {
    fn default() -> Self {
        Self {
            fp: FpRegisters::default(),
            actlr: 0,
            csselr: 0,
            itcm_options: 0,
            dtcm_options: 0,
            cacr: 0,
            // PM0253 Rev 6 §4.9.4 Table 108 p.250. INITCOUNT resets to one.
            ahbscr: 0x800,
            mpu: Pmsa::default(),
            // DDI 0489 r1p1 lists DWT_LAR. A cold reset sets the lock (DDI 0553B D1.2.65).
            dwt_locked: true,
        }
    }
}

impl FpCore for CortexM7r1p1Scs {
    fn fp(&self) -> &FpRegisters {
        &self.fp
    }
    fn fp_mut(&mut self) -> &mut FpRegisters {
        &mut self.fp
    }
}

impl CoreScs for CortexM7r1p1Scs {
    type Profile = CortexM7;
    // PM0253 §2.2, Cortex-M7 memory map: the PPB includes external debug space.
    const PRIVILEGED_PPB_END: u32 = 0xe010_0000;
    type Mpu = Pmsa<16>;
    fn mpu(&self) -> &Self::Mpu {
        &self.mpu
    }
    fn mpu_mut(&mut self) -> &mut Self::Mpu {
        &mut self.mpu
    }
    const SUPPORTS_BFHFNMIGN: bool = true;
    const CCR_RESET: u32 = 0x0004_0200;
    const VTOR_MASK: u32 = 0xffff_ff80; // PM0253 TBLOFF[31:7]
    fn dwt_locked(&self) -> Option<bool> {
        Some(self.dwt_locked)
    }
    fn lock_dwt(&mut self, locked: bool) {
        self.dwt_locked = locked;
    }
    fp_context!();

    fn extra_ccr_bits(value: u32) -> u32 {
        (1 << 18) | (value & 0x0003_0000)
    }

    fn unsupported_write(offset: u32, value: u32) -> Option<&'static str> {
        // PM0253 §4.8. L1 D-cache has 4 ways [31:30] and 128 sets [11:5].
        if matches!(offset, 0xf60 | 0xf6c | 0xf74) {
            return if value & 0xe != 0 {
                Some("unpredictable: cache set/way level must be 0 (L1)")
            } else if value & !0xc000_0fe0 != 0 {
                Some("unpredictable: cache set/way reserved bits must be zero")
            } else {
                None
            };
        }
        if value & 1 != 0 {
            return None;
        }
        match offset {
            0xf90 => Some("unsupported: ITCMCR.EN=0"),
            0xf94 => Some("unsupported: DTCMCR.EN=0"),
            0xf98 => Some("unsupported: AHBPCR.EN=0"),
            _ => None,
        }
    }

    fn read(&self, offset: u32) -> Option<u32> {
        Some(match offset {
            0x008 => self.actlr,
            0xd00 => CortexM7::CPUID,
            0xd40..=0xd70 if offset & 3 == 0 => {
                CortexM7::FEATURE_IDS[((offset - 0xd40) / 4) as usize]
            }
            0xd78 => 0x0900_0003,
            0xd7c => 0x8303_c003,
            // Retain absent level selections without advertising a phantom cache.
            0xd80 => match self.csselr {
                0 => 0xf00f_e019,
                1 => 0xf01f_e009,
                _ => 0,
            },
            0xd84 => self.csselr,
            0xf40 => CortexM7::MVFR0,
            0xf44 => CortexM7::MVFR1,
            0xf48 => CortexM7::MVFR2,
            // PM0253 §4.8. Coherent memory and decode keys containing the
            // fetched halfwords make maintenance unnecessary. RAZ also
            // accepts writes through the shared read-only register fallback.
            0xf50 | 0xf58 | 0xf5c | 0xf60 | 0xf64 | 0xf68 | 0xf6c | 0xf70 | 0xf74 | 0xf78 => 0,
            0xf90 => 0x39 | self.itcm_options,
            0xf94 => 0x41 | self.dtcm_options,
            0xf98 => 0x0b,
            0xf9c => self.cacr,
            0xfa0 => self.ahbscr,
            0xfa8 => 0, // No asynchronous bus faults to clear.
            _ => return self.fp.read(offset),
        })
    }

    fn write(&mut self, offset: u32, value: u32) -> bool {
        match offset {
            // Stored only, no pipeline model. DISDI and DISISSCH1 each span five bits.
            0x008 => self.actlr = value & 0x1fff_fc04,
            0xd84 => self.csselr = value & 0xf,
            0xf90 => self.itcm_options = value & 6,
            0xf94 => self.dtcm_options = value & 6,
            0xf9c => self.cacr = value & 7,
            0xfa0 => self.ahbscr = value & 0xffff,
            _ => return self.fp.write(offset, value),
        }
        true
    }
}
