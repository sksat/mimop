//! RP2040 I2C peripheral — re-exports the Synopsys DW_apb_i2c from
//! `peripheral-ip`.
//!
//! The register model is identical to the DW_apb_i2c IP block; SoC-specific
//! concerns (address routing, APB alias, IRQ/DREQ wiring) are handled in
//! `system.rs`.

pub use essiun_peripheral_ip::dw_apb_i2c::{I2c, IC_DATA_CMD};

/// I2C0 base address on RP2040.
pub const I2C0_BASE: u32 = 0x4004_4000;

/// I2C1 base address on RP2040.
pub const I2C1_BASE: u32 = 0x4004_8000;

/// Size of each I2C register block (4KB).
pub const I2C_SIZE: u32 = 0x1000;
