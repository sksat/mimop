use mimop::assert_dsl::MemWidth;
use mimop::board::{Board, GpioSnapshot, LedStates, LoadResult, Registers, UartRxAccept};
use mimop::board_io::{BoardInput, BoardSignals, GpioDrive, InputCapabilities, InputError};
use mimop::ethernet::{EthernetFrame, EthernetHost, LostFrames, PushError};
use mimop::time::Tick;
#[derive(Default)]
pub struct Fake {
    pub plugged: bool,
    pub next_frames: Vec<Vec<u8>>,
    pub pending: usize,
    pub frames: Vec<EthernetFrame>,
    pub sent: Vec<u64>,
    pub lost: Option<LostFrames>,
    pub tick: u64,
    pub double_clock: bool,
    pub pads: u64,
    pub upper_pads: u64,
    pub step_edges: Vec<(u64, u64, u64)>,
    pub drive: GpioDrive,
    pub tx: Vec<u8>,
    pub chunks: Vec<Vec<u8>>,
    pub halt_at: Option<u64>,
    pub uart_mode: u8,
    pub uart_attempts: usize,
}
impl Fake {
    fn lose_pending(&mut self) {
        if self.pending != 0 {
            self.lost
                .get_or_insert(LostFrames {
                    first: Tick(self.tick),
                    count: 0,
                })
                .count += std::mem::take(&mut self.pending);
        }
    }
}

impl EthernetHost for Fake {
    fn cable_plugged(&self) -> bool {
        self.plugged
    }
    fn set_cable(&mut self, plugged: bool) {
        if !plugged {
            self.lose_pending();
        }
        self.plugged = plugged
    }
    fn push_frame(&mut self, _: Vec<u8>) -> Result<(), PushError> {
        if !self.plugged {
            return Err(PushError::Unplugged);
        }
        self.pending += 1;
        if self.tick == 0 {
            self.lose_pending();
        }
        self.sent.push(self.tick);
        Ok(())
    }
    fn take_frames(&mut self) -> Vec<EthernetFrame> {
        std::mem::take(&mut self.frames)
    }
    fn take_lost_frames(&mut self) -> Option<LostFrames> {
        self.lost.take()
    }
}

impl BoardInput for Fake {
    fn push_uart_rx(&mut self, _: u8, _: u8) {}
    fn push_uart_rx_paced(&mut self, _: u8, _: u8) -> UartRxAccept {
        self.uart_attempts += 1;
        match self.uart_mode {
            1 => UartRxAccept::BaudUnconfigured,
            2..=4 if self.uart_attempts == 1 => UartRxAccept::QueueFull {
                retry_tick: self.tick + 2,
            },
            4 => UartRxAccept::BaudUnconfigured,
            _ => UartRxAccept::Accepted {
                due_tick: Some(self.tick + 3),
            },
        }
    }

    fn ethernet(&mut self) -> Option<&mut dyn EthernetHost> {
        Some(self)
    }
    fn input_capabilities(&self) -> InputCapabilities {
        InputCapabilities {
            gpio_drive_mask: 1 << 2,
            gpio_drive_upper: 0,
            ethernet: true,
            paced_uart_ports: if self.uart_mode == 3 && self.uart_attempts > 0 {
                0
            } else {
                1
            },
            ..Default::default()
        }
    }
    fn drive_gpio(&mut self, pin: u8, level: Option<bool>) -> Result<(), InputError> {
        if pin != 2 {
            return Err(InputError::Unsupported("pin".into()));
        }
        self.drive.drive = if level.is_some() { 1 << 2 } else { 0 };
        self.drive.level = if level == Some(true) { 1 << 2 } else { 0 };
        Ok(())
    }
}
impl BoardSignals for Fake {
    fn drain_uart_tx(&mut self, _: u8) -> Vec<u8> {
        std::mem::take(&mut self.tx)
    }
    fn led_states(&self) -> LedStates {
        unimplemented!()
    }
    fn gpio_output_state(&self) -> GpioSnapshot {
        GpioSnapshot {
            output: 0,
            output_enable: 0,
            pin_count: 26,
        }
    }

    fn gpio_pad_levels(&self) -> Option<u64> {
        Some(self.pads)
    }
    fn gpio_upper_levels(&self) -> u64 {
        self.upper_pads
    }
    fn gpio_step_edges(&self) -> &[(u64, u64, u64)] {
        &self.step_edges
    }
}

impl mimop::board::BoardDebug for Fake {
    fn cpu_registers(&self) -> Box<dyn Registers> {
        unimplemented!()
    }
    fn read_memory(&self, _: u64, _: MemWidth) -> Option<u64> {
        None
    }
}
impl Board for Fake {
    fn load_elf(&mut self, _: &[u8]) -> Result<LoadResult, String> {
        unimplemented!()
    }
    fn step_one(&mut self) -> bool {
        if self.is_halted() {
            return false;
        }
        self.pending = 0;
        self.tick += 2;
        if self.plugged {
            if self.next_frames.is_empty() {
                self.next_frames.push(vec![self.tick as u8; 70]);
            }
            for data in self.next_frames.drain(..) {
                self.frames.push(EthernetFrame {
                    start: Tick(self.tick - 1),
                    end: Tick(self.tick),
                    data,
                });
            }
        }
        self.pads = if self.drive.level != 0 {
            (1 << 2) | (1 << 25)
        } else {
            0
        };
        if !self.chunks.is_empty() {
            self.tx.extend(self.chunks.remove(0));
        }
        true
    }
    fn run_until(&mut self, _: Tick) {
        unimplemented!()
    }
    fn is_halted(&self) -> bool {
        self.halt_at.is_some_and(|t| self.tick >= t)
    }
    fn halt_reason(&self) -> Option<&str> {
        self.is_halted().then_some("test halt")
    }
    fn current_tick(&self) -> Tick {
        Tick(self.tick)
    }
    fn sys_clk_hz(&self) -> u64 {
        if self.double_clock && self.tick >= 4 {
            2_000_000
        } else {
            1_000_000
        }
    }

    fn debug_summary(&self) -> String {
        String::new()
    }
}
