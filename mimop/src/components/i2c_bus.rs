//! A single set of SDA/SCL lines. Address and data include their ninth clock.
//! ACK from the reader is delivered at that same boundary.
use crate::components::i2c_target::I2cPort;
use Event::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    Start,
    Restart,
    Address(u8, bool),
    Write(u8),
    Read,
    Ack(bool),
    Stop,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Ack,
    Nack,
    Byte(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Owner {
    External,
    Controller(u8),
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct I2cBus {
    pub port: I2cPort,
    owner: Option<Owner>,
    phase: Option<Event>,
    deadline: Option<u64>,
    numerator: u64,
    denominator: u64,
    credit: u64,
}

impl Event {
    fn clocks(self) -> u64 {
        match self {
            Start | Restart | Stop => 1,
            Address(..) | Write(_) | Read => 9,
            Ack(_) => 0,
        }
    }
}

impl I2cBus {
    pub fn defer(&mut self, n: u64) {
        if let Some(d) = &mut self.deadline {
            *d = d.saturating_add(n);
        }
    }
    #[inline]
    pub fn claim(&mut self, owner: Owner, ticks: u32, hz: u32) -> Result<(), &'static str> {
        if self.owner.is_some() {
            return Err("I2C multiple masters (arbitration unsupported)");
        }
        if ticks == 0 || hz == 0 {
            return Err("I2C zero clock");
        }
        self.owner = Some(owner);
        self.numerator = ticks.into();
        self.denominator = hz.into();
        self.credit = 0;
        Ok(())
    }
    #[inline]
    pub fn owner(&self) -> Option<Owner> {
        self.owner
    }
    #[inline]
    pub fn release(&mut self) {
        self.owner = None;
        self.deadline = None;
        self.phase = None;
    }
    pub fn phase(&self) -> Option<Event> {
        self.phase
    }

    /// Check a participant's saved clock and deadline relative to its phase origin.
    pub fn valid_relative_timing(&self, ticks: u32, hz: u32) -> bool {
        if self.numerator != u64::from(ticks) || self.denominator != u64::from(hz) || hz == 0 {
            return false;
        }
        let (Some(event), Some(delta)) = (self.phase, self.deadline) else {
            return true;
        };
        // Recover the credit at the start of the phase, which must be less than one tick.
        let duration = event.clocks() * self.numerator;
        (duration + self.credit)
            .checked_sub(delta.saturating_mul(self.denominator))
            .is_some_and(|credit| credit < self.denominator)
    }

    #[inline]
    pub fn next_event(&self) -> Option<u64> {
        self.deadline
    }
    #[inline]
    pub fn held(&self) -> Option<Event> {
        self.phase.filter(|_| self.deadline.is_none())
    }
    #[inline]
    pub fn hold(&mut self, event: Event) {
        self.phase = Some(event);
        self.deadline = None;
    }
    #[inline]
    pub fn resume(&mut self, now: u64) {
        if let Some(event) = self.held() {
            self.schedule(now, event)
        }
    }
    #[inline]
    pub fn schedule(&mut self, now: u64, event: Event) {
        let clocks = event.clocks();
        // Carry unused fractions of the last tick across phase and stretch boundaries.
        let duration = clocks * self.numerator;
        let delta = duration
            .saturating_sub(self.credit)
            .div_ceil(self.denominator);
        self.credit += delta * self.denominator;
        self.credit -= duration;
        self.phase = Some(event);
        self.deadline = Some(now.saturating_add(delta));
    }
    #[inline]
    pub fn take_due(&mut self, now: u64) -> Option<Event> {
        if self.deadline? > now {
            return None;
        }
        self.deadline = None;
        self.phase.take()
    }
    #[inline]
    pub fn exchange(&mut self, event: Event) -> Reply {
        match event {
            Start | Restart => self.port.start(),
            Address(addr, read) => {
                if !self.port.address(addr, read) {
                    return Reply::Nack;
                }
            }
            Write(byte) => {
                if !self.port.write(byte) {
                    return Reply::Nack;
                }
            }
            Read => return Reply::Byte(self.port.read()),
            Ack(ack) => self.port.master_ack(ack),
            Stop => self.port.stop(),
        }
        Reply::Ack
    }
}

impl crate::state::RestoreState for I2cBus {
    fn validate_restored(&self) -> Result<(), crate::state::StateError> {
        self.port.validate_restored()?;
        if self.deadline.is_some() && self.phase.is_none()
            || self.owner.is_none() && self.phase.is_some()
            || self.owner.is_some()
                && (self.numerator == 0
                    || self.numerator > u32::MAX.into()
                    || self.denominator > u32::MAX.into()
                    || self.credit >= self.denominator
                    || matches!(self.owner, Some(Owner::Controller(2..))))
        {
            return Err(crate::state::StateError::InvalidState("I2C bus".into()));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests;

mod external;
pub use external::{External, HostMaster};
