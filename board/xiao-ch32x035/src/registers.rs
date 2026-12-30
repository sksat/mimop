use mimop_core::board::{RegEntry, RegValue, Registers};
#[derive(Debug)]
pub(super) struct Rv32(pub [u32; 32], pub u32);

const NAMES: [&str; 32] = [
    "x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12", "x13", "x14",
    "x15", "x16", "x17", "x18", "x19", "x20", "x21", "x22", "x23", "x24", "x25", "x26", "x27",
    "x28", "x29", "x30", "x31",
];

impl Registers for Rv32 {
    fn arch_name(&self) -> &'static str {
        "rv32"
    }

    fn pc_byte_addr(&self) -> u32 {
        self.1
    }

    fn get(&self, name: &str) -> Option<RegValue> {
        Some(RegValue::U32(match name {
            "pc" => self.1,
            "sp" => self.0[2],
            _ => self.0[NAMES.iter().position(|n| *n == name)?],
        }))
    }

    fn iter_entries(&self) -> Vec<RegEntry> {
        NAMES
            .into_iter()
            .chain(["pc"])
            .map(|name| RegEntry {
                name,
                value: self.get(name).unwrap(),
            })
            .collect()
    }
}
