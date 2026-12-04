/// RTT reader that polls the emulator's memory for RTT data.
///
/// Matches real hardware behavior: probe-rs polls RTT at ~100ms intervals.
/// The reader finds the control block (via ELF symbol or SRAM scan),
/// reads the ring buffer, and writes back the updated read_offset.
pub(crate) struct RttReader {
    poller: essiun_core::rtt_poller::RttPoller,
    /// defmt stream decoder (None if ELF has no defmt metadata).
    pub(crate) defmt: Option<essiun_core::defmt_bridge::DefmtDecoder>,
}

impl RttReader {
    /// Create a new RTT reader. Tries to find _SEGGER_RTT from ELF symbols.
    /// If the ELF contains defmt metadata, also creates a defmt decoder.
    ///
    /// `sram_base` / `sram_size` are the SRAM range the poller walks during
    /// no-symbol scans and validates buffer pointers against. The caller
    /// takes them from `BoardSystem::rtt_capability` so the window matches
    /// the board being polled.
    pub(crate) fn new(elf_data: &[u8], sram_base: u32, sram_size: u32) -> Self {
        let symbol_addr = Self::find_rtt_symbol(elf_data);
        let defmt = essiun_core::defmt_bridge::DefmtDecoder::from_elf(elf_data);
        let config = essiun_core::rtt_poller::RttPollerConfig {
            symbol_addr,
            sram_base,
            sram_size,
        };
        RttReader {
            poller: essiun_core::rtt_poller::RttPoller::with_config(config),
            defmt,
        }
    }

    /// Look up _SEGGER_RTT symbol address from ELF.
    pub(crate) fn find_rtt_symbol(elf_data: &[u8]) -> Option<u32> {
        use object::{Object, ObjectSymbol};
        let file = object::File::parse(elf_data).ok()?;
        for sym in file.symbols() {
            if let Ok("_SEGGER_RTT") = sym.name() {
                return Some(sym.address() as u32);
            }
        }
        None
    }

    /// Poll RTT: read control block, extract data, decode and print.
    pub(crate) fn poll(&mut self, mem: &mut dyn essiun_core::rtt_poller::RttMemory) {
        if let Some((data, is_defmt)) = self.poller.poll(mem) {
            if is_defmt && let Some(ref mut defmt) = self.defmt {
                for line in defmt.decode(&data) {
                    eprintln!("{}", line);
                }
                return;
            }
            let text = String::from_utf8_lossy(&data);
            eprint!("{}", text);
        }
    }
}
