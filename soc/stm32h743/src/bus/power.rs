//! RM0433 §§6, 8.5. Neither deep mode has a scheduled wake source.
use super::*;
use usart::bit::{CR1_UE, CR1_UESM};

impl Stm32h743Bus {
    pub(crate) fn enter_sleep(&mut self, deep: bool) -> Result<(), &'static str> {
        let mode = if deep {
            self.pwr.deep_mode()?
        } else {
            PowerState::Sleep
        };
        let armed = CR1_UE | CR1_UESM;
        if mode == PowerState::Stop
            && UsartId::ALL.into_iter().any(|id| {
                self.rcc.usart_enabled(id)
                    && self.usart(id).peek(usart::reg::CR1).unwrap() & armed == armed
            })
        {
            return Err("Stop with USART/LPUART CR1.UESM");
        }
        self.power = mode;
        if deep {
            self.deadline.set(Some(None));
        }
        Ok(())
    }

    pub(crate) fn advance_stop(&mut self, now: Tick) -> u64 {
        let delta = now.0 - self.now.0;
        if delta != 0 {
            for t in &mut self.tim {
                t.resume_clock(now);
            }
            for u in &mut self.usart {
                u.skip_gated_interval(now);
            }
            for spi in &mut self.links.spi {
                spi.skip_gated_interval(delta);
            }
            for i2c in &mut self.links.i2c {
                i2c.skip_gated_interval(delta);
            }
            self.links.refresh_deadline();
            self.now = now;
        }
        self.sample_ports();
        delta
    }

    pub(crate) fn exit_stop(&mut self) -> Result<(), &'static str> {
        self.power = PowerState::Run;
        self.pwr.exit_stop();
        self.rcc.exit_stop()?;
        self.refresh()?;
        self.check_limits()
    }
}
