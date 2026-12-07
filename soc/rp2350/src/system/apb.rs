//! Shared CPU/DMA access policy for APB peripheral blocks.

use super::{
    IC_DATA_CMD, MmioRegion, Peripherals, SPI_DR_OFFSET, WriteKind, i2c_offset_has_read_side_effect,
};
use essiun_peripheral_ip::{dw_apb_i2c::I2c, pl022::Spi};

impl Peripherals {
    fn spi_mut(&mut self, index: usize) -> &mut Spi {
        if index == 0 {
            &mut self.spi0
        } else {
            &mut self.spi1
        }
    }

    fn i2c_mut(&mut self, index: usize) -> &mut I2c {
        if index == 0 {
            &mut self.i2c0
        } else {
            &mut self.i2c1
        }
    }

    /// Access policy for APB blocks shared by the CPU and DMA buses.
    /// Additional blocks can be added as arms without changing either bus.
    pub(super) fn apb_read(&mut self, region: MmioRegion) -> Option<u32> {
        match region {
            MmioRegion::Spi { index, offset, .. } => {
                let spi = self.spi_mut(index);
                Some(if offset == SPI_DR_OFFSET {
                    spi.read_dr()
                } else {
                    spi.read(offset)
                })
            }
            MmioRegion::I2c { index, offset, .. } => {
                let i2c = self.i2c_mut(index);
                Some(if offset == IC_DATA_CMD {
                    i2c.read_data_cmd()
                } else if i2c_offset_has_read_side_effect(offset) {
                    i2c.read_clear(offset)
                } else {
                    i2c.read(offset)
                })
            }
            _ => None,
        }
    }

    pub(super) fn apb_write(&mut self, region: MmioRegion, value: u32) -> bool {
        match region {
            MmioRegion::Spi {
                index,
                offset,
                write_kind,
            } => {
                let spi = self.spi_mut(index);
                let effective = if write_kind == WriteKind::Normal || offset == SPI_DR_OFFSET {
                    value
                } else {
                    write_kind.apply(spi.read(offset), value)
                };
                spi.write(offset, effective);
                true
            }
            MmioRegion::I2c {
                index,
                offset,
                write_kind,
            } => {
                let i2c = self.i2c_mut(index);
                let effective =
                    if write_kind == WriteKind::Normal || i2c_offset_has_read_side_effect(offset) {
                        value
                    } else {
                        write_kind.apply(i2c.read(offset), value)
                    };
                i2c.write(offset, effective);
                true
            }
            _ => false,
        }
    }

    /// Native narrow FIFO writes bypass read-modify-write and ignore APB aliases.
    pub(super) fn apb_write_native(&mut self, region: MmioRegion, value: u32) -> bool {
        match region {
            MmioRegion::Spi {
                index,
                offset: 8..=11,
                ..
            } => {
                self.spi_mut(index).write(SPI_DR_OFFSET, value);
                true
            }
            MmioRegion::I2c {
                index,
                offset: 0x10..=0x13,
                ..
            } => {
                self.i2c_mut(index).write(IC_DATA_CMD, value);
                true
            }
            _ => false,
        }
    }
}
