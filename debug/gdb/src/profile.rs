use super::*;
use arm_reg::*;
use std::{fmt::Write, sync::OnceLock};

#[derive(Clone, Copy)]
pub struct RegisterSpec {
    name: &'static str,
    first: u16,
    width: usize,
    feature: &'static str,
}
impl RegisterSpec {
    // Dn aliases S[2n] in the low word and S[2n+1] in the high word.
    pub(crate) fn words(self) -> std::ops::Range<u16> {
        self.first..self.first + (self.width / 4) as u16
    }
    pub(crate) fn size(self) -> usize {
        self.width
    }
}

pub trait CortexMProfile: Copy + Default + std::fmt::Debug + PartialEq + 'static {
    const TRIPLE: &'static str;
    fn layout() -> &'static [RegisterSpec];
    fn xml() -> &'static str;
    fn lldb_register_info(i: usize) -> Option<gdbstub::arch::lldb::RegisterInfo<'static>> {
        use gdbstub::arch::lldb::{Encoding, Format, Generic, Register, RegisterInfo};
        let Some(spec) = Self::layout().get(i) else {
            return Some(RegisterInfo::Done);
        };
        let fp = spec.width == 8;
        let general = (i < 16).then_some(i);
        Some(RegisterInfo::Register(Register {
            name: spec.name,
            alt_name: match i {
                13 => Some("r13"),
                14 => Some("r14"),
                15 => Some("r15"),
                16 => Some("cpsr"),
                _ => None,
            },
            bitsize: spec.width * 8,
            offset: Self::layout()[..i].iter().map(|r| r.width).sum(),
            encoding: if fp {
                Encoding::IEEE754
            } else {
                Encoding::Uint
            },
            format: if fp { Format::Float } else { Format::Hex },
            set: match spec.feature {
                "m-profile" => "General Purpose Registers",
                "m-system" => "System Registers",
                _ => "Floating Point Registers",
            },
            gcc: general,
            dwarf: general,
            generic: match i {
                0 => Some(Generic::Arg1),
                1 => Some(Generic::Arg2),
                2 => Some(Generic::Arg3),
                3 => Some(Generic::Arg4),
                7 => Some(Generic::Fp),
                13 => Some(Generic::Sp),
                14 => Some(Generic::Ra),
                15 => Some(Generic::Pc),
                16 => Some(Generic::Flags),
                _ => None,
            },
            container_regs: None,
            invalidate_regs: None,
        }))
    }
}

fn description(layout: &[RegisterSpec]) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0"?>
<!DOCTYPE target SYSTEM "gdb-target.dtd">
<target version="1.0">
  <architecture>arm</architecture>
"#,
    );
    let mut feature = "";
    for (i, r) in layout.iter().enumerate() {
        if feature != r.feature {
            if !feature.is_empty() {
                xml.push_str("  </feature>\n");
            }
            feature = r.feature;
            writeln!(xml, "  <feature name=\"org.gnu.gdb.arm.{feature}\">").unwrap();
        }
        let ty = match r.first {
            SP | MSP | PSP => "data_ptr",
            LR | PC => "code_ptr",
            S0..=S31 => "ieee_double",
            _ => "uint32",
        };
        writeln!(
            xml,
            "    <reg name=\"{}\" bitsize=\"{}\" regnum=\"{i}\" type=\"{ty}\"/>",
            r.name,
            r.width * 8
        )
        .unwrap();
    }
    xml.push_str("  </feature>\n</target>");
    xml
}

const V6: &[(&str, u16)] = &[("control", CONTROL)];
const V7: &[(&str, u16)] = &[
    ("basepri", BASEPRI),
    ("faultmask", FAULTMASK),
    ("control", CONTROL),
];
fn layout(system: &[(&'static str, u16)], vfp: bool) -> Vec<RegisterSpec> {
    let mut regs = Vec::new();
    let mut add = |feature, name, first, width| {
        regs.push(RegisterSpec {
            feature,
            name,
            first,
            width,
        })
    };
    for (name, id) in [
        ("r0", R0),
        ("r1", R1),
        ("r2", R2),
        ("r3", R3),
        ("r4", R4),
        ("r5", R5),
        ("r6", R6),
        ("r7", R7),
        ("r8", R8),
        ("r9", R9),
        ("r10", R10),
        ("r11", R11),
        ("r12", R12),
        ("sp", SP),
        ("lr", LR),
        ("pc", PC),
        ("xpsr", XPSR),
    ] {
        add("m-profile", name, id, 4);
    }
    for &(name, id) in [("msp", MSP), ("psp", PSP), ("primask", PRIMASK)]
        .iter()
        .chain(system)
    {
        add("m-system", name, id, 4);
    }
    if vfp {
        for (i, name) in [
            "d0", "d1", "d2", "d3", "d4", "d5", "d6", "d7", "d8", "d9", "d10", "d11", "d12", "d13",
            "d14", "d15",
        ]
        .into_iter()
        .enumerate()
        {
            add("vfp", name, S0 + 2 * i as u16, 8);
        }
        add("vfp", "fpscr", FPSCR, 4);
    }
    regs
}

macro_rules! profile {
    ($name:ident,$triple:literal,$system:expr,$fp:expr) => {
        #[derive(Clone, Copy, Default, Debug, PartialEq)]
        pub struct $name;
        impl CortexMProfile for $name {
            const TRIPLE: &'static str = $triple;
            fn layout() -> &'static [RegisterSpec] {
                static REGS: OnceLock<Vec<RegisterSpec>> = OnceLock::new();
                REGS.get_or_init(|| layout($system, $fp))
            }
            fn xml() -> &'static str {
                static XML: OnceLock<String> = OnceLock::new();
                XML.get_or_init(|| description(Self::layout()))
            }
        }
    };
}
profile!(ArmV6M, "armv6m-none-eabi", V6, false);
profile!(ArmV7M, "armv7m-none-eabi", V7, false);
profile!(ArmV7EMFpu, "armv7em-none-eabi", V7, true);
