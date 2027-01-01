pub use mimop_cortex_m::bmp::*;

// Keep CoreSight, bit-band and bulk memory accesses on the debugger's own paths.
pub fn narrow_peripheral(a: u32, n: usize) -> bool {
    matches!(n, 1 | 2)
        && a.is_multiple_of(n as u32)
        && matches!(a, 0x4000_0000..=0x41ff_ffff | 0x4400_0000..=0x5bff_ffff)
}
#[macro_export]
macro_rules! impl_bmp_machine {
    ([$($bounds:tt)*] $sys:ty, $core:expr, $device:expr, $($extra:tt)*) => {
        impl $($bounds)* $crate::bmp::Machine for $sys {
            const DEVICE: u32 = $device;
            const CORE: u32 = $core;

            fn memory_accessible(&self, _: u8) -> bool { self.bus.debug_visible() }
            fn tick(&self) -> u64 { self.current_tick().0 }
            fn hz(&self) -> u32 { self.sys_clk_hz() }
            fn failed(&self) -> bool { self.halt_reason().is_some() }
            fn sleeping(&self) -> bool { self.is_sleeping() }
            fn warnings(&self) -> Vec<String> { self.lenient_mmio_warnings() }
            fn software_reset(&mut self) -> bool {
                if let Err(e) = self.system_reset($crate::ip::ResetCause::Software) {
                    self.halt = Some(e);
                    false
                } else {
                    true
                }
            }
            fn bus_write(&mut self, a: u32, b: &[u8]) -> bool {
                self.cpu_write_sized(a, b).is_ok()
            }
            fn narrow_read(&mut self, a: u32, b: &mut [u8]) -> Option<bool> {
                if !self.bus.debug_memory(a, b.len()) { return Some(false); }
                if !$crate::bmp::narrow_peripheral(a, b.len()) { return None; }
                use mimop::bus::BusAccessor;
                let result = if b.len() == 1 {
                    self.bus_mut().read8(&(), a).map(|v| b[0] = v)
                } else {
                    self.bus_mut().read16(&(), a).map(|v| b.copy_from_slice(&v.to_le_bytes()))
                };
                Some(result.is_ok())
            }
            fn narrow_write(&mut self, a: u32, b: &[u8]) -> Option<bool> {
                if !self.bus.debug_memory(a, b.len()) { return Some(false); }
                $crate::bmp::narrow_peripheral(a, b.len()).then(|| self.bus_write(a, b))
            }
            $($extra)*
        }
    };
}
