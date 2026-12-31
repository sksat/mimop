pub use mimop_cortex_m::bmp::*;
#[macro_export]
macro_rules! impl_bmp_machine {
    ([$($bounds:tt)*] $sys:ty, $core:expr, $device:expr, $($extra:tt)*) => {
        impl $($bounds)* $crate::bmp::Machine for $sys {
            const DEVICE: u32 = $device;
            const CORE: u32 = $core;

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
            $($extra)*
        }
    };
}
