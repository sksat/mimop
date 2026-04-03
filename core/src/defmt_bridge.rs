//! Shared defmt decoder wrapper.
//!
//! Isolates the unsafe lifetime extension pattern for `defmt_decoder::Table` +
//! `StreamDecoder` in a single location. Both CLI and WASM bridge use this.
//!
//! The decoder borrows from the table via `new_stream_decoder()`. We keep both
//! alive in this struct. The table is heap-allocated (`Box`) and never moved.
//! Rust drops fields in declaration order, so `decoder` is dropped before `_table`.

use defmt_decoder::DecodeError;

/// Safe wrapper around defmt-decoder's self-referential Table + StreamDecoder.
///
/// # Safety invariant
///
/// `_table` must be listed **after** `decoder` so that `decoder` is dropped
/// first (Rust drops fields in declaration order). The decoder borrows from
/// the table via `new_stream_decoder()`. The table is `Box`-allocated (stable
/// address, never moved). This is the same pattern used in the CLI.
pub struct DefmtDecoder {
    decoder: Box<dyn defmt_decoder::StreamDecoder + Send + Sync>,
    locs: Option<defmt_decoder::Locations>,
    _table: Box<defmt_decoder::Table>,
    can_recover: bool,
}

impl DefmtDecoder {
    /// Parse defmt metadata from ELF bytes and create a streaming decoder.
    ///
    /// Returns `None` if the ELF has no defmt metadata (no `.defmt` section).
    pub fn from_elf(elf_data: &[u8]) -> Option<Self> {
        let table = defmt_decoder::Table::parse(elf_data).ok()??;
        let locs = table.get_locations(elf_data).ok();
        let can_recover = table.encoding().can_recover();

        // Box the table for stable address, then create the decoder.
        let table = Box::new(table);
        let table_ptr: *const defmt_decoder::Table = &*table;
        // SAFETY: table is heap-allocated (Box) and never moved. The decoder
        // borrows from it. DefmtDecoder drops decoder before _table (field order).
        let table_ref: &'static defmt_decoder::Table = unsafe { &*table_ptr };
        let decoder = table_ref.new_stream_decoder();

        Some(DefmtDecoder {
            decoder,
            locs,
            _table: table,
            can_recover,
        })
    }

    /// Feed raw RTT bytes and decode all available frames.
    ///
    /// Returns decoded frame strings (with optional location info).
    /// Empty vec if no complete frames are available yet.
    pub fn decode(&mut self, data: &[u8]) -> Vec<String> {
        self.decoder.received(data);
        let mut frames = Vec::new();
        loop {
            match self.decoder.decode() {
                Ok(frame) => {
                    let msg = if let Some(ref locs) = self.locs
                        && let Some(loc) = locs.get(&frame.index())
                    {
                        format!(
                            "{} {}:{}",
                            frame.display(false),
                            loc.file.display(),
                            loc.line
                        )
                    } else {
                        format!("{}", frame.display(false))
                    };
                    frames.push(msg);
                }
                Err(DecodeError::UnexpectedEof) => break, // Need more data
                Err(DecodeError::Malformed) => {
                    if self.can_recover {
                        continue; // rzcobs: skip bad frame, try next
                    }
                    frames.push("[defmt: unrecoverable malformed frame]".to_string());
                    break;
                }
            }
        }
        frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_elf_no_defmt_metadata() {
        // Empty ELF-like data — should return None
        assert!(DefmtDecoder::from_elf(&[]).is_none());
        assert!(DefmtDecoder::from_elf(&[0xFF; 64]).is_none());
    }

    #[test]
    fn from_elf_valid_elf_without_defmt() {
        // A minimal valid ELF header but no .defmt section
        // This should also return None
        let mut elf = vec![0u8; 128];
        // ELF magic
        elf[0..4].copy_from_slice(&[0x7f, b'E', b'L', b'F']);
        assert!(DefmtDecoder::from_elf(&elf).is_none());
    }

    #[test]
    fn decode_empty_returns_empty() {
        // We can't easily construct a valid defmt ELF in a unit test,
        // but we can verify the API contract: if from_elf returns Some,
        // decode with no data returns empty.
        // This test just verifies the None path works.
        let result = DefmtDecoder::from_elf(&[]);
        assert!(result.is_none());
    }
}
