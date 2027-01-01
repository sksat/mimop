//! DS10198 alternate functions for LQFP64. TX routes at completion, RX at enqueue.
use super::*;
use crate::af::SERIAL;
use crate::gpio::reg::{AFRH, AFRL, MODER};
impl Stm32l476Bus {
    pub(super) fn alternate(&self, port: PortId, pin: usize, af: u32) -> bool {
        let g = self.gpio(port);
        g.config(MODER) >> (2 * pin) & 3 == 2
            && g.config(if pin < 8 { AFRL } else { AFRH }) >> (4 * (pin % 8)) & 15 == af
    }
    pub(super) fn routed_rx(&self, port: PortId, pin: usize) -> Option<UsartId> {
        SERIAL.into_iter().find_map(|(id, p, tx, rx, af)| {
            let u = self.usart(id);
            let rx = if u.swapped() ^ u.single_wire() {
                tx
            } else {
                rx
            };
            (p == port && rx == pin && self.alternate(p, rx, af)).then_some(id)
        })
    }
    pub(super) fn route_tx(&mut self) {
        for id in UsartId::ALL {
            for frame in self.usart[id.index()].take_tx() {
                for (instance, p, tx, rx, af) in SERIAL {
                    let tx = if self.usart(id).swapped() { rx } else { tx };
                    if instance == id && self.alternate(p, tx, af) {
                        self.pin_tx[p.index()][tx].push(frame);
                    }
                }
            }
        }
    }
    pub fn take_tx_on_pin(&mut self, port: PortId, pin: usize) -> Vec<TxFrame> {
        self.pin_tx[port.index()]
            .get_mut(pin)
            .map(std::mem::take)
            .unwrap_or_default()
    }
    pub fn inject_rx_on_pin(&mut self, port: PortId, pin: usize, data: u16, now: Tick) -> bool {
        let Some(id) = self.routed_rx(port, pin) else {
            return false;
        };
        self.set_now(now);
        self.usart_mut(id).inject_rx(data, now);
        true
    }
    pub fn push_rx_on_pin(&mut self, port: PortId, pin: usize, data: u16, at: Tick) -> bool {
        let at = at.max(self.now);
        self.routed_rx(port, pin)
            .is_some_and(|id| self.usart_mut(id).push_rx(data, at))
    }
    pub fn push_rx_error_on_pin(
        &mut self,
        port: PortId,
        pin: usize,
        data: u16,
        error: mimop::fault::UartLineError,
        at: Tick,
    ) -> bool {
        let at = at.max(self.now);
        self.routed_rx(port, pin)
            .is_some_and(|id| self.usart_mut(id).push_rx_error(data, error, at))
    }
}
