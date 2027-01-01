use super::*;
use crate::ip::{serial::Context, uart::Uart};
use mimop::board::UartRxAccept;
impl Bus {
    fn with_uart<R>(&mut self, i: usize, f: impl FnOnce(&mut Uart, &mut Context) -> R) -> R {
        let mut c = Context {
            now: self.now,
            base: UART[i],
            out: &mut self.events,
            discard: 0,
            failure: &mut self.failure,
            ram: self.power.dma(&mut self.ram),
            pads: self.pads,
        };
        let u = &mut self.uart[i];
        let result = f(u, &mut c);
        let due = u.deadline();
        if self.serial_due[i] != due {
            self.serial_due[i] = due;
            self.schedule_serial();
        }
        self.irq_dirty |= 1 << i;
        result
    }
    pub(super) fn uart_access(&mut self, i: usize, o: u32, w: Option<u32>) -> Option<u32> {
        let r = self.with_uart(i, |u, c| u.access(c, o, w)).or_else(|| {
            let reason = match o {
                0 | 8 | 0x2c => "task or EasyDMA range",
                0x508..=0x514 => "PSEL (disable before routing)",
                _ => "register or value",
            };
            self.failure = Some(format!(
                "unsupported {} {reason} at {:#010x}",
                name(UART[i]),
                UART[i] + o
            ));
            None
        })?;
        if w.is_some() && matches!(o, 0x500 | 0x56c) {
            let u = &self.uart[i];
            if u.config & 1 == 0 && u.mode != 0 {
                self.with_uart(i, |u, c| u.flow(c))?;
            }
            let u = &self.uart[i];
            self.hwfc = (self.hwfc & !(1 << i)) | (u8::from(u.mode != 0 && u.config & 1 != 0) << i);
        }
        if w.is_some() && matches!(o, 0..=0x2c | 0x500 | 0x51c | 0x56c) || o == 0x518 {
            self.resolve()
        }
        Some(r)
    }
    pub(super) fn uart_flow(&mut self) -> bool {
        let mut changed = false;
        for i in 0..2 {
            if self.hwfc & (1 << i) == 0 {
                continue;
            }
            let before = self.uart[i].tx_line();
            if self.with_uart(i, |u, c| u.flow(c)).is_none() {
                self.failure = Some(format!("UART{i} flow control task failed"))
            }
            changed |= before != self.uart[i].tx_line();
        }
        changed
    }
    pub(super) fn serial_advance(&mut self) {
        for i in 0..3 {
            if self.serial_due[6 + i] == Some(self.now) {
                self.host_advance(i)
            }
        }
        let mut pins = false;
        for i in 0..4 {
            if self.serial_due[i + 2] == Some(self.now) {
                pins |= i == 3;
                self.advance_port(i);
            }
        }
        for i in 0..2 {
            if self.serial_due[i] == Some(self.now) {
                pins = true;
                if self.with_uart(i, |u, c| u.advance(c)).is_none() {
                    self.failure = Some(format!("UARTE{i} invalid EasyDMA transfer"))
                }
            }
        }
        if pins {
            self.resolve()
        }
    }
    pub fn receive(&mut self, i: u8, b: u8, paced: bool) -> UartRxAccept {
        use UartRxAccept::*;
        let i = usize::from(i);
        let Some(u) = self.uart.get(i) else {
            return UnknownPort;
        };
        if !u.accept() {
            return ReceiverDisabled;
        }
        if paced && u.wire.len() >= 4096 {
            return QueueFull {
                retry_tick: u.wire[0].end,
            };
        }
        let due_tick = self.with_uart(i, |u, c| {
            if paced {
                Some(u.enqueue(c.now, b))
            } else {
                u.arrival(c, b);
                None
            }
        });
        if !paced || self.uart[i].wire.len() == 1 {
            self.inputs()
        }
        Accepted { due_tick }
    }
}
