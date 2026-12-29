use super::{
    PioRegMap, RP2040_PIO_MAP,
    irq::IrqPort,
    v1::{Extension, Sample},
};
/// V0 machines share a live byte. V1 machines share an immutable sample and accumulate effects.
pub trait PioVersion {
    /// Saved state specific to this version.
    type Ext: Default + Clone + std::fmt::Debug + serde::Serialize + serde::de::DeserializeOwned;
    /// IRQ interface exposed to executing machines.
    type Port: IrqPort;
    /// IRQ context shared by machines during one tick.
    type Cycle;
    /// Deferred flag updates returned to the caller.
    type IrqOut: Default;
    /// Capture the flags visible at the start of a tick.
    fn sample(flags: u32) -> Self::Cycle;
    /// Borrow the live flags or the sampled cycle port.
    fn port<'a>(flags: &'a mut u8, cycle: &'a mut Self::Cycle) -> &'a mut Self::Port;
    /// Extract pending updates after all machines have stepped.
    fn effects(cycle: Self::Cycle) -> Self::IrqOut;
    /// Apply local updates with set taking priority over clear.
    fn commit(flags: &mut u8, effects: Self::IrqOut);
    /// Expose V1 configuration when supported.
    fn extension(_: &Self::Ext) -> Option<&Extension> {
        None
    }
    /// Allow V1 configuration changes when supported.
    fn extension_mut(_: &mut Self::Ext) -> Option<&mut Extension> {
        None
    }
    /// Select the hardware register layout.
    const MAP: PioRegMap;
}
#[derive(Clone, Debug)]
/// RP2040 uses immediate local IRQ updates.
pub struct V0;
#[derive(Clone, Debug)]
/// RP2350 uses synchronous linked IRQ updates.
pub struct V1;
impl PioVersion for V0 {
    type Port = u8;
    type Cycle = ();
    type IrqOut = ();
    fn sample(_: u32) {}
    fn port<'a>(flags: &'a mut u8, _: &'a mut ()) -> &'a mut u8 {
        flags
    }
    fn effects(_: ()) {}
    fn commit(_: &mut u8, _: ()) {}
    type Ext = ();
    const MAP: PioRegMap = RP2040_PIO_MAP;
}
impl PioVersion for V1 {
    type Port = Sample;
    type Cycle = Sample;
    type IrqOut = u64;
    fn sample(flags: u32) -> Sample {
        Sample::new(flags)
    }
    fn port<'a>(_: &'a mut u8, cycle: &'a mut Sample) -> &'a mut Sample {
        cycle
    }
    fn effects(cycle: Sample) -> u64 {
        cycle.effects
    }
    fn commit(flags: &mut u8, effects: u64) {
        *flags = (*flags & !((effects >> 24) as u8)) | effects as u8;
    }
    type Ext = Extension;
    fn extension(e: &Extension) -> Option<&Extension> {
        Some(e)
    }
    fn extension_mut(e: &mut Extension) -> Option<&mut Extension> {
        Some(e)
    }
    const MAP: PioRegMap = super::RP2350_PIO_MAP;
}
