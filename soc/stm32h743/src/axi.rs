//! RM0433 Rev 9 §2.2.4 takes precedence over STM32H743.svd, which gives
//! every AXI register resetValue 4 and places TARG7_FN_MOD_ISS_BM at
//! 0x800C instead of 0x8008. Issuing limits and QoS have no functional effect.
const REGS: [(u32, u8); 37] = [
    (0x2008, 3),
    (0x2024, 1),
    (0x202c, 1),
    (0x2108, 3),
    (0x3008, 3),
    (0x3024, 1),
    (0x302c, 1),
    (0x3108, 3),
    (0x4008, 3),
    (0x5008, 3),
    (0x6008, 3),
    (0x7008, 3),
    (0x8008, 3),
    (0x8024, 1),
    (0x8108, 3),
    (0x42024, 1),
    (0x42028, 3),
    (0x42100, 15),
    (0x42104, 15),
    (0x42108, 3),
    (0x43100, 15),
    (0x43104, 15),
    (0x43108, 3),
    (0x44024, 1),
    (0x44028, 3),
    (0x44100, 15),
    (0x44104, 15),
    (0x44108, 3),
    (0x45100, 15),
    (0x45104, 15),
    (0x45108, 3),
    (0x46100, 15),
    (0x46104, 15),
    (0x46108, 3),
    (0x47100, 15),
    (0x47104, 15),
    (0x47108, 3),
];
#[cfg_attr(test, derive(Debug))]
pub(crate) enum Register {
    Id(u8),
    Config(usize),
}
pub(crate) fn decode(offset: u32) -> Option<Register> {
    match offset & !3 {
        0x1fd0 => Some(Register::Id(0x04)),
        0x1fe0 => Some(Register::Id(0x00)),
        0x1fe4 => Some(Register::Id(0xb4)),
        0x1fe8 => Some(Register::Id(0x2b)),
        0x1fec => Some(Register::Id(0x00)),
        0x1ff0 => Some(Register::Id(0x0d)),
        0x1ff4 => Some(Register::Id(0xf0)),
        0x1ff8 => Some(Register::Id(0x05)),
        0x1ffc => Some(Register::Id(0xb1)),
        o => REGS
            .binary_search_by_key(&o, |r| r.0)
            .ok()
            .map(Register::Config),
    }
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Axi(#[serde(with = "mimop_core::state::array")] pub [u8; REGS.len()]);
impl Default for Axi {
    fn default() -> Self {
        Self([0; REGS.len()])
    }
}
impl Axi {
    pub fn read(&self, r: Register) -> u32 {
        match r {
            Register::Id(value) => value.into(),
            Register::Config(i) => self.0[i].into(),
        }
    }
    pub fn write(&mut self, r: Register, value: u32, lanes: u32) {
        if let Register::Config(i) = r {
            self.0[i] =
                mimop_stm32_common::ip::merge(self.0[i].into(), value, lanes, REGS[i].1.into())
                    as u8;
        }
    }
    pub fn valid(&self) -> bool {
        self.0
            .iter()
            .zip(REGS)
            .all(|(&v, (_, mask))| v & !mask == 0)
    }
}
