//! One owner advances equal-frequency boards, device first on tied ticks.
//! Between steps each board owns its own serialized register bank.
use super::*;

pub trait Participant<const F: u64> {
    fn link(&mut self) -> &mut Link<F>;
    fn schedule_link(&mut self);
    fn ticks(&self) -> u64;
    fn step_tick(&mut self);
}
pub struct Pair<const F: u64, H, D> {
    pub host: H,
    pub device: D,
    spare: Option<Box<Controller>>,
}
impl<const F: u64, H: Participant<F>, D: Participant<F>> Pair<F, H, D> {
    pub fn new(mut host: H, mut device: D) -> Result<Self, &'static str> {
        let h = host.link();
        let d = device.link();
        if h.cable
            || d.cable
            || h.port.peer.is_some()
            || d.port.peer.is_some()
            || d.device.hosting()
        {
            return Err("expected two disconnected USB ports");
        }
        h.port.paired = true;
        h.cable = true;
        d.external = true;
        d.cable = true;
        device.schedule_link();
        Self::resume(host, device)
    }
    /// Resume two snapshots taken together between steps.
    pub fn resume(mut host: H, mut device: D) -> Result<Self, &'static str> {
        if host.ticks() != device.ticks()
            || !host.link().port.paired
            || !device.link().external
            || device.link().device.hosting()
        {
            return Err("incompatible USB pair");
        }
        let spare = Box::new(Controller::new(device.link().device.variant()));
        Ok(Self {
            host,
            device,
            spare: Some(spare),
        })
    }
    pub fn run_until(&mut self, end: u64) -> Result<(), &'static str> {
        while self.host.ticks() < end {
            self.step_one()?;
        }
        Ok(())
    }
    pub fn step_one(&mut self) -> Result<(), &'static str> {
        let now = self.host.ticks();
        if self.device.ticks() != now {
            return Err("USB clocks diverged");
        }
        self.device.step_tick();
        if self.device.link().device.hosting() {
            return Err("two USB hosts");
        }
        let h = self.host.link();
        let d = self.device.link();
        h.port.board = Some(std::mem::replace(&mut d.device, self.spare.take().unwrap()));
        self.host.schedule_link();
        self.host.step_tick();
        let d = self.device.link();
        self.spare = Some(std::mem::replace(
            &mut d.device,
            self.host.link().port.board.take().ok_or("USB link reset")?,
        ));
        self.device.schedule_link();
        if self.host.ticks() != now + 1 || self.device.ticks() != now + 1 {
            return Err("USB board stopped");
        }
        Ok(())
    }
}
