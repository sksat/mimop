/// Debug writes use the ELF loader's writable memory windows, including aliases.
#[macro_export]
macro_rules! impl_v7m_debug {
    ([$($bounds:tt)*] $system:ty, $count:expr $(, $visible:ident)? $(; $memory:ident)?) => {
        $crate::impl_cortex_m_debug!([$($bounds)*] $system, v7m, $count $(, $visible)? $(; $memory)?);
        impl $($bounds)* $system {
            pub(super) fn debug_read_mapped_word(&mut self, a: u32) -> Option<u32> {
                match a {
                    // SysTick COUNTFLAG must survive observation.
                    0xe000e010..=0xe000e018 => {
                        Some(self.scs.systick_at(self.tick.0).peek(a - 0xe000e000))
                    }
                    // The software lock is invisible to a debugger (DDI 0553B D1.2.65).
                    0xe0001fb4 => Some(0),
                    0xe0001004 => self.scs.read_at(a, self.tick.0).ok(),
                    0xe000e100..=0xe000e7ff | 0xe000ef00 => self.scs.nvic.read(a).ok(),
                    0xe0001000..=0xe0001fff | 0xe000e000..=0xe000efff => self.scs.read(a).ok(),
                    _ => self.cpu_read32(a).ok(),
                }
            }
            #[cold]
            pub(super) fn debug_bkpt(&mut self) -> bool {
                if !self.debug.trap() {
                    return false;
                }
                // Undo the provisional retirement while preserving any fetch stall.
                self.executed -= 1;
                self.tick.0 -= 1;
                true
            }
            fn debug_pc(&self) -> u32 {
                self.cpu.pc()
            }
            fn debug_patch(&mut self, a: u32, byte: u8) -> bool {
                use $crate::v7m::elf::ElfTarget;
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
