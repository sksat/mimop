//! Physical XIP RAM and tags. Addresses are relative to the cached alias.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct Tag {
    address: Option<u32>,
    pinned: bool,
    retagged: bool,
    dirty: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct XipCache {
    #[serde(serialize_with = "save_data")]
    data: Vec<u8>,
    #[serde(serialize_with = "save_tags")]
    tags: Vec<Tag>,
    pub exact: bool,
    pub strict: bool,
    pub fault: Option<u32>,
    counts: [u32; 2],
    warned: bool,
    rng: u32,
    #[serde(serialize_with = "save_next")]
    next: Vec<bool>,
}

// Snapshot diagnostics describe physical slots independently of lazy allocation.
impl std::fmt::Debug for XipCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let data: Vec<_> = self
            .data
            .as_chunks::<8>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, line)| **line != [0; 8])
            .collect();
        let tags: Vec<_> = self
            .tags
            .iter()
            .enumerate()
            .filter(|(_, tag)| tag.address.is_some())
            .collect();
        let next: Vec<_> = self
            .next
            .iter()
            .enumerate()
            .filter_map(|(set, &high)| high.then_some(set))
            .collect();
        f.debug_struct("XipCache")
            .field("data", &data)
            .field("tags", &tags)
            .field("exact", &self.exact)
            .field("strict", &self.strict)
            .field("fault", &self.fault)
            .field("counts", &self.counts)
            .field("warned", &self.warned)
            .field("rng", &self.rng)
            .field("next", &next)
            .finish()
    }
}

impl Default for XipCache {
    fn default() -> Self {
        Self {
            data: Vec::new(),
            tags: Vec::new(),
            exact: false,
            strict: false,
            fault: None,
            counts: [0; 2],
            warned: false,
            rng: 1,
            next: Vec::new(),
        }
    }
}

pub type Writeback = (u32, [u8; 8]);

// Keep the snapshot independent of whether a cache operation has materialised the tags.
fn save_array<T: Default + Clone + Serialize, S: serde::Serializer>(
    v: &[T],
    n: usize,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if v.is_empty() {
        vec![T::default(); n].serialize(serializer)
    } else {
        v.serialize(serializer)
    }
}
fn save_tags<S: serde::Serializer>(tags: &[Tag], serializer: S) -> Result<S::Ok, S::Error> {
    save_array(tags, 2048, serializer)
}
fn save_data<S: serde::Serializer>(data: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    save_array(data, 16384, serializer)
}
fn save_next<S: serde::Serializer>(next: &[bool], serializer: S) -> Result<S::Ok, S::Error> {
    save_array(next, 1024, serializer)
}

impl XipCache {
    fn allocate_tags(&mut self) {
        if self.tags.is_empty() {
            self.tags.resize(2048, Tag::default());
            self.data.resize(16384, 0);
            self.next.resize(1024, false);
        }
    }

    pub fn record(&mut self, hit: bool) {
        if self.exact {
            self.counts[0] = self.counts[0].saturating_add(u32::from(hit));
            self.counts[1] = self.counts[1].saturating_add(1);
        }
    }
    pub fn counter(&mut self, offset: u32, clear: bool) -> u32 {
        if !self.exact && !std::mem::replace(&mut self.warned, true) {
            eprintln!("XIP counters require --xip-cache-exact");
        }
        let counter = &mut self.counts[usize::from(offset == 16)];
        if clear {
            *counter = 0
        }
        *counter
    }

    pub fn valid(&self) -> bool {
        matches!(
            (self.data.len(), self.tags.len(), self.next.len()),
            (0, 0, 0) | (16384, 2048, 1024)
        ) && self.rng != 0
    }

    pub fn ram(&mut self) -> &mut [u8] {
        self.allocate_tags();
        &mut self.data
    }

    fn index(&self, a: u32, way: Option<bool>) -> Option<usize> {
        if self.tags.is_empty() {
            return None;
        }
        let set = (a as usize >> 3) & 1023;
        [set, set + 1024]
            .into_iter()
            .find(|&i| way.is_none_or(|w| w == (i >= 1024)) && self.tags[i].address == Some(a & !7))
    }

    fn bytes(&self, i: usize) -> [u8; 8] {
        self.data[i * 8..i * 8 + 8].try_into().unwrap()
    }

    pub fn lookup(&self, a: u32, way: Option<bool>) -> Option<[u8; 8]> {
        Some(self.bytes(self.index(a, way)?))
    }

    /// RP2350-E11 changes the clean line's tag after the old tag was used for write-back.
    pub fn retag_after_clean(&mut self, a: u32) {
        self.allocate_tags();
        let tag = &mut self.tags[(a as usize >> 3) & 2047];
        tag.address = Some(a & 0x3fffff8);
        tag.retagged = true;
    }
    pub fn overrides(&self) -> impl Iterator<Item = u32> + '_ {
        self.tags
            .iter()
            .filter(|tag| tag.pinned || tag.retagged)
            .filter_map(|tag| tag.address)
    }
    pub fn has_flash_override(&self) -> bool {
        self.tags
            .iter()
            .any(|t| (t.pinned || t.retagged) && t.address.is_some_and(|a| a < 0x1000000))
    }

    pub fn pinned(&self, a: u32, way: Option<bool>) -> bool {
        self.index(a, way).is_some_and(|i| self.tags[i].pinned)
    }

    pub fn store(&mut self, a: u32, data: [u8; 8], way: Option<bool>) -> bool {
        let Some(i) = self.index(a, way) else {
            return false;
        };
        self.data[i * 8..i * 8 + 8].copy_from_slice(&data);
        self.tags[i].dirty = !self.tags[i].pinned;
        true
    }

    fn clean(&mut self, i: usize) -> Option<Writeback> {
        if !std::mem::take(&mut self.tags[i].dirty) {
            return None;
        }
        Some((self.tags[i].address?, self.bytes(i)))
    }

    /// A random victim gets one attempt, even when the other way is free.
    pub fn fill(
        &mut self,
        a: u32,
        data: [u8; 8],
        way: Option<bool>,
        random: bool,
    ) -> Option<Writeback> {
        let set = (a as usize >> 3) & 1023;
        self.allocate_tags();
        let i = self.index(a, way).unwrap_or_else(|| {
            let high = way.unwrap_or_else(|| {
                if random {
                    self.rng ^= self.rng << 13;
                    self.rng ^= self.rng >> 17;
                    self.rng ^= self.rng << 5;
                    self.rng & 1 != 0
                } else {
                    self.next[set] = !self.next[set];
                    !self.next[set]
                }
            });
            set + 1024 * usize::from(high)
        });
        if self.tags[i].pinned {
            return None;
        }
        let old = self.clean(i);
        self.tags[i] = Tag {
            address: Some(a & !7),
            ..Tag::default()
        };
        self.data[i * 8..i * 8 + 8].copy_from_slice(&data);
        old
    }

    pub fn flush(&mut self) {
        self.tags.fill(Tag::default())
    }

    pub fn maintain(&mut self, a: u32, way: Option<bool>) -> Option<Writeback> {
        self.allocate_tags();
        let physical = (a as usize >> 3) & 2047;
        match a & 7 {
            0 | 1 if way.is_none_or(|w| w == (physical >= 1024)) => {
                if a & 1 != 0 {
                    return self.clean(physical);
                }
                self.tags[physical] = Tag::default();
            }
            2 | 3 => {
                let i = self.index(a, way)?;
                if a & 1 != 0 {
                    return self.clean(i);
                }
                self.tags[i] = Tag::default();
            }
            7 if way.is_none_or(|w| w == (physical >= 1024)) => {
                if let Some(i) = self.index(a, way) {
                    self.tags[i] = Tag::default()
                }
                self.tags[physical] = Tag {
                    address: Some(a & !7),
                    dirty: false,
                    pinned: true,
                    retagged: false,
                };
            }
            _ => {}
        }
        None
    }
}

/// Direct boot shims skip serial traffic but share the controller's preimages.
pub fn rom_update(
    nor: &mut mimop::components::spi_nor::SpiNor,
    array: &mut [u8],
    offset: usize,
    len: usize,
    program: Option<&[u8]>,
) -> Option<()> {
    let end = offset.checked_add(len)?;
    if end > array.len() || program.is_some_and(|p| p.len() != len) {
        return None;
    }
    for base in (offset & !7..end).step_by(8) {
        let line: &mut [u8; 8] = array.get_mut(base..base + 8)?.try_into().ok()?;
        let old = *line;
        for (i, byte) in line.iter_mut().enumerate() {
            if (offset..end).contains(&(base + i)) {
                *byte = program.map_or(0xff, |p| *byte & p[base + i - offset]);
            }
        }
        if old != *line
            && let Some(lines) = &mut nor.changed_lines
        {
            lines.entry(base as u32).or_insert(old);
        }
    }
    Some(())
}
