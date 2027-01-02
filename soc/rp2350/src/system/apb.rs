//! Shared CPU/DMA access policy for APB peripheral blocks.

use super::{
    IC_DATA_CMD, MmioRegion, Peripherals, SPI_DR_OFFSET, WriteKind, i2c_offset_has_read_side_effect,
};
use mimop::time::Tick;
use mimop_rp_common::{dw_apb_i2c::I2c, pl022::Spi};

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

    pub(super) fn adc_irq_asserted(&self) -> bool {
        // INTS (0x20) is the masked FIFO-threshold status.
        self.adc.has_irq_enabled() && self.adc.debug_read(0x20) != 0
    }

    /// Any SPI/I2C/ADC/PWM level IRQ line asserted; the batched window must
    /// not start while one is up because only `settle_tick` pends it.
    pub(super) fn apb_irq_asserted(&self) -> bool {
        self.spi0.has_pending_interrupt()
            || self.spi1.has_pending_interrupt()
            || self.i2c0.has_pending_interrupt()
            || self.i2c1.has_pending_interrupt()
            || self.adc_irq_asserted()
            || (self.pwm.has_irq_enabled() && (self.pwm.irq_line(0) || self.pwm.irq_line(1)))
    }

    /// Access policy for APB blocks shared by the CPU and DMA buses.
    /// Additional blocks can be added as arms without changing either bus.
    pub(super) fn apb_read(&mut self, region: MmioRegion, tick: Tick) -> Option<u32> {
        match region {
            MmioRegion::Spi { index, offset, .. } => {
                let spi = self.spi_mut(index);
                if !spi.check_access(offset, None) {
                    self.refresh_spi_due();
                    return Some(0);
                }
                Some(if offset == SPI_DR_OFFSET {
                    let value = spi.read_dr();
                    if spi.rx_available() {
                        self.sync_spi(tick.0)
                    } else {
                        self.refresh_spi_due()
                    }
                    value
                } else {
                    spi.read(offset)
                })
            }
            MmioRegion::I2c { index, offset, .. } => {
                let i2c = self.i2c_mut(index);
                let value = if offset == IC_DATA_CMD {
                    i2c.read_data_cmd()
                } else if i2c_offset_has_read_side_effect(offset) {
                    i2c.read_clear(offset)
                } else {
                    i2c.read(offset)
                };
                if i2c_offset_has_read_side_effect(offset) {
                    self.sync_i2c(tick.0)
                }
                Some(value)
            }
            MmioRegion::Adc { offset, .. } => Some(self.adc.read(offset)),
            MmioRegion::Pwm { offset, .. } => {
                self.pwm.sync_lazy(tick.0);
                Some(self.pwm.read(offset))
            }
            _ => None,
        }
    }

    pub(super) fn apb_write(&mut self, region: MmioRegion, value: u32, tick: Tick) -> bool {
        match region {
            MmioRegion::Spi {
                index,
                offset,
                write_kind,
            } => {
                self.mark_apb_active();
                let spi = self.spi_mut(index);
                let effective = if write_kind == WriteKind::Normal || offset == SPI_DR_OFFSET {
                    value
                } else {
                    write_kind.apply(spi.read(offset), value)
                };
                if !spi.check_access(offset, Some(effective)) {
                    self.refresh_spi_due();
                    return true;
                }
                spi.write(offset, effective);
                if offset != SPI_DR_OFFSET || !spi.shifting() {
                    self.sync_spi(tick.0);
                    self.apb_pads_dirty = true;
                }
                true
            }
            MmioRegion::I2c {
                index,
                offset,
                write_kind,
            } => {
                self.mark_apb_active();
                let i2c = self.i2c_mut(index);
                let effective =
                    if write_kind == WriteKind::Normal || i2c_offset_has_read_side_effect(offset) {
                        value
                    } else {
                        write_kind.apply(i2c.read(offset), value)
                    };
                i2c.write(offset, effective);
                self.sync_i2c(tick.0);
                true
            }
            MmioRegion::Adc { offset, write_kind } => {
                self.mark_apb_active();
                let effective = if write_kind == WriteKind::Normal {
                    value
                } else {
                    write_kind.apply(
                        self.adc.debug_read(offset) & !mimop_rp_common::adc::w1c_mask(offset),
                        value,
                    )
                };
                let time = self.sysctrl.sys_clock.time(tick.0);
                self.adc.write(Tick(time), offset, effective);
                true
            }
            MmioRegion::Pwm { offset, write_kind } => {
                self.pwm.sync_lazy(tick.0);
                self.mark_apb_active();
                self.apb_pads_dirty = true;
                let effective = if write_kind == WriteKind::Normal {
                    value
                } else {
                    write_kind.apply(
                        if offset == 0xf4 {
                            0
                        } else {
                            self.pwm.debug_read(offset)
                        },
                        value,
                    )
                };
                self.pwm.write(offset, effective);
                true
            }
            _ => false,
        }
    }
}
