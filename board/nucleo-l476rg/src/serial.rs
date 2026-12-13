use super::*;
impl NucleoL476rgSystem {
    pub(super) fn uart_config(&self) -> Option<UartLineConfig> {
        let id = UsartId::Usart2;
        let u = self.system.bus().usart(id);
        let cr1 = u.config(usart_reg::CR1)?;
        let cr2 = u.config(usart_reg::CR2)?;
        let brr = u.config(usart_reg::BRR)?;
        let bit = if cr1 & usart_bit::CR1_OVER8 != 0 {
            ((brr >> 4) << 3) | (brr & 7)
        } else {
            brr & 0xffff
        };
        // No prescaler term: STM32L476 USARTs have no PRESC register (RM0351,
        // STM32L476.svd), unlike G0/L4+ where the G071 board applies it.
        let rcc = self.system.bus().rcc();
        let kernel = rcc.kernel_hz(id);
        if bit == 0 || kernel == 0 {
            return None;
        }
        let mut num = u64::from(bit) * u64::from(rcc.hclk_hz());
        let mut den = u64::from(kernel);
        if num.is_multiple_of(den) {
            num /= den;
            den = 1;
        }
        let stop_bits = match (cr2 >> 12) & 3 {
            0 => 1,
            2 => 2,
            _ => return None,
        };
        let width = if cr1 & usart_bit::CR1_M1 != 0 {
            7
        } else if cr1 & usart_bit::CR1_M0 != 0 {
            9
        } else {
            8
        };
        Some(UartLineConfig {
            bit_ticks_num: num,
            bit_ticks_den: den,
            data_bits: width - u8::from(cr1 & usart_bit::CR1_PCE != 0),
            parity: if cr1 & usart_bit::CR1_PCE == 0 {
                UartParity::None
            } else if cr1 & (1 << 9) != 0 {
                UartParity::Odd
            } else {
                UartParity::Even
            },
            stop_bits,
        })
    }
}
impl BoardControl for NucleoL476rgSystem {
    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        if index == 0 {
            self.system
                .inject_rx_on_pin(PortId::A, VCP_RX_PIN as usize, u16::from(byte));
        }
    }
    fn push_uart_rx_paced(&mut self, index: u8, byte: u8) -> UartRxAccept {
        self.push_uart_rx_paced_with_error(index, byte, None)
    }
    fn push_uart_rx_paced_error(
        &mut self,
        index: u8,
        byte: u8,
        error: essiun_core::fault::UartLineError,
    ) -> UartRxAccept {
        self.push_uart_rx_paced_with_error(index, byte, Some(error))
    }
}
impl NucleoL476rgSystem {
    fn push_uart_rx_paced_with_error(
        &mut self,
        index: u8,
        byte: u8,
        error: Option<essiun_core::fault::UartLineError>,
    ) -> UartRxAccept {
        if index != 0 {
            return UartRxAccept::UnknownPort;
        }
        let gpio = self.system.bus().gpio(PortId::A);
        let af = (gpio.config(gpio_reg::AFRL) >> 12) & 15;
        let routed = (gpio.config(gpio_reg::MODER) >> 6) & 3 == 2 && af == 7;
        let u = self.system.bus().usart(UsartId::Usart2);
        if !routed || !u.rx_enabled() {
            return UartRxAccept::ReceiverDisabled;
        }
        let Some(duration) = u.frame_ticks() else {
            return UartRxAccept::BaudUnconfigured;
        };
        let start = self.system.current_tick().0.max(self.next_rx_start);
        let accepted = match error {
            Some(error) => self.system.push_rx_error_on_pin(
                PortId::A,
                VCP_RX_PIN as usize,
                u16::from(byte),
                error,
                Tick(start),
            ),
            None => self.system.push_rx_on_pin(
                PortId::A,
                VCP_RX_PIN as usize,
                u16::from(byte),
                Tick(start),
            ),
        };
        if accepted {
            self.next_rx_start = start.saturating_add(duration);
            UartRxAccept::Accepted {
                due_tick: Some(self.next_rx_start),
            }
        } else {
            UartRxAccept::QueueFull {
                retry_tick: self.next_rx_start,
            }
        }
    }
}
