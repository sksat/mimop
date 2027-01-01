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
    pub(crate) fn serial_output(&self, port: PortId, pin: usize) -> Option<bool> {
        use PortId::*;
        use UsartId::*;
        if port == B && matches!(pin, 0 | 5 | 10 | 11) && self.alternate(port, pin, 12) {
            let i = usize::from(matches!(pin, 5 | 11));
            return (self.comp.csr[i] & 1 != 0).then_some(self.comp.value & (1 << i) != 0);
        }
        for (id, tx, rx, af) in SERIAL {
            let u = self.usart(id);
            if (port, pin) == if u.swapped() { rx } else { tx } && self.alternate(port, pin, af) {
                return u.tx_pad_at(self.now);
            }
        }
        if self.alternate(port, pin, 7) {
            let ck = match (port, pin) {
                (A, 8) | (B, 5) => Some(Usart1),
                (A, 4) => Some(Usart2),
                (B, 0 | 12) | (C, 12) => Some(Usart3),
                _ => None,
            };
            if let Some(id) = ck {
                return self.usart(id).clock_level();
            }
        }
        let (id, af) = match (port, pin) {
            (A, 12) | (B, 3) => (Usart1, 7),
            (A, 1) => (Usart2, 7),
            (B, 1 | 14) | (D, 2) => (Usart3, 7),
            (B, 12) => (Lpuart1, 8),
            (A, 15) => (Uart4, 8),
            (B, 4) => (Uart5, 8),
            _ => return None,
        };
        self.alternate(port, pin, af)
            .then(|| self.usart(id).rts_high())
            .flatten()
    }
    pub(super) fn routed_rx(&self, port: PortId, pin: usize) -> Option<UsartId> {
        SERIAL.into_iter().find_map(|(id, tx, rx, af)| {
            let u = self.usart(id);
            let rx = if u.swapped() ^ u.single_wire() {
                tx
            } else {
                rx
            };
            (rx == (port, pin) && self.alternate(port, pin, af)).then_some(id)
        })
    }
    pub(super) fn route_tx(&mut self) {
        for id in UsartId::ALL {
            if !self.usart[id.index()].has_tx() {
                continue;
            }
            for frame in self.usart[id.index()].take_tx() {
                for (instance, tx, rx, af) in SERIAL {
                    let (p, tx) = if self.usart(id).swapped() { rx } else { tx };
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
