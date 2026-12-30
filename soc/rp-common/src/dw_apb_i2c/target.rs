//! RP2040 §§4.3.10.1, 4.3.17 and RP2350 §§12.2.10.1, 12.2.17.
use super::*;
use mimop::components::i2c_bus::{Event, Reply};

impl I2c {
    pub(super) fn accepts(&self, address: u8) -> bool {
        self.is_enabled()
            && !self.is_master()
            && self.con & CON_IC_SLAVE_DISABLE == 0
            && self.slave_address() == address as u32
    }

    pub(super) fn start(&mut self, addressed: bool) {
        self.raw_latched |= INT_ACTIVITY | INT_START_DET;
        if addressed {
            self.raw_latched |= INT_RESTART_DET
        }
        self.activity = false;
    }
    pub(super) fn address(&mut self, read: bool) {
        self.activity = true;
        if read && !self.tx_fifo.is_empty() {
            self.abort_fifo(ABRT_SLVFLUSH_TXFIFO)
        }
    }
    pub(super) fn stop(&mut self, addressed: bool) {
        if addressed || self.con & CON_STOP_DET_IFADDRESSED == 0 {
            self.set_stop_det()
        }
        self.activity = false;
    }
    pub(super) fn stretch(&mut self, event: Event, first: bool) -> bool {
        match event {
            Event::Read => {
                // Clearing RD_REQ and supplying DATA_CMD may occur in either order.
                if first && self.tx_fifo.is_empty() {
                    self.raw_latched |= INT_RD_REQ
                }
                self.tx_fifo.is_empty() || self.raw_latched & (INT_RD_REQ | INT_TX_ABRT) != 0
            }
            Event::Write(_) => {
                self.rx_level() == FIFO_DEPTH && self.con & CON_RX_FIFO_FULL_HLD_CTRL != 0
            }
            _ => false,
        }
    }
    pub(super) fn exchange(&mut self, event: Event) -> Reply {
        match event {
            Event::Write(b) => {
                if self.nack {
                    return Reply::Nack;
                }
                self.inject_rx(b)
            }
            Event::Read => {
                if let Some(Cmd::Write(w)) = self.tx_fifo.pop_front() {
                    return Reply::Byte(w.data);
                }
            }
            Event::Ack(false) => {
                self.raw_latched |= INT_RX_DONE;
                // Bulk reads end at the master's NACK (§§4.3.10.1.4, 12.2.10.1.4).
                if !self.tx_fifo.is_empty() {
                    self.abort_fifo(ABRT_SLVFLUSH_TXFIFO)
                }
            }
            _ => {}
        }
        Reply::Ack
    }
}
