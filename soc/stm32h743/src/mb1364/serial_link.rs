//! Synchronous digital links between two MB1364 boards.
use super::*;

pub(crate) struct SerialPads {
    pub select: u8,
    pub clock: u8,
    pub output: Option<u8>,
    pub input: Option<u8>,
    pub audio: bool,
}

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
        let tx = self.system.bus().board_spi_pads(master, true)?;
        let rx = peer.system.bus().board_spi_pads(slave, false)?;
        if tx.audio != rx.audio
            || tx.output.is_some() != rx.input.is_some()
            || rx.output.is_some() != tx.input.is_some()
            || self.current_tick() != peer.current_tick()
            || self.sys_clk_hz() != peer.sys_clk_hz()
        {
            return Err("incompatible board clocks or serial modes");
        }
        if [&tx, &rx]
            .iter()
            .any(|p| [Some(p.select), Some(p.clock), p.output, p.input].contains(&Some(BUTTON_PIN)))
        {
            return Err("board button conflicts with serial link");
        }
        loop {
            let due = self.system.bus_mut().observe_spi_transfer(master);
            // WS and SD precede CK. Motorola releases NSS after the last clock.
            if tx.audio {
                self.send_pin(tx.select, peer, rx.select);
            }
            if let (Some(out), Some(input)) = (tx.output, rx.input) {
                self.send_pin(out, peer, input);
            }
            self.send_pin(tx.clock, peer, rx.clock);
            if !tx.audio {
                self.send_pin(tx.select, peer, rx.select);
            }
            if let (Some(out), Some(input)) = (rx.output, tx.input) {
                peer.send_pin(out, self, input);
            }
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
