pub use essiun_core::debug::DebugState;

/// Mainline STM32s share the ELF loader's writable memory windows, including aliases.
#[macro_export]
macro_rules! impl_mainline_debug {
    ([$($bounds:tt)*] $system:ty, $count:expr) => {
        essiun_cortex_m::impl_cortex_m_debug!([$($bounds)*] $system, mainline, $count);
        impl $($bounds)* $system {
            fn debug_pc(&self) -> u32 {
                self.cpu.pc()
            }
            fn debug_patch(&mut self, a: u32, byte: u8) -> bool {
                use $crate::bus::MainlineBus;
                let Some(end) = a.checked_add(1) else {
                    return false;
                };
                self.bus.load_segment(a, end, &[byte]).is_ok()
            }
            fn invalidate_debug_code(&mut self) {
                // Code aliases may have separate cache entries.
                self.cache = DecodeCache::new();
                self.poll_ff_backoff = Backoff::default();
            }
        }
    };
}
