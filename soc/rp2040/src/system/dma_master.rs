use super::*;

impl Rp2040System {
    fn dma_access(
        &mut self,
        address: u32,
        width: u32,
        write: Option<u32>,
    ) -> Result<u32, Option<String>> {
        let mut bus = self.make_dma_bus();
        let result = match write {
            None => match width {
                1 => bus.read8(address).map(u32::from),
                2 => bus.read16(address).map(u32::from),
                _ => bus.read32(address),
            },
            Some(v) => match width {
                1 => bus.write8(address, v as u8),
                2 => bus.write16(address, v as u16),
                _ => bus.write32(address, v),
            }
            .then_some(0),
        };
        result.map(Ok).unwrap_or_else(|| {
            mimop_rp_common::lenient_mmio::dma_miss(
                crate::silicon_map::slave_for_address,
                self.lenient_mmio.as_deref_mut(),
                address,
                width,
                write,
                self.current_tick.0,
            )
        })
    }
    pub(super) fn step_dma(&mut self) -> DmaStepOutcome {
        use mimop_core::fault::DmaBusErrorKind;
        let Some((ch, t)) = self
            .dma
            .peek_transfer_with(|n| dreq_asserted(&self.periph, n))
        else {
            self.dma.settle();
            return Default::default();
        };
        if !self.bus.is_bank_available(t.read_addr, &MasterId::Dma)
            || !self.bus.is_bank_available(t.write_addr, &MasterId::Dma)
        {
            self.profile.inc_dma_stalls();
            self.dma.settle();
            return DmaStepOutcome {
                stalled: true,
                ..Default::default()
            };
        }
        let local = dma_transfer_stays_local(&self.bus, &self.periph, &self.dma, ch, &t);
        let result = self
            .dma_access(t.read_addr, t.data_size, None)
            .map_err(|e| (DmaBusErrorKind::Read, e))
            .and_then(|v| {
                self.dma_access(t.write_addr, t.data_size, Some(v))
                    .map_err(|e| (DmaBusErrorKind::Write, e))
            });
        if let Err((kind, reason)) = result {
            if let Some(reason) = reason {
                self.halted = true;
                self.halt_reason = Some(reason);
            } else {
                self.dma
                    .inject_bus_error(ch as u8, kind)
                    .expect("active DMA channel");
                self.dma.settle();
            }
            return Default::default();
        }

        self.dma.commit_transfer(ch);
        self.dma.settle();
        DmaStepOutcome {
            transferred: true,
            escape: !local || self.bus.is_code_dirty() || self.dma.ints0() | self.dma.ints1() != 0,
            stalled: false,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    type System = Rp2040System;
    const RAM: u32 = 0x2000_0100;
    fn beat(sys: &mut System, read: u32, write: u32, size: u32) {
        for (offset, value) in [
            (0, read),
            (4, write),
            (8, 1),
            (12, 1 | (size << 2) | (63 << 15)),
        ] {
            sys.dma.write_reg(offset, value, WriteKind::Normal);
        }
        sys.step_dma();
    }
    #[test]
    fn failed_read_never_writes() {
        for bad in [0xd000_0000, 0xe000_e010, 0x6000_0000] {
            let mut sys = System::new();
            sys.bus.write32(&MasterId::Dma, RAM, 123).unwrap();
            beat(&mut sys, bad, RAM, 2);
            assert_eq!(sys.bus.read32(&MasterId::Dma, RAM).unwrap(), 123);
            assert_ne!(sys.dma.read_reg(12) & (1 << 30), 0);
            beat(&mut sys, RAM, bad, 2);
            assert_ne!(sys.dma.read_reg(12) & (1 << 29), 0);
            assert!(!sys.is_halted());
        }
    }
    #[test]
    fn missing_slave_model_obeys_policy() {
        let mut sys = System::new();
        beat(&mut sys, 0x4006_c000, RAM, 2);
        assert!(sys.halt_reason().unwrap().contains("TBMAN"));
        let mut sys = System::new();
        sys.set_mmio_policy(MmioPolicy::Lenient);
        beat(&mut sys, 0x4006_c000, RAM, 2);
        assert!(!sys.is_halted());
        assert_eq!(sys.lenient_mmio_warning_count(), 1);
    }
}
