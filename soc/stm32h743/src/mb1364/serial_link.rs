//! Synchronous digital links between two MB1364 boards.
use super::*;

impl<M: Model> Mb1364<M> {
    fn send_pin<N: Model>(&self, src: u8, peer: &mut Mb1364<N>, dst: u8) {
        let port = PORTS[usize::from(src / 16)];
        let value = self
            .system
            .bus()
            .gpio(port)
            .af_output(usize::from(src % 16));
        let mask = 1u64 << dst;
        let drive = &mut peer.host_drive;
        if (drive.drive & mask != 0).then_some(drive.level & mask != 0) == value {
            return;
        }
        drive.drive &= !mask;
        drive.level &= !mask;
        if let Some(high) = value {
            drive.drive |= mask;
            if high {
                drive.level |= mask;
            }
        }
        peer.system
            .bus_mut()
            .gpio_mut(PORTS[usize::from(dst / 16)])
            .set_external(usize::from(dst % 16), value);
        peer.system.sample_gpio_inputs();
    }

    /// Advance an active, internally clocked transfer between boards on the same tick grid.
    /// Both saved boards retain their own drives and shifter phase between calls.
    pub fn run_linked_spi_until<N: Model>(
        &mut self,
        master: SpiId,
        peer: &mut Mb1364<N>,
        slave: SpiId,
        limit: Tick,
    ) -> Result<(), &'static str> {
        let (tx, audio) = self.system.bus().board_spi_pads(master, true)?;
        let (rx, other) = peer.system.bus().board_spi_pads(slave, false)?;
        if audio != other
            || self.current_tick() != peer.current_tick()
            || self.sys_clk_hz() != peer.sys_clk_hz()
        {
            return Err("incompatible board clocks or serial modes");
        }
        if [tx, rx].iter().flatten().any(|&p| p == BUTTON_PIN) {
            return Err("board button conflicts with serial link");
        }
        loop {
            let due = self.system.bus_mut().observe_spi_transfer(master);
            // WS and SD precede CK. Motorola releases NSS after the last clock.
            let order = if audio { [0, 2, 1] } else { [2, 1, 0] };
            for k in order {
                self.send_pin(tx[k], peer, rx[k]);
            }
            peer.send_pin(rx[3], self, tx[3]);
            let now = self.current_tick();
            if now >= limit {
                return Ok(());
            }
            let end = due.ok_or("no active serial clock")?.min(limit);
            if end <= now {
                return Err("serial edge cannot be resolved on this tick grid");
            }
            self.run_until_clock_change(end);
            peer.run_until_clock_change(end);
            if self.current_tick() != end
                || peer.current_tick() != end
                || self.sys_clk_hz() != peer.sys_clk_hz()
            {
                return Err("board clocks diverged during serial transfer");
            }
        }
    }
}
