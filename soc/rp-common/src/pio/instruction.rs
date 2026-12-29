//! PIO instruction decoding for RP2040 and RP2350.
//!
//! PIO instructions are 16 bits wide:
//! - `bits[15:13]` = opcode (9 instruction types)
//! - `bits[12:8]`  = delay/side-set (shared, configurable split)
//! - `bits[7:0]`   = instruction-specific operands
//!
//! Reference: RP2040 Datasheet §3.4, pico-sdk pio_instructions.h

/// Decoded PIO instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PioInstruction {
    pub opcode: Opcode,
    pub delay: u8,
    pub side_set: Option<u8>,
}

/// Side-set configuration for decoding `bits[12:8]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SideSetConfig {
    /// Number of side-set data bits (0-5).
    pub count: u8,
    /// Whether side-set is optional (adds 1 flag bit).
    pub optional: bool,
}

impl SideSetConfig {
    pub fn none() -> Self {
        Self {
            count: 0,
            optional: false,
        }
    }

    /// Total bits used by side-set in the delay/side-set field (`bits[12:8]`).
    pub fn total_bits(&self) -> u8 {
        self.count + if self.optional { 1 } else { 0 }
    }
}

/// PIO opcode variants with their operands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Opcode {
    Jmp {
        condition: JmpCondition,
        address: u8,
    },
    Wait {
        polarity: bool,
        source: WaitSource,
        index: u8,
        relative: bool,
    },
    In {
        source: InSource,
        bit_count: u8,
    },
    Out {
        destination: OutDestination,
        bit_count: u8,
    },
    Push {
        if_full: bool,
        block: bool,
    },
    Pull {
        if_empty: bool,
        block: bool,
    },
    Mov {
        destination: MovDestination,
        op: MovOp,
        source: MovSource,
    },
    Irq {
        clear: bool,
        wait: bool,
        relative: bool,
        index: u8,
    },
    Set {
        destination: SetDestination,
        data: u8,
    },
    RxMove {
        get: bool,
        index: Option<u8>,
    },
}

// --- JMP condition codes (bits[7:5]) ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum JmpCondition {
    Always = 0,
    NotX = 1,
    XDec = 2,
    NotY = 3,
    YDec = 4,
    XNeY = 5,
    Pin = 6,
    NotOsre = 7,
}

// --- WAIT source (bits[6:5]) ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum WaitSource {
    Gpio = 0,
    Pin = 1,
    Irq = 2,
    JmpPin = 3,
}

// --- IN source (bits[7:5]) ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum InSource {
    Pins = 0,
    X = 1,
    Y = 2,
    Null = 3,
    // 4, 5 = reserved
    Isr = 6,
    Osr = 7,
}

// --- OUT destination (bits[7:5]) ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum OutDestination {
    Pins = 0,
    X = 1,
    Y = 2,
    Null = 3,
    Pindirs = 4,
    Pc = 5,
    Isr = 6,
    Exec = 7,
}

// --- MOV destination (bits[7:5]) ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum MovDestination {
    Pins = 0,
    X = 1,
    Y = 2,
    Exec = 4,
    Pc = 5,
    Isr = 6,
    Osr = 7,
    PinDirs = 3,
}

// --- MOV operation (bits[4:3]) ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum MovOp {
    None = 0,
    Invert = 1,
    BitReverse = 2,
    // 3 = reserved
}

// --- MOV source (bits[2:0]) ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum MovSource {
    Pins = 0,
    X = 1,
    Y = 2,
    Null = 3,
    // 4 = reserved
    Status = 5,
    Isr = 6,
    Osr = 7,
}

// --- SET destination (bits[7:5]) ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum SetDestination {
    Pins = 0,
    X = 1,
    Y = 2,
    // 3 = reserved
    Pindirs = 4,
    // 5, 6, 7 = reserved
}

/// Decode a 16-bit PIO instruction word.
///
/// `sideset_config` determines how `bits[12:8]` are split between
/// side-set and delay.
///
/// Returns `None` if the instruction contains a reserved field value.
pub fn decode(raw: u16, sideset_config: SideSetConfig) -> Option<PioInstruction> {
    let (delay, side_set) = decode_delay_sideset(raw, sideset_config);
    let opcode = decode_opcode(raw)?;
    Some(PioInstruction {
        opcode,
        delay,
        side_set,
    })
}

pub fn decode_v1(raw: u16, config: SideSetConfig) -> Option<PioInstruction> {
    decode(raw, config).or_else(|| {
        let opcode = super::v1::opcode(raw)?;
        let (delay, side_set) = decode_delay_sideset(raw, config);
        Some(PioInstruction {
            opcode,
            delay,
            side_set,
        })
    })
}
fn irq_operand(i: u8) -> u8 {
    if i >= 16 { 24 | (i & 7) } else { i }
}
/// Encode a PioInstruction back to a 16-bit word.
pub fn encode(instr: &PioInstruction, sideset_config: SideSetConfig) -> u16 {
    let opcode_bits = encode_opcode(&instr.opcode);
    let ds_bits = encode_delay_sideset(instr.delay, instr.side_set, sideset_config);
    opcode_bits | ds_bits | encode_operands(&instr.opcode)
}

fn decode_delay_sideset(raw: u16, config: SideSetConfig) -> (u8, Option<u8>) {
    let ds_field = ((raw >> 8) & 0x1F) as u8;
    let total_ss_bits = config.total_bits();

    if total_ss_bits == 0 {
        return (ds_field, None);
    }

    if config.optional {
        // bit12 = present flag
        let present = (ds_field >> 4) & 1 != 0;
        if !present {
            // No side-set; remaining 4 bits are delay
            let delay = ds_field & 0x0F;
            return (delay, None);
        }
        // Side-set present: next `count` bits are value, rest are delay
        let delay_bits = 5 - total_ss_bits;
        let ss_value = (ds_field >> delay_bits) & ((1 << config.count) - 1);
        let delay = ds_field & ((1 << delay_bits) - 1);
        (delay, Some(ss_value))
    } else {
        // Non-optional: top `count` bits are side-set, rest are delay
        let delay_bits = 5 - config.count;
        let ss_value = ds_field >> delay_bits;
        let delay = ds_field & ((1 << delay_bits) - 1);
        (delay, Some(ss_value))
    }
}

fn encode_delay_sideset(delay: u8, side_set: Option<u8>, config: SideSetConfig) -> u16 {
    let total_ss_bits = config.total_bits();

    if total_ss_bits == 0 {
        return (delay as u16 & 0x1F) << 8;
    }

    let delay_bits = 5 - total_ss_bits;

    if config.optional {
        match side_set {
            None => {
                // No side-set, present flag = 0
                ((delay as u16) & ((1 << 4) - 1)) << 8
            }
            Some(value) => {
                // present flag = 1
                let field = (1u8 << 4)
                    | ((value & ((1 << config.count) - 1)) << delay_bits)
                    | (delay & ((1 << delay_bits) - 1));
                (field as u16) << 8
            }
        }
    } else {
        let ss_value = side_set.unwrap_or(0);
        let field = (ss_value << delay_bits) | (delay & ((1 << delay_bits) - 1));
        (field as u16 & 0x1F) << 8
    }
}

fn decode_opcode(raw: u16) -> Option<Opcode> {
    let opc = (raw >> 13) & 0x7;
    let operands = (raw & 0xFF) as u8;

    match opc {
        0b000 => {
            // JMP: [7:5]=condition, [4:0]=address
            let cond = (operands >> 5) & 0x7;
            let addr = operands & 0x1F;
            let condition = jmp_condition_from_u8(cond)?;
            Some(Opcode::Jmp {
                condition,
                address: addr,
            })
        }
        0b001 => {
            // WAIT: [7]=polarity, [6:5]=source, [4:0]=index
            // For WAIT IRQ, bit4 is the relative flag; index is bits[2:0].
            // For WAIT GPIO/PIN, all 5 bits are index (relative not applicable).
            let polarity = (operands >> 7) & 1 != 0;
            let src = (operands >> 5) & 0x3;
            let source = wait_source_from_u8(src)?;
            let (index, relative) = if source == WaitSource::Irq {
                let relative = (operands >> 4) & 1 != 0;
                let index = operands & 0x07;
                // bit3 is reserved on RP2040
                if operands & 0x08 != 0 {
                    return None;
                }
                (index, relative)
            } else {
                (operands & 0x1F, false)
            };
            Some(Opcode::Wait {
                polarity,
                source,
                index,
                relative,
            })
        }
        0b010 => {
            // IN: [7:5]=source, [4:0]=bit_count (0=32)
            let src = (operands >> 5) & 0x7;
            let count = operands & 0x1F;
            let source = in_source_from_u8(src)?;
            let bit_count = if count == 0 { 32 } else { count };
            Some(Opcode::In { source, bit_count })
        }
        0b011 => {
            // OUT: [7:5]=destination, [4:0]=bit_count (0=32)
            let dst = (operands >> 5) & 0x7;
            let count = operands & 0x1F;
            let destination = out_destination_from_u8(dst)?;
            let bit_count = if count == 0 { 32 } else { count };
            Some(Opcode::Out {
                destination,
                bit_count,
            })
        }
        0b100 => {
            // PUSH or PULL: bit7 distinguishes
            // bits[4:0] are reserved and must be zero on RP2040.
            if operands & 0x1F != 0 {
                return None;
            }
            let is_pull = (operands >> 7) & 1 != 0;
            if is_pull {
                let if_empty = (operands >> 6) & 1 != 0;
                let block = (operands >> 5) & 1 != 0;
                Some(Opcode::Pull { if_empty, block })
            } else {
                let if_full = (operands >> 6) & 1 != 0;
                let block = (operands >> 5) & 1 != 0;
                Some(Opcode::Push { if_full, block })
            }
        }
        0b101 => {
            // MOV: [7:5]=destination, [4:3]=operation, [2:0]=source
            let dst = (operands >> 5) & 0x7;
            let op = (operands >> 3) & 0x3;
            let src = operands & 0x7;
            let destination = mov_destination_from_u8(dst)?;
            let operation = mov_op_from_u8(op)?;
            let source = mov_source_from_u8(src)?;
            Some(Opcode::Mov {
                destination,
                op: operation,
                source,
            })
        }
        0b110 => {
            // IRQ: [7]=0, [6]=clear, [5]=wait, [4]=relative, [3]=0, [2:0]=index
            // bit7 and bit3 are reserved on RP2040 and must be zero.
            if operands & 0x88 != 0 {
                return None;
            }
            let clear = (operands >> 6) & 1 != 0;
            let wait = (operands >> 5) & 1 != 0;
            let relative = (operands >> 4) & 1 != 0;
            let index = operands & 0x07;
            Some(Opcode::Irq {
                clear,
                wait,
                relative,
                index,
            })
        }
        0b111 => {
            // SET: [7:5]=destination, [4:0]=data
            let dst = (operands >> 5) & 0x7;
            let data = operands & 0x1F;
            let destination = set_destination_from_u8(dst)?;
            Some(Opcode::Set { destination, data })
        }
        _ => unreachable!(),
    }
}

fn encode_opcode(opcode: &Opcode) -> u16 {
    match opcode {
        Opcode::Jmp { .. } => 0x0000,
        Opcode::Wait { .. } => 0x2000,
        Opcode::In { .. } => 0x4000,
        Opcode::Out { .. } => 0x6000,
        Opcode::RxMove { .. } | Opcode::Push { .. } => 0x8000,
        Opcode::Pull { .. } => 0x8000,
        Opcode::Mov { .. } => 0xA000,
        Opcode::Irq { .. } => 0xC000,
        Opcode::Set { .. } => 0xE000,
    }
}

fn encode_operands(opcode: &Opcode) -> u16 {
    match opcode {
        Opcode::RxMove { get, index } => {
            0x10 | ((*get as u16) << 7) | index.map_or(0, |i| 8 | i as u16)
        }
        Opcode::Jmp { condition, address } => ((*condition as u8) << 5 | (*address & 0x1F)) as u16,
        Opcode::Wait {
            polarity,
            source,
            index,
            relative,
        } => {
            let pol = if *polarity { 1u8 } else { 0 };
            let rel = if *relative { 1u8 } else { 0 };
            if *source == WaitSource::Irq {
                ((pol << 7) | ((*source as u8) << 5) | (rel << 4) | irq_operand(*index)) as u16
            } else {
                ((pol << 7) | ((*source as u8) << 5) | (*index & 0x1F)) as u16
            }
        }
        Opcode::In { source, bit_count } => {
            let count = if *bit_count == 32 { 0 } else { *bit_count };
            ((*source as u8) << 5 | (count & 0x1F)) as u16
        }
        Opcode::Out {
            destination,
            bit_count,
        } => {
            let count = if *bit_count == 32 { 0 } else { *bit_count };
            ((*destination as u8) << 5 | (count & 0x1F)) as u16
        }
        Opcode::Push { if_full, block } => {
            let flags = (if *if_full { 1u8 } else { 0 } << 6) | (if *block { 1u8 } else { 0 } << 5);
            flags as u16
        }
        Opcode::Pull { if_empty, block } => {
            let flags = (1u8 << 7)
                | (if *if_empty { 1u8 } else { 0 } << 6)
                | (if *block { 1u8 } else { 0 } << 5);
            flags as u16
        }
        Opcode::Mov {
            destination,
            op,
            source,
        } => ((*destination as u8) << 5 | (*op as u8) << 3 | (*source as u8)) as u16,
        Opcode::Irq {
            clear,
            wait,
            relative,
            index,
        } => {
            let flags = (if *clear { 1u8 } else { 0 } << 6)
                | (if *wait { 1u8 } else { 0 } << 5)
                | (if *relative { 1u8 } else { 0 } << 4)
                | irq_operand(*index);
            flags as u16
        }
        Opcode::Set { destination, data } => ((*destination as u8) << 5 | (*data & 0x1F)) as u16,
    }
}

// --- Enum conversions ---

fn jmp_condition_from_u8(v: u8) -> Option<JmpCondition> {
    match v {
        0 => Some(JmpCondition::Always),
        1 => Some(JmpCondition::NotX),
        2 => Some(JmpCondition::XDec),
        3 => Some(JmpCondition::NotY),
        4 => Some(JmpCondition::YDec),
        5 => Some(JmpCondition::XNeY),
        6 => Some(JmpCondition::Pin),
        7 => Some(JmpCondition::NotOsre),
        _ => None,
    }
}

fn wait_source_from_u8(v: u8) -> Option<WaitSource> {
    match v {
        0 => Some(WaitSource::Gpio),
        1 => Some(WaitSource::Pin),
        2 => Some(WaitSource::Irq),
        _ => None,
    }
}

fn in_source_from_u8(v: u8) -> Option<InSource> {
    match v {
        0 => Some(InSource::Pins),
        1 => Some(InSource::X),
        2 => Some(InSource::Y),
        3 => Some(InSource::Null),
        6 => Some(InSource::Isr),
        7 => Some(InSource::Osr),
        _ => None,
    }
}

fn out_destination_from_u8(v: u8) -> Option<OutDestination> {
    match v {
        0 => Some(OutDestination::Pins),
        1 => Some(OutDestination::X),
        2 => Some(OutDestination::Y),
        3 => Some(OutDestination::Null),
        4 => Some(OutDestination::Pindirs),
        5 => Some(OutDestination::Pc),
        6 => Some(OutDestination::Isr),
        7 => Some(OutDestination::Exec),
        _ => None,
    }
}

fn mov_destination_from_u8(v: u8) -> Option<MovDestination> {
    match v {
        0 => Some(MovDestination::Pins),
        1 => Some(MovDestination::X),
        2 => Some(MovDestination::Y),
        4 => Some(MovDestination::Exec),
        5 => Some(MovDestination::Pc),
        6 => Some(MovDestination::Isr),
        7 => Some(MovDestination::Osr),
        _ => None,
    }
}

pub(super) fn mov_op_from_u8(v: u8) -> Option<MovOp> {
    match v {
        0 => Some(MovOp::None),
        1 => Some(MovOp::Invert),
        2 => Some(MovOp::BitReverse),
        _ => None,
    }
}

pub(super) fn mov_source_from_u8(v: u8) -> Option<MovSource> {
    match v {
        0 => Some(MovSource::Pins),
        1 => Some(MovSource::X),
        2 => Some(MovSource::Y),
        3 => Some(MovSource::Null),
        5 => Some(MovSource::Status),
        6 => Some(MovSource::Isr),
        7 => Some(MovSource::Osr),
        _ => None,
    }
}

fn set_destination_from_u8(v: u8) -> Option<SetDestination> {
    match v {
        0 => Some(SetDestination::Pins),
        1 => Some(SetDestination::X),
        2 => Some(SetDestination::Y),
        4 => Some(SetDestination::Pindirs),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- Helper ----

    fn no_ss() -> SideSetConfig {
        SideSetConfig::none()
    }

    fn ss(count: u8) -> SideSetConfig {
        SideSetConfig {
            count,
            optional: false,
        }
    }

    fn ss_opt(count: u8) -> SideSetConfig {
        SideSetConfig {
            count,
            optional: true,
        }
    }

    // =====================================================================
    // Tests using REAL pioasm output from pico-sdk / pico-examples
    // =====================================================================

    // --- ws2812 program (.side_set 1, non-optional) ---
    // Source: pico-examples/pio/ws2812/generated/ws2812.pio.h
    //
    //   0x6321,  // 0: out    x, 1            side 0 [3]
    //   0x1223,  // 1: jmp    !x, 3           side 1 [2]
    //   0x1200,  // 2: jmp    0               side 1 [2]
    //   0xa242,  // 3: nop                    side 0 [2]

    #[test]
    fn ws2812_out_x_1_side0_delay3() {
        let instr = decode(0x6321, ss(1)).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Out {
                destination: OutDestination::X,
                bit_count: 1
            }
        );
        assert_eq!(instr.side_set, Some(0));
        assert_eq!(instr.delay, 3);
    }

    #[test]
    fn ws2812_jmp_not_x_3_side1_delay2() {
        let instr = decode(0x1223, ss(1)).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Jmp {
                condition: JmpCondition::NotX,
                address: 3
            }
        );
        assert_eq!(instr.side_set, Some(1));
        assert_eq!(instr.delay, 2);
    }

    #[test]
    fn ws2812_jmp_0_side1_delay2() {
        let instr = decode(0x1200, ss(1)).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Jmp {
                condition: JmpCondition::Always,
                address: 0
            }
        );
        assert_eq!(instr.side_set, Some(1));
        assert_eq!(instr.delay, 2);
    }

    #[test]
    fn ws2812_nop_side0_delay2() {
        // NOP = MOV Y, Y
        let instr = decode(0xa242, ss(1)).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Mov {
                destination: MovDestination::Y,
                op: MovOp::None,
                source: MovSource::Y,
            }
        );
        assert_eq!(instr.side_set, Some(0));
        assert_eq!(instr.delay, 2);
    }

    // --- ws2812_parallel program (no side_set) ---
    // Source: pico-examples/pio/ws2812/generated/ws2812.pio.h
    //
    //   0x6020,  // 0: out    x, 32
    //   0xa20b,  // 1: mov    pins, ~null            [2]
    //   0xa201,  // 2: mov    pins, x                [2]
    //   0xa203,  // 3: mov    pins, null             [2]

    #[test]
    fn ws2812p_out_x_32() {
        let instr = decode(0x6020, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Out {
                destination: OutDestination::X,
                bit_count: 32
            }
        );
        assert_eq!(instr.delay, 0);
        assert_eq!(instr.side_set, None);
    }

    #[test]
    fn ws2812p_mov_pins_invert_null_delay2() {
        let instr = decode(0xa20b, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Mov {
                destination: MovDestination::Pins,
                op: MovOp::Invert,
                source: MovSource::Null,
            }
        );
        assert_eq!(instr.delay, 2);
    }

    #[test]
    fn ws2812p_mov_pins_x_delay2() {
        let instr = decode(0xa201, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Mov {
                destination: MovDestination::Pins,
                op: MovOp::None,
                source: MovSource::X,
            }
        );
        assert_eq!(instr.delay, 2);
    }

    #[test]
    fn ws2812p_mov_pins_null_delay2() {
        let instr = decode(0xa203, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Mov {
                destination: MovDestination::Pins,
                op: MovOp::None,
                source: MovSource::Null,
            }
        );
        assert_eq!(instr.delay, 2);
    }

    // --- blink program (no side_set) ---
    // Source: pico-examples/pio/pio_blink/blink.pio
    //
    // addr 0: pull block
    // addr 1: out y, 32
    // addr 2: mov x, y       (wrap_target)
    // addr 3: set pins, 1
    // addr 4: jmp x-- 4      (lp1: jmp x-- lp1)
    // addr 5: mov x, y
    // addr 6: set pins, 0
    // addr 7: jmp x-- 7      (lp2: jmp x-- lp2)
    //
    // Hand-assembled from encoding rules:
    //   pull block    = 100_00000_10100000 = 0x80a0
    //   out y, 32     = 011_00000_01000000 = 0x6040
    //   mov x, y      = 101_00000_00100010 = 0xa022
    //   set pins, 1   = 111_00000_00000001 = 0xe001
    //   jmp x-- 4     = 000_00000_01000100 = 0x0044
    //   mov x, y      = 101_00000_00100010 = 0xa022
    //   set pins, 0   = 111_00000_00000000 = 0xe000
    //   jmp x-- 7     = 000_00000_01000111 = 0x0047

    #[test]
    fn blink_pull_block() {
        let instr = decode(0x80a0, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Pull {
                if_empty: false,
                block: true
            }
        );
        assert_eq!(instr.delay, 0);
    }

    #[test]
    fn blink_out_y_32() {
        let instr = decode(0x6040, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Out {
                destination: OutDestination::Y,
                bit_count: 32
            }
        );
        assert_eq!(instr.delay, 0);
    }

    #[test]
    fn blink_mov_x_y() {
        let instr = decode(0xa022, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Mov {
                destination: MovDestination::X,
                op: MovOp::None,
                source: MovSource::Y,
            }
        );
    }

    #[test]
    fn blink_set_pins_1() {
        let instr = decode(0xe001, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Set {
                destination: SetDestination::Pins,
                data: 1
            }
        );
    }

    #[test]
    fn blink_set_pins_0() {
        let instr = decode(0xe000, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Set {
                destination: SetDestination::Pins,
                data: 0
            }
        );
    }

    #[test]
    fn blink_jmp_xdec_4() {
        let instr = decode(0x0044, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Jmp {
                condition: JmpCondition::XDec,
                address: 4
            }
        );
    }

    #[test]
    fn blink_jmp_xdec_7() {
        let instr = decode(0x0047, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Jmp {
                condition: JmpCondition::XDec,
                address: 7
            }
        );
    }

    // --- uart_tx program (.side_set 1 opt) ---
    // Source: pico-examples/pio/uart_tx/uart_tx.pio
    //
    //   pull       side 1 [7]   → addr 0
    //   set x, 7   side 0 [7]   → addr 1
    //   out pins, 1             → addr 2
    //   jmp x-- bitloop   [6]   → addr 3 (bitloop = 2)
    //
    // With .side_set 1 opt: bit12 = present flag, bit11 = side-set value, bits[10:8] = delay
    //
    // Hand-assembled:
    //   pull side 1 [7]:  100_1_1_111_10100000 = 0x9fa0
    //   set x, 7 side 0 [7]:  111_1_0_111_00100111 = 0xf727
    //   out pins, 1:  011_0_0000_00000001 = 0x6001
    //   jmp x-- 2 [6]:  000_0_0110_01000010 = 0x0642

    #[test]
    fn uart_tx_pull_side1_delay7() {
        let instr = decode(0x9fa0, ss_opt(1)).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Pull {
                if_empty: false,
                block: true
            }
        );
        assert_eq!(instr.side_set, Some(1));
        assert_eq!(instr.delay, 7);
    }

    #[test]
    fn uart_tx_set_x_7_side0_delay7() {
        let instr = decode(0xf727, ss_opt(1)).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Set {
                destination: SetDestination::X,
                data: 7
            }
        );
        assert_eq!(instr.side_set, Some(0));
        assert_eq!(instr.delay, 7);
    }

    #[test]
    fn uart_tx_out_pins_1_no_side() {
        let instr = decode(0x6001, ss_opt(1)).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Out {
                destination: OutDestination::Pins,
                bit_count: 1
            }
        );
        assert_eq!(instr.side_set, None);
        assert_eq!(instr.delay, 0);
    }

    #[test]
    fn uart_tx_jmp_xdec_2_delay6() {
        let instr = decode(0x0642, ss_opt(1)).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Jmp {
                condition: JmpCondition::XDec,
                address: 2
            }
        );
        assert_eq!(instr.side_set, None);
        assert_eq!(instr.delay, 6);
    }

    // =====================================================================
    // Round-trip encode/decode tests
    // =====================================================================

    #[test]
    fn roundtrip_ws2812() {
        let config = ss(1);
        for &raw in &[0x6321u16, 0x1223, 0x1200, 0xa242] {
            let decoded = decode(raw, config).unwrap();
            let encoded = encode(&decoded, config);
            assert_eq!(encoded, raw, "roundtrip failed for {:#06x}", raw);
        }
    }

    #[test]
    fn roundtrip_blink() {
        let config = no_ss();
        for &raw in &[
            0x80a0u16, 0x6040, 0xa022, 0xe001, 0x0044, 0xa022, 0xe000, 0x0047,
        ] {
            let decoded = decode(raw, config).unwrap();
            let encoded = encode(&decoded, config);
            assert_eq!(encoded, raw, "roundtrip failed for {:#06x}", raw);
        }
    }

    #[test]
    fn roundtrip_uart_tx() {
        let config = ss_opt(1);
        for &raw in &[0x9fa0u16, 0xf727, 0x6001, 0x0642] {
            let decoded = decode(raw, config).unwrap();
            let encoded = encode(&decoded, config);
            assert_eq!(encoded, raw, "roundtrip failed for {:#06x}", raw);
        }
    }

    // =====================================================================
    // Individual instruction type coverage
    // =====================================================================

    #[test]
    fn decode_all_jmp_conditions() {
        for cond in 0..8u8 {
            let raw = (cond as u16) << 5 | 0x05;
            let instr = decode(raw, no_ss()).unwrap();
            match instr.opcode {
                Opcode::Jmp { condition, address } => {
                    assert_eq!(condition as u8, cond);
                    assert_eq!(address, 5);
                }
                _ => panic!("expected JMP"),
            }
        }
    }

    #[test]
    fn decode_wait_gpio_polarity() {
        // WAIT 1 GPIO 5: 001_00000_10000101 = 0x2085
        let instr = decode(0x2085, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Wait {
                polarity: true,
                source: WaitSource::Gpio,
                index: 5,
                relative: false
            }
        );

        // WAIT 0 PIN 3: 001_00000_00100011 = 0x2023
        let instr = decode(0x2023, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Wait {
                polarity: false,
                source: WaitSource::Pin,
                index: 3,
                relative: false
            }
        );
    }

    #[test]
    fn decode_wait_irq() {
        // WAIT 1 IRQ 2: 001_00000_11000010 = 0x20c2
        let instr = decode(0x20c2, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Wait {
                polarity: true,
                source: WaitSource::Irq,
                index: 2,
                relative: false
            }
        );
    }

    #[test]
    fn decode_wait_irq_relative() {
        // WAIT 0 IRQ 2 REL: 001_00000_01010010 = 0x2052
        let instr = decode(0x2052, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Wait {
                polarity: false,
                source: WaitSource::Irq,
                index: 2,
                relative: true
            }
        );
        // Round-trip
        assert_eq!(encode(&instr, no_ss()), 0x2052);
    }

    #[test]
    fn decode_wait_irq_reserved_bit3_rejected() {
        // WAIT 1 IRQ with bit3=1 (reserved): 001_00000_11001010 = 0x20ca
        assert!(decode(0x20ca, no_ss()).is_none());
    }

    #[test]
    fn decode_in_sources() {
        // IN PINS, 8: 010_00000_00001000 = 0x4008
        let instr = decode(0x4008, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::In {
                source: InSource::Pins,
                bit_count: 8
            }
        );

        // IN OSR, 32: 010_00000_11100000 = 0x40e0
        let instr = decode(0x40e0, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::In {
                source: InSource::Osr,
                bit_count: 32
            }
        );
    }

    #[test]
    fn decode_push_variants() {
        // PUSH noblock: 100_00000_00000000 = 0x8000
        let instr = decode(0x8000, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Push {
                if_full: false,
                block: false
            }
        );

        // PUSH iffull block: 100_00000_01100000 = 0x8060
        let instr = decode(0x8060, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Push {
                if_full: true,
                block: true
            }
        );
    }

    #[test]
    fn decode_irq_variants() {
        // IRQ SET 0: 110_00000_00000000 = 0xc000
        let instr = decode(0xc000, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Irq {
                clear: false,
                wait: false,
                relative: false,
                index: 0
            }
        );

        // IRQ CLEAR 3 REL: 110_00000_01010011 = 0xc053
        let instr = decode(0xc053, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Irq {
                clear: true,
                wait: false,
                relative: true,
                index: 3
            }
        );

        // IRQ WAIT 2: 110_00000_00100010 = 0xc022
        let instr = decode(0xc022, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Irq {
                clear: false,
                wait: true,
                relative: false,
                index: 2
            }
        );
    }

    #[test]
    fn decode_mov_bit_reverse() {
        // MOV X, ::Y: 101_00000_00110010 = 0xa032
        let instr = decode(0xa032, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Mov {
                destination: MovDestination::X,
                op: MovOp::BitReverse,
                source: MovSource::Y,
            }
        );
    }

    #[test]
    fn decode_reserved_returns_none() {
        // IN source = 4 (reserved): 010_00000_10000001 = 0x4081
        assert!(decode(0x4081, no_ss()).is_none());
        // MOV dest = 3 (reserved): 101_00000_01100000 = 0xa060
        assert!(decode(0xa060, no_ss()).is_none());
        // WAIT source = 3 (reserved): 001_00000_01100000 = 0x2060
        assert!(decode(0x2060, no_ss()).is_none());
    }

    #[test]
    fn decode_push_pull_reserved_bits_rejected() {
        // PUSH with bits[4:0] != 0: 100_00000_00010000 = 0x8010
        assert!(decode(0x8010, no_ss()).is_none());
        // PULL with bits[4:0] != 0: 100_00000_10000001 = 0x8081
        assert!(decode(0x8081, no_ss()).is_none());
    }

    #[test]
    fn decode_irq_reserved_bits_rejected() {
        // IRQ with bit7=1 (reserved): 110_00000_10000001 = 0xc081
        assert!(decode(0xc081, no_ss()).is_none());
        // IRQ with bit3=1 (reserved): 110_00000_00001001 = 0xc009
        assert!(decode(0xc009, no_ss()).is_none());
    }

    // =====================================================================
    // Side-set configurations
    // =====================================================================

    #[test]
    fn sideset_2bits_no_opt() {
        // 2 side-set bits: bits[12:11] = side-set, bits[10:8] = delay (3 bits)
        // SET PINS, 1 with side=3 delay=5: 111_11_101_00000001 = 0xfd01
        let instr = decode(0xfd01, ss(2)).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Set {
                destination: SetDestination::Pins,
                data: 1
            }
        );
        assert_eq!(instr.side_set, Some(3));
        assert_eq!(instr.delay, 5);
    }

    #[test]
    fn sideset_0bits() {
        // No side-set: all 5 bits are delay
        // JMP 0 [31]: 000_11111_00000000 = 0x1f00
        let instr = decode(0x1f00, no_ss()).unwrap();
        assert_eq!(
            instr.opcode,
            Opcode::Jmp {
                condition: JmpCondition::Always,
                address: 0
            }
        );
        assert_eq!(instr.delay, 31);
        assert_eq!(instr.side_set, None);
    }
}
