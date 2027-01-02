use super::*;
use arm_reg::*;
pub use mimop_cortex_m::debug::{ArmV6M, ArmV7EMFpu, ArmV7M, ArmV8MFpu};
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
        self.first..self.first + self.width.div_ceil(4) as u16
    }
    pub(crate) fn size(self) -> usize {
        self.width
    }
}

pub trait CortexMProfile: Copy + Default + std::fmt::Debug + PartialEq + 'static {
    const PC: u16 = 15;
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
                "m-system" | "m-system-security" | "secext" => "System Registers",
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
            SP | MSP | PSP | MSP_NS..=PSPLIM_NS => "data_ptr",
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
const V8_SECURITY: &[(&str, u16)] = &[
    ("msplim_s", MSPLIM_S),
    ("psplim_s", PSPLIM_S),
    ("primask_s", PRIMASK_S),
    ("basepri_s", BASEPRI_S),
    ("faultmask_s", FAULTMASK_S),
    ("control_s", CONTROL_S),
    ("msplim_ns", MSPLIM_NS),
    ("psplim_ns", PSPLIM_NS),
    ("primask_ns", PRIMASK_NS),
    ("basepri_ns", BASEPRI_NS),
    ("faultmask_ns", FAULTMASK_NS),
    ("control_ns", CONTROL_NS),
];
fn secure_layout() -> Vec<RegisterSpec> {
    let mut regs = layout(V7, true);
    let mut add = |feature, name, first| {
        regs.push(RegisterSpec {
            feature,
            name,
            first,
            width: 4,
        })
    };
    for (name, id) in [
        ("msp_ns", MSP_NS),
        ("psp_ns", PSP_NS),
        ("msp_s", MSP_S),
        ("psp_s", PSP_S),
    ] {
        add("secext", name, id);
    }
    for &(name, id) in V8_SECURITY {
        add("m-system-security", name, id);
    }
    regs
}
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
    ($name:ident,$triple:literal,$layout:expr) => {
        impl CortexMProfile for $name {
            const TRIPLE: &'static str = $triple;
            fn layout() -> &'static [RegisterSpec] {
                static REGS: OnceLock<Vec<RegisterSpec>> = OnceLock::new();
                REGS.get_or_init(|| $layout)
            }
            fn xml() -> &'static str {
                static XML: OnceLock<String> = OnceLock::new();
                XML.get_or_init(|| description(Self::layout()))
            }
        }
    };
}
// LLDB 23.1.7 never finishes connecting with an ELF file when an Armv7-M triple
// names the environment, and shows Armv6-M code as Arm instructions when it does not.
profile!(ArmV6M, "armv6m-none-eabi", layout(V6, false));
profile!(ArmV7M, "armv7m", layout(V7, false));
profile!(ArmV7EMFpu, "armv7em", layout(V7, true));
profile!(ArmV8MFpu, "armv8m.main", secure_layout());

fn rv_layout(hazard: bool) -> Vec<RegisterSpec> {
    let mut regs = vec![];
    let mut add = |name: String, first, feature| {
        regs.push(RegisterSpec {
            name: name.leak(),
            first,
            width: 4,
            feature,
        })
    };
    for i in 0..32 {
        add(format!("x{i}"), i, "cpu")
    }
    add("pc".into(), 32, "cpu");
    for (r, n) in [
        (0x300, "mstatus"),
        (0x301, "misa"),
        (0x305, "mtvec"),
        (0x340, "mscratch"),
        (0x341, "mepc"),
        (0x342, "mcause"),
        (0x343, "mtval"),
    ] {
        add(n.into(), r, "csr")
    }
    if hazard {
        for (r, n) in [
            (0x304, "mie"),
            (0x306, "mcounteren"),
            (0x30a, "menvcfg"),
            (0x310, "mstatush"),
            (0x31a, "menvcfgh"),
            (0x320, "mcountinhibit"),
            (0x344, "mip"),
            (0xb00, "mcycle"),
            (0xb02, "minstret"),
            (0xb80, "mcycleh"),
            (0xb82, "minstreth"),
            (0xc00, "cycle"),
            (0xc02, "instret"),
            (0xc80, "cycleh"),
            (0xc82, "instreth"),
            (0xf11, "mvendorid"),
            (0xf12, "marchid"),
            (0xf13, "mimpid"),
            (0xf14, "mhartid"),
            (0xf15, "mconfigptr"),
        ] {
            add(n.into(), r, "csr")
        }
        for r in (0x3a0..=0x3a3)
            .chain(0x3b0..=0x3bf)
            .chain(0xbe0..=0xbe5)
            .chain([0xbd0, 0xbf0])
            .chain(0xb03..=0xb1f)
            .chain(0xb83..=0xb9f)
            .chain(0x323..=0x33f)
        {
            add(format!("csr{r}"), r, "csr")
        }
    } else {
        for (r, n) in [(0x800, "gintenr"), (0x804, "intsyscr"), (0xbc0, "corecfgr")] {
            add(n.into(), r, "csr")
        }
    }
    regs
}
macro_rules! rv_profile {
    ($ty:ident,$h:expr) => {
        #[derive(Clone, Copy, Default, Debug, PartialEq)]
        pub struct $ty;
        impl SessionProfile for $ty {
            fn trap(raw: u32) -> bool {
                raw == 0x00100073 || raw as u16 == 0x9002
            }
        }
        impl CortexMProfile for $ty {
            const PC: u16 = 32;
            const TRIPLE: &'static str = "riscv32-unknown-none";
            fn layout() -> &'static [RegisterSpec] {
                static L: OnceLock<Vec<RegisterSpec>> = OnceLock::new();
                L.get_or_init(|| rv_layout($h))
            }
            fn xml() -> &'static str {
                static XML: OnceLock<String> = OnceLock::new();
                XML.get_or_init(|| {
                    let mut xml =
                        String::from(r#"<target><architecture>riscv:rv32</architecture>"#);
                    for f in ["cpu", "csr"] {
                        write!(xml, r#"<feature name="org.gnu.gdb.riscv.{f}">"#).unwrap();
                        for (i, r) in Self::layout()
                            .iter()
                            .enumerate()
                            .filter(|(_, r)| r.feature == f)
                        {
                            write!(xml, r#"<reg name="{}" bitsize="32" regnum="{i}"/>"#, r.name)
                                .unwrap()
                        }
                        xml.push_str("</feature>")
                    }
                    xml + "</target>"
                })
            }
            fn lldb_register_info(_: usize) -> Option<gdbstub::arch::lldb::RegisterInfo<'static>> {
                None
            }
        }
    };
}
rv_profile!(Hazard3, true);
rv_profile!(QingKe, false);

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Avr;
impl SessionProfile for Avr {
    fn trap(raw: u32) -> bool {
        raw as u16 == 0x9598
    }
}
impl CortexMProfile for Avr {
    const PC: u16 = 34;
    const TRIPLE: &'static str = "avr-unknown-none";
    fn layout() -> &'static [RegisterSpec] {
        static L: OnceLock<Vec<RegisterSpec>> = OnceLock::new();
        L.get_or_init(|| {
            (0..35)
                .map(|first| RegisterSpec {
                    first,
                    feature: "core",
                    width: match first {
                        33 => 2,
                        34 => 4,
                        _ => 1,
                    },
                    name: match first {
                        32 => "SREG",
                        33 => "SP",
                        34 => "PC",
                        _ => format!("r{first}").leak(),
                    },
                })
                .collect()
        })
    }
    fn xml() -> &'static str {
        // avr-tdep supplies the fixed register file and rejects XML register definitions.
        "<target><architecture>avr:5</architecture></target>"
    }
    fn lldb_register_info(_: usize) -> Option<gdbstub::arch::lldb::RegisterInfo<'static>> {
        None
    }
}
