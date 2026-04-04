//! AVR register snapshot for CLI/debug output.

use essiun_core::board::{RegEntry, RegValue, Registers};

/// AVR CPU register snapshot.
#[derive(Debug, Clone)]
pub struct Snapshot {
    /// R0-R31: 8-bit general-purpose registers.
    pub r: [u8; 32],
    /// Stack pointer (byte address).
    pub sp: u16,
    /// Program counter (word address).
    pub pc: u32,
    /// Status register (SREG): I|T|H|S|V|N|Z|C.
    pub sreg: u8,
}

const REG_NAMES: [&str; 32] = [
    "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12", "r13", "r14",
    "r15", "r16", "r17", "r18", "r19", "r20", "r21", "r22", "r23", "r24", "r25", "r26", "r27",
    "r28", "r29", "r30", "r31",
];

impl Registers for Snapshot {
    fn get(&self, name: &str) -> Option<RegValue> {
        let name = name.to_ascii_lowercase();
        match name.as_str() {
            "sp" => Some(RegValue::U16(self.sp)),
            "sreg" => Some(RegValue::U8(self.sreg)),
            "pc" => Some(RegValue::U32(self.pc * 2)), // byte address
            _ => {
                let idx = name.strip_prefix('r')?.parse::<usize>().ok()?;
                if idx < 32 {
                    Some(RegValue::U8(self.r[idx]))
                } else {
                    None
                }
            }
        }
    }

    fn iter_entries(&self) -> Vec<RegEntry> {
        let mut entries = Vec::with_capacity(35);
        for (i, name) in REG_NAMES.iter().enumerate() {
            entries.push(RegEntry {
                name,
                value: RegValue::U8(self.r[i]),
            });
        }
        entries.push(RegEntry {
            name: "sp",
            value: RegValue::U16(self.sp),
        });
        entries.push(RegEntry {
            name: "sreg",
            value: RegValue::U8(self.sreg),
        });
        entries.push(RegEntry {
            name: "pc",
            value: RegValue::U32(self.pc * 2),
        });
        entries
    }

    fn arch_name(&self) -> &'static str {
        "AVR"
    }

    fn pc_byte_addr(&self) -> u32 {
        self.pc * 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Snapshot {
        let mut r = [0u8; 32];
        r[0] = 0xFF;
        r[26] = 0x10; // XL
        r[27] = 0x01; // XH
        Snapshot {
            r,
            sp: 0x08FF,
            pc: 0x0100,        // word address
            sreg: 0b0100_0010, // Z + V
        }
    }

    #[test]
    fn get_gpr_u8() {
        let regs = sample();
        assert_eq!(regs.get("r0"), Some(RegValue::U8(0xFF)));
        assert_eq!(regs.get("r31"), Some(RegValue::U8(0)));
        assert_eq!(regs.get("R0"), Some(RegValue::U8(0xFF))); // case-insensitive
    }

    #[test]
    fn get_sp_u16() {
        let regs = sample();
        assert_eq!(regs.get("sp"), Some(RegValue::U16(0x08FF)));
    }

    #[test]
    fn get_pc_byte_addr() {
        let regs = sample();
        // PC is returned as byte address (word * 2)
        assert_eq!(regs.get("pc"), Some(RegValue::U32(0x0200)));
    }

    #[test]
    fn get_sreg() {
        let regs = sample();
        assert_eq!(regs.get("sreg"), Some(RegValue::U8(0b0100_0010)));
    }

    #[test]
    fn get_unknown() {
        let regs = sample();
        assert_eq!(regs.get("lr"), None); // no LR on AVR
        assert_eq!(regs.get("x0"), None); // RISC-V name
        assert_eq!(regs.get("r32"), None); // out of range
    }

    #[test]
    fn iter_count() {
        let regs = sample();
        assert_eq!(regs.iter_entries().len(), 35); // 32 GPR + sp + sreg + pc
    }

    #[test]
    fn display_width() {
        assert_eq!(format!("{}", RegValue::U8(0xFF)), "0xFF");
        assert_eq!(format!("{}", RegValue::U16(0x08FF)), "0x08FF");
    }
}
