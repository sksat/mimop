use super::*;
use crate::{Drive, PortId};
use mimop::board_io::*;

pub(super) const MASK: u64 = 0xff | (0x1ffb << 16) | (0xfcc09 << 32);

fn pad(n: u8) -> (PortId, usize) {
    match n {
        0..16 => (A, n as usize),
        16..32 => (B, (n - 16) as usize),
        _ => (C, (n - 32) as usize),
    }
}

impl<W: Wiring> Board<W> {
    pub(super) fn pins(&self) -> GpioSnapshot {
        let mut s = GpioSnapshot {
            output: 0,
            output_enable: 0,
            pin_count: 52,
        };
        for n in 0..52 {
            if MASK >> n & 1 == 0 {
                continue;
            }
            let (port, p) = pad(n);
            let state = self.soc.pad(port, p).unwrap();
            s.output |= u64::from(state.high) << n;
            s.output_enable |= u64::from(state.output_enabled) << n;
        }
        s
    }

    pub(super) fn apply_inputs(&mut self) -> Result<(), String> {
        for n in 0..52 {
            if MASK >> n & 1 != 0 {
                self.apply(n)?
            }
        }
        Ok(())
    }

    pub(super) fn apply(&mut self, n: u8) -> Result<(), String> {
        let (port, p) = pad(n);
        let d = if n == W::BUTTONS[0] && self.io.r {
            Drive::Low
        } else if self.io.drive >> n & 1 != 0 {
            if self.io.levels >> n & 1 != 0 {
                Drive::High
            } else {
                Drive::Low
            }
        } else if n == W::BUTTONS[0] || n == 27 || n == W::BUTTONS[1] && self.io.b {
            Drive::PullUp
        } else {
            Drive::Floating
        };
        self.soc.drive_pad(port, p, d)
    }
}

impl<W: Wiring> BoardInput for Board<W> {
    fn i2c_transfer(&mut self, transfer: I2cTransfer) -> Result<(), InputError> {
        self.soc.bus.host_i2c(transfer)
    }
    fn take_i2c_result(&mut self) -> Option<I2cResult> {
        self.soc.bus.i2c_result()
    }
    fn spi_transfer(&mut self, transfer: SpiTransfer) -> Result<(), InputError> {
        self.soc.bus.now = self.soc.now;
        self.soc.bus.sync();
        self.soc.bus.host_spi(transfer)
    }
    fn take_spi_result(&mut self) -> Option<SpiResult> {
        self.soc.bus.buses.replies.pop_front()
    }
    fn usb_peer(&mut self, spec: &str, bytes: &[u8]) -> Result<(), InputError> {
        if !W::USB {
            return Err(InputError::Unsupported("no USB connector".into()));
        }
        self.soc
            .usb_peer_input(spec, bytes)
            .map_err(InputError::InvalidArgument)
    }
    fn usb_peer_state(&self) -> Option<mimop::usb::link::PeerState> {
        self.soc.usb_peer_state()
    }
    fn usb(&mut self) -> Option<&mut dyn mimop::usb::UsbHost> {
        W::USB.then_some(&mut self.soc.bus)
    }
    fn bus_component_support(&self) -> bool {
        true
    }
    fn attach_strip(
        &mut self,
        pin: u8,
        strip: mimop::components::ws2812::Strip,
    ) -> Result<(), InputError> {
        if pin >= 52 || MASK >> pin & 1 == 0 || !strip.uses_clock(HZ) {
            return Err(InputError::InvalidArgument("invalid WS2812 wiring".into()));
        }
        let strips = &mut self.io.strips;
        strips
            .attach(pin, strip)
            .map_err(InputError::InvalidArgument)
    }
    fn attach_bus_component(&mut self, spec: &BusComponentSpec) -> Result<usize, InputError> {
        self.attach_wired(spec).map_err(InputError::InvalidArgument)
    }
    fn set_adc_voltage(&mut self, channel: u8, volts: f64) -> Result<(), InputError> {
        if !(0.0..=6.6).contains(&volts) || channel >= 14 || 0x37ef & (1 << channel) == 0 {
            return Err(InputError::Unsupported(format!(
                "ADC1 channel {channel} voltage {volts}"
            )));
        }
        self.soc
            .set_adc_mv(channel, (volts * 1000.).round() as u32)
            .map_err(InputError::Unsupported)
    }
    fn set_uart_rx_baud_override(&mut self, index: u8, baud: Option<u32>) {
        if index == 0 {
            self.io.console.baud = baud.and_then(std::num::NonZeroU32::new)
        }
    }

    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        self.push_uart_rx_paced(index, byte);
    }

    fn push_uart_rx_paced(&mut self, index: u8, byte: u8) -> UartRxAccept {
        if index != 0 {
            return UartRxAccept::UnknownPort;
        }
        let Some(cfg) = self.line(index, false) else {
            return UartRxAccept::ReceiverDisabled;
        };
        let q = &mut self.io.console.rx;
        let start = q.back().map_or(self.soc.now, |e| e.0);
        let fmt = self.soc.bus.console_format();
        let bits = (fmt.encode(byte.into()) << 1) | (3 << fmt.stop());
        for i in 0..u64::from(fmt.len()) {
            q.push_back((start + i * cfg.bit_ticks_num, Some(bits >> i & 1 != 0)))
        }
        let end = start + fmt.duration(cfg.bit_ticks_num);
        q.push_back((end, None));
        UartRxAccept::Accepted {
            due_tick: Some(end),
        }
    }

    fn input_capabilities(&self) -> InputCapabilities {
        InputCapabilities {
            buttons: vec!["R".into(), "B".into()],
            gpio_drive_mask: MASK,
            gpio_drive_upper: 0,
            adc_channels: 0x37ef,
            paced_uart_ports: 1,
            usb: W::USB,
            ..Default::default()
        }
    }

    fn button_gpio_mask(&self) -> u64 {
        (1 << W::BUTTONS[0]) | (1 << W::BUTTONS[1])
    }
    fn set_button(&mut self, name: &str, pressed: bool) -> Result<(), InputError> {
        let n = match name {
            "R" | "reset" => {
                self.io.r = pressed;
                W::BUTTONS[0]
            }
            "B" | "boot" | "bootsel" => {
                self.io.b = pressed;
                W::BUTTONS[1]
            }
            _ => return Err(InputError::Unsupported(format!("button {name}"))),
        };
        self.apply(n).map_err(InputError::InvalidArgument)
    }

    fn drive_gpio(&mut self, n: u8, level: Option<bool>) -> Result<(), InputError> {
        if n >= 52 || MASK >> n & 1 == 0 {
            return Err(InputError::InvalidArgument(format!("GPIO {n}")));
        }
        let bit = 1u64 << n;
        self.io.drive = (self.io.drive & !bit) | (u64::from(level.is_some()) << n);
        self.io.levels = (self.io.levels & !bit) | (u64::from(level == Some(true)) << n);
        self.apply(n).map_err(InputError::InvalidArgument)
    }
}

impl<W: Wiring> BoardSignals for Board<W> {
    fn bus_components(&self) -> Vec<BusComponentInfo> {
        self.wired_info()
    }
    fn strip_frame(&self) -> Option<Framebuffer<'_>> {
        self.io.strips.frame(self.soc.now)
    }
    fn board_pixels(&self) -> Option<Framebuffer<'_>> {
        self.io.strips.board_frame(self.soc.now)
    }
    fn framebuffer(&self) -> Option<Framebuffer<'_>> {
        self.soc
            .bus
            .buses
            .spi
            .components()
            .iter()
            .find_map(|a| match &a.model {
                mimop::components::spi_target::SpiComponent::St7789(d) => Some(d.frame()),
                _ => None,
            })
    }
    fn host_adc_millivolts(&self, channel: u8) -> Option<u32> {
        self.soc.bus.analog.get(channel as usize).copied().flatten()
    }
    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        if index == 0 {
            std::mem::take(&mut self.io.console.output)
        } else {
            vec![]
        }
    }
    fn led_states(&self) -> LedStates {
        let p = self.soc.pad(A, W::LED_PIN.into()).unwrap();
        LedStates::Single {
            on: p.output_enabled && !p.high,
        }
    }
    fn pin_functions(&self, n: u8) -> Vec<mimop::board_io::PinFunction> {
        if n >= 52 || MASK >> n & 1 == 0 {
            return Vec::new();
        }
        let (port, pin) = pad(n);
        crate::fabric::pin_functions::functions(port as usize * 24 + pin)
    }
    fn selected_pin_functions(&self, n: u8) -> u32 {
        if n >= 52 || MASK >> n & 1 == 0 {
            return 0;
        }
        let (port, pin) = pad(n);
        self.soc.bus.selected_functions(port as usize * 24 + pin)
    }
    fn gpio_output_state(&self) -> GpioSnapshot {
        self.pins()
    }

    fn gpio_pad_levels(&self) -> Option<u64> {
        Some(self.pins().output)
    }

    fn external_gpio_drive(&self) -> GpioDrive {
        GpioDrive {
            drive: self.io.drive,
            level: self.io.levels,
        }
    }

    fn signal_names(&self) -> Vec<(&str, u8)> {
        W::SIGNALS.to_vec()
    }
    fn pin_by_name(&self, name: &str) -> Option<u8> {
        if let Some((_, pin)) = W::SIGNALS
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name.trim()))
        {
            return Some(*pin);
        }
        (0..52)
            .find(|&n| MASK >> n & 1 != 0 && self.pin_label(n) == name)
            .or_else(|| default_pin_by_name(name).filter(|&n| n < 52 && MASK >> n & 1 != 0))
    }

    fn pin_label(&self, n: u8) -> String {
        let (port, p) = pad(n);
        format!("P{port:?}{p}")
    }

    fn uart_tx_line_config(&self, i: u8) -> Option<UartLineConfig> {
        self.line(i, true)
    }

    fn uart_rx_line_config(&self, i: u8) -> Option<UartLineConfig> {
        self.line(i, false)
    }
}
