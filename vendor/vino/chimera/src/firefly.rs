// SPDX-License-Identifier: GPL-2.0-or-later

//! Firefly (Elgato Prompter XL, `17e9:ff20`) video framing.
//!
//! Measured against DisplayLink Manager 6.3 driving a Prompter XL. A Firefly does not take the
//! Ella-style stream of strip records. It exposes a memory that the host writes into with
//! elements `[u16 len][u16 op][u32 addr][len - 6 bytes]` carried in ordinary type-4 records:
//!
//! - op `0x0080` writes bytes (strip items, the decoder control block and quantiser table);
//! - op `0x0180` writes a gather list, an array of `u32` addresses of `[u16 n][n bytes]` items;
//! - op `0x0381 <list> <u16 bytes>` runs a configuration list, `0x0081 <list> <u16 bytes>` decodes
//!   a frame from a gather list, each bracketed by the empty ops `0x0282` and `0x0182`.
//!
//! The strip items are the ones the Ella encoder emits (with wide AC escapes, as this decoder
//! reads them), padded to whole words. The first frame writes every strip behind the control
//! block and quantiser table, as DLM does; after that only changed strips are uploaded, and every
//! kick lists every strip on the panel wherever it lives ([`Memory`]). A record's `aux` word is the zero padding that rounds its body to 16 bytes.

/// DLM's sealed decoder configuration: an empty mode header, two wide and three narrow code
/// tables, all written into the low half and executed by [`config_kick_record`].
const CONFIG_HEX: &str = "22008000000000001a000b03040202000200000000000000020000000000000000000000ca0080001c000000c2000d00010000000000000006000000000000001c000000000000007800000000000000f001000000000000e007000000000000c01f000000000000807f00000000000000ff0100000004000000000000000000000000000000000000000000000000000000000000000000030000000000000015000000000000006900000000000000d101000000000000a107000000000000411f000000000000817e00000000000001fd010001fc0300000000000000000000000000000000000000000000000000ca008000e0000000c2000d01010000000000000006000000000000001c000000000000007800000000000000f001000000000000e007000000000000c01f000000000000807f00000000000000ff01000000000000fe070000001000000000000000000000000000000000000000000000000000030000000000000015000000000000006900000000000000d101000000000000a107000000000000411f000000000000817e00000000000001fd01000000000001fa070001f80f000000000000000000000000000000000036008000a40100002e00090214000100000002000000040000000800000010000000200000004000000080000000000100000002000400001e008000d401000016000903090001000000020000000400000008000f0002002a008000ec010000220009040f0001000000020000000400000008000000100000002000000040007f000200";

/// The 1920x1088 mode block (`[0x1a][0x030b]`, layout word `0x1800`) DLM writes ahead of a frame.
const CONTROL_HEX: &str = "1a000b03040202000200800740040018020080074004001800000000";

/// The quantiser table (`[0x52][0x000a]`), identical to the one the encoder quantises with.
const QUANT_HEX: &str = "52000a000100010000004000400010001000100010001000100010002000200020000100010001001000100004001000100004002000200008000100010001002000200002002000200002004000400004000000";

const CONFIG_LIST_ADDR: u32 = 0x210;

/// The two halves of the device memory frames alternate between.
pub const HALVES: [u32; 2] = [0x0018_0000, 0x0000_0000];
#[cfg(test)]
const HALF_SIZE: u32 = 0x0018_0000;
/// Within a half: control block at +0, quantiser table at +0x1c, gather list at +0x70, items
/// from +0x24b0, exactly where DLM put its first frame.
const QUANT_OFFSET: u32 = 0x1c;
const LIST_OFFSET: u32 = 0x70;
const DATA_OFFSET: u32 = 0x24b0;
/// The largest record body DLM sends (63 elements of 64 bytes), and the most list entries it
/// puts in one element.
const MAX_BODY: usize = 4032;
const LIST_CHUNK_ENTRIES: usize = 900;

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("valid hex constant"))
        .collect()
}

/// One memory element.
pub fn element(op: u16, addr: u32, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + data.len());
    out.extend_from_slice(&((6 + data.len()) as u16).to_le_bytes());
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&addr.to_le_bytes());
    out.extend_from_slice(data);
    out
}

/// Pad a body to 16 bytes, returning the padded body and the `aux` word that states the pad.
pub fn pad16(mut body: Vec<u8>) -> (Vec<u8>, u16) {
    let pad = (16 - body.len() % 16) % 16;
    body.resize(body.len() + pad, 0);
    (body, pad as u16)
}

/// A plain type-4 record carrying `body`.
pub fn raw_record(body: Vec<u8>) -> Vec<u8> {
    let (body, aux) = pad16(body);
    let mut out = Vec::with_capacity(16 + body.len());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&((16 + body.len() - 4) as u16).to_le_bytes());
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&aux.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// The 16-byte body of the sealed stream opener, `stream_open(kind = 2)` plus host random.
pub fn opener_body(random: &[u8; 10]) -> Vec<u8> {
    let mut out = vec![0x04, 0x00, 0x08, 0x04, 0x02, 0x00];
    out.extend_from_slice(random);
    out
}

/// The narrow (counted 16-bit) form of a code table, as DLM states table 2.
#[cfg(test)]
const NARROW_TABLE_1: [u16; 20] = [
    1, 0, 2, 0, 4, 0, 8, 0, 16, 0, 32, 0, 64, 0, 128, 0, 256, 0, 512, 1024,
];

/// A narrow code table item, padded to 4 bytes with the pad counted in its length, as DLM does.
#[cfg(test)]
fn narrow_table(index: u16, values: &[u16]) -> Vec<u8> {
    let mut item = vec![0, 0];
    item.extend_from_slice(&((index << 8) | 0x0009).to_le_bytes());
    item.extend_from_slice(&(values.len() as u16).to_le_bytes());
    for v in values {
        item.extend_from_slice(&v.to_le_bytes());
    }
    item.resize(item.len().div_ceil(4) * 4, 0);
    let len = (item.len() - 2) as u16;
    item[..2].copy_from_slice(&len.to_le_bytes());
    item
}

/// The config items as DLM writes them, `(addr, item)`.
fn dlm_config_items() -> Vec<(u32, Vec<u8>)> {
    let body = hex(CONFIG_HEX);
    let mut out = Vec::new();
    let mut o = 0usize;
    while o + 8 <= body.len() {
        let l = u16::from_le_bytes([body[o], body[o + 1]]) as usize;
        let addr = u32::from_le_bytes([body[o + 4], body[o + 5], body[o + 6], body[o + 7]]);
        out.push((addr, body[o + 8..o + 2 + l].to_vec()));
        o += 2 + l;
    }
    out
}

/// The sealed decoder configuration body and the addresses of its items, in list order.
///
/// DLM's own tables (wide AC, narrow DC and sync), matching the encoder's mixed spelling.
pub fn config() -> (Vec<u8>, Vec<u32>) {
    let items: Vec<Vec<u8>> = dlm_config_items().into_iter().map(|(_, item)| item).collect();
    let mut body = Vec::new();
    let mut list = Vec::new();
    let mut addr = 0u32;
    for item in items {
        body.extend(element(0x0080, addr, &item));
        list.push(addr);
        addr += item.len().div_ceil(4) as u32 * 4;
    }
    (body, list)
}

/// The type-2 announce that follows the configuration.
pub fn announce_record() -> Vec<u8> {
    let mut out = vec![0u8; 32];
    out[2] = 0x1c;
    out[4] = 0x02;
    out
}

/// The record that lists and runs the configuration.
pub fn config_kick_record(items: &[u32]) -> Vec<u8> {
    let list: Vec<u8> = items.iter().flat_map(|a| a.to_le_bytes()).collect();
    let mut body = element(0x0180, CONFIG_LIST_ADDR, &list);
    body.extend(element(0x0282, 0, &[]));
    body.extend(element(
        0x0381,
        CONFIG_LIST_ADDR,
        &(list.len() as u16).to_le_bytes(),
    ));
    body.extend(element(0x0182, 0, &[]));
    raw_record(body)
}

/// Bound the footprint of a complete 2040-strip picture to 2,611,200
/// bytes, leaving space for replacements, lists and bank alignment.
pub(crate) const MAX_STRIP_BODY: usize = 1280 - 2;

/// Firefly consumes the codec body directly with a length including word padding.
/// Leave room for the eight-byte memory element header in one record.
pub(crate) fn strip_item(body: &[u8]) -> Result<Vec<u8>, crate::kshim::Error> {
    let len = (body.len() + 2).next_multiple_of(4);
    if body.len() > MAX_STRIP_BODY || len + 8 > MAX_BODY {
        return Err(crate::kshim::kernel::error::code::EOVERFLOW);
    }
    let mut item = Vec::with_capacity(len);
    item.extend_from_slice(&((len - 2) as u16).to_le_bytes());
    item.extend_from_slice(body);
    item.resize(len, 0);
    Ok(item)
}

/// Pull the strip items (`[u16 n][01 28 ...]`, length prefix included) out of Ella records.
pub fn items_from_ella(records: &[Vec<u8>]) -> Vec<Vec<u8>> {
    let stream: Vec<u8> = records.concat();
    let mut items = Vec::new();
    let mut off = 0usize;
    while off + 16 <= stream.len() {
        let size = u16::from_le_bytes([stream[off + 2], stream[off + 3]]) as usize;
        let stride = size + 4;
        if stride < 16 || stride % 16 != 0 || off + stride > stream.len() {
            break;
        }
        let body = &stream[off + 16..off + stride];
        if body.len() >= 4 && body[2..4] == [0x01, 0x28] {
            let mut p = 0usize;
            while p + 2 <= body.len() {
                let n = u16::from_le_bytes([body[p], body[p + 1]]) as usize;
                if n == 0 || p + 2 + n > body.len() {
                    break;
                }
                // DLM's strips are always a whole number of 32-bit words ([u16 n] + n, n % 4 == 2);
                // pad ours the same way with zero bytes past the bitstream.
                let mut item = body[p..p + 2 + n].to_vec();
                while item.len() % 4 != 0 {
                    item.push(0);
                }
                let padded = (item.len() - 2) as u16;
                item[0..2].copy_from_slice(&padded.to_le_bytes());
                items.push(item);
                p += 2 + n;
            }
        }
        off += stride;
    }
    items
}

/// Where a strip item draws, as a `(y, x)` key that sorts strips row-major.
pub fn strip_position(item: &[u8]) -> Option<(u16, u16)> {
    if item.len() < 8 || item[2..4] != [0x01, 0x28] {
        return None;
    }
    let x = u16::from_le_bytes([item[4], item[5]]);
    let y = u16::from_le_bytes([item[6], item[7]]);
    Some((y, x))
}

/// One frame, ready to send: the plaintext of its sealed header (padded) with that header's
/// `aux`, then the plain records in order.
pub struct Frame {
    pub header: Vec<u8>,
    pub header_aux: u16,
    pub records: Vec<Vec<u8>>,
    pub strips: usize,
    pub dropped: usize,
}

/// DLM's first frame, laid out whole in the half at `base`; pins the layout [`Memory`] starts from.
#[cfg(test)]
pub fn build_frame(base: u32, items: &[Vec<u8>]) -> Frame {
    let mut header = element(0x0080, base, &hex(CONTROL_HEX));
    header.extend(element(0x0080, base + QUANT_OFFSET, &hex(QUANT_HEX)));
    let (header, header_aux) = pad16(header);

    let mut list: Vec<u32> = vec![base, base + QUANT_OFFSET];
    let mut records = Vec::new();
    let mut body = Vec::with_capacity(MAX_BODY);
    let mut addr = base + DATA_OFFSET;
    let end = base + HALF_SIZE;
    let mut dropped = 0usize;
    for item in items {
        if addr + item.len() as u32 > end {
            dropped += 1;
            continue;
        }
        let el = element(0x0080, addr, item);
        if body.len() + el.len() > MAX_BODY {
            records.push(raw_record(std::mem::take(&mut body)));
        }
        body.extend(el);
        list.push(addr);
        addr = (addr + item.len() as u32 + 3) & !3;
    }
    if !body.is_empty() {
        records.push(raw_record(body));
    }

    let list_addr = base + LIST_OFFSET;
    let list_bytes: Vec<u8> = list.iter().flat_map(|a| a.to_le_bytes()).collect();
    let chunks: Vec<&[u8]> = list_bytes.chunks(LIST_CHUNK_ENTRIES * 4).collect();
    for (index, chunk) in chunks.iter().enumerate() {
        let mut body = element(
            0x0180,
            list_addr + (index * LIST_CHUNK_ENTRIES * 4) as u32,
            chunk,
        );
        if index + 1 == chunks.len() {
            body.extend(element(0x0282, 0, &[]));
            body.extend(element(
                0x0081,
                list_addr,
                &(list_bytes.len() as u16).to_le_bytes(),
            ));
            body.extend(element(0x0182, 0, &[]));
        }
        records.push(raw_record(body));
    }
    Frame {
        header,
        header_aux,
        records,
        strips: list.len() - 2,
        dropped,
    }
}

/// Device memory: two 1.5 MiB halves (`0x000000` and `0x180000`), 3 MiB in all. DLM only ever
/// used the bottom of each half; the whole 3 MiB was exercised on a Prompter XL with this code.
const MEMORY_END: u32 = 0x0030_0000;
/// Room for one list (2042 entries) past DLM's data offset in each half.
const LIST_SLOT: u32 = 0x2000;
/// List slots in kick order, alternating halves; a slot is reused every fourth kick, so a list is
/// never rewritten while a kick that may still be decoding it is in [`PROTECT_DEPTH`].
const LIST_SLOTS: [u32; 4] =
    [HALVES[0] + LIST_OFFSET, LIST_OFFSET, HALVES[0] + DATA_OFFSET, DATA_OFFSET];
/// How many recent lists the device may still be reading; nothing they name is overwritten.
/// Four is a margin: how far the decoder can run behind the kicks has not been measured.
const PROTECT_DEPTH: usize = 4;
/// The two strip data ranges, `[start, end)`: after the low list slots, and after the
/// control block and the high list slots.
const DATA_RANGES: [(u32, u32); 2] = [
    (DATA_OFFSET + LIST_SLOT, HALVES[0]),
    (HALVES[0] + DATA_OFFSET + LIST_SLOT, MEMORY_END),
];

/// Index holes by both address (for coalescing) and size (for best fit).
/// Split the two data regions at bank boundaries before the first allocation.
#[derive(Default)]
struct Holes {
    by_addr: std::collections::BTreeMap<u32, u32>,
    by_size: std::collections::BTreeSet<(u32, u32)>,
}

impl Holes {
    fn insert(&mut self, at: u32, n: u32) {
        self.by_addr.insert(at, n);
        self.by_size.insert((n, at));
    }

    fn remove(&mut self, at: u32, n: u32) {
        self.by_addr.remove(&at);
        self.by_size.remove(&(n, at));
    }

    fn take(&mut self, n: u32) -> Option<u32> {
        let &(size, at) = self.by_size.range((n, 0)..).next()?;
        self.remove(at, size);
        if size > n {
            self.insert(at + n, size - n);
        }
        Some(at)
    }

    fn release(&mut self, mut at: u32, mut n: u32) {
        if let Some((&prev, &len)) = self.by_addr.range(..at).next_back() {
            if prev + len == at && prev / BANK == at / BANK {
                self.remove(prev, len);
                at = prev;
                n += len;
            }
        }
        if let Some(&len) = self.by_addr.get(&(at + n)) {
            if at / BANK == (at + n) / BANK {
                self.remove(at + n, len);
                n += len;
            }
        }
        self.insert(at, n);
    }
}

const BANK: u32 = 0x0008_0000;
type Position = (u16, u16);
type Extent = (u32, u32);

/// Each strip owns an extent until replaced. Hold the old extent for four
/// kicks, then reuse it independently of long-lived neighbours.
pub struct Memory {
    live: std::collections::BTreeMap<Position, Extent>,
    holes: Holes,
    retired: [Vec<Extent>; PROTECT_DEPTH],
    kicks: u32,
    pending: std::collections::BTreeSet<Position>,
    queue: std::collections::VecDeque<Position>,
}

impl Default for Memory {
    fn default() -> Self {
        Self::new()
    }
}

impl Memory {
    pub fn new() -> Self {
        let mut holes = Holes::default();
        for (mut at, end) in DATA_RANGES {
            while at < end {
                let len = (end - at).min(BANK - at % BANK);
                holes.insert(at, len);
                at += len;
            }
        }
        Self {
            live: Default::default(),
            holes,
            retired: Default::default(),
            kicks: 0,
            pending: Default::default(),
            queue: Default::default(),
        }
    }

    pub fn kicks(&self) -> u32 {
        self.kicks
    }

    pub fn has_pending(&self) -> bool {
        !self.queue.is_empty()
    }

    /// Coalesce newer pixels in place without losing a waiting strip's turn.
    /// A frame uses the newest available value even when its position was
    /// queued several frames ago.
    pub fn frame(
        &mut self,
        changed: &[Position],
        all: &std::collections::BTreeMap<Position, Vec<u8>>,
    ) -> Frame {
        let first = self.live.is_empty();
        let retiring = &mut self.retired[self.kicks as usize % PROTECT_DEPTH];
        for (at, n) in retiring.drain(..) {
            self.holes.release(at, n);
        }
        if first {
            self.queue.extend(all.keys().copied());
            self.pending.extend(all.keys().copied());
        } else {
            for &pos in changed {
                if self.pending.insert(pos) {
                    self.queue.push_back(pos);
                }
            }
        }

        let mut records = Vec::new();
        let mut body = Vec::with_capacity(MAX_BODY);
        for _ in 0..self.queue.len() {
            let pos = self.queue.pop_front().unwrap();
            let Some(item) = all.get(&pos) else {
                self.pending.remove(&pos);
                continue;
            };
            let n = (item.len() as u32 + 3) & !3;
            let Some(at) = self.holes.take(n) else {
                self.queue.push_back(pos);
                continue;
            };
            if let Some(old) = self.live.insert(pos, (at, n)) {
                retiring.push(old);
            }
            self.pending.remove(&pos);
            if body.len() + 8 + item.len() > MAX_BODY {
                records.push(raw_record(body));
                body = Vec::with_capacity(MAX_BODY);
            }
            body.extend_from_slice(&((6 + item.len()) as u16).to_le_bytes());
            body.extend_from_slice(&0x80u16.to_le_bytes());
            body.extend_from_slice(&at.to_le_bytes());
            body.extend_from_slice(item);
        }
        if !body.is_empty() {
            records.push(raw_record(body));
        }

        let (header, header_aux, mut list) = if first {
            let base = HALVES[0];
            let mut header = element(0x0080, base, &hex(CONTROL_HEX));
            header.extend(element(0x0080, base + QUANT_OFFSET, &hex(QUANT_HEX)));
            let (header, aux) = pad16(header);
            (header, aux, vec![base, base + QUANT_OFFSET])
        } else {
            (Vec::new(), 0, Vec::new())
        };
        list.extend(self.live.values().map(|&(addr, _)| addr));
        let list_addr = LIST_SLOTS[self.kicks as usize % LIST_SLOTS.len()];
        records.extend(list_records(list_addr, &list));
        self.kicks = self.kicks.wrapping_add(1);
        Frame { header, header_aux, records, strips: list.len(), dropped: self.pending.len() }
    }
}

/// The gather list at `list_addr`, written in DLM-sized chunks, followed by its kick.
fn list_records(list_addr: u32, list: &[u32]) -> Vec<Vec<u8>> {
    let list_bytes: Vec<u8> = list.iter().flat_map(|a| a.to_le_bytes()).collect();
    let chunks: Vec<&[u8]> = list_bytes.chunks(LIST_CHUNK_ENTRIES * 4).collect();
    let mut records = Vec::new();
    for (index, chunk) in chunks.iter().enumerate() {
        let mut body = element(0x0180, list_addr + (index * LIST_CHUNK_ENTRIES * 4) as u32, chunk);
        if index + 1 == chunks.len() {
            body.extend(element(0x0282, 0, &[]));
            body.extend(element(0x0081, list_addr, &(list_bytes.len() as u16).to_le_bytes()));
            body.extend(element(0x0182, 0, &[]));
        }
        records.push(raw_record(body));
    }
    records
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_have_dlm_lengths() {
        let (body, list) = config();
        assert!(!body.is_empty());
        let last = dlm_config_items().last().unwrap().1.len() as u32;
        assert!(list[5] + last <= CONFIG_LIST_ADDR);
        assert_eq!(list.len(), 6);
        assert_eq!(hex(CONTROL_HEX).len(), 28);
        assert_eq!(hex(QUANT_HEX).len(), 84);
    }

    #[test]
    fn dlm_tables_round_trip() {
        let items = dlm_config_items();
        assert_eq!(items.len(), 6);
        assert_eq!(items[3].1, narrow_table(2, &NARROW_TABLE_1));
    }

    #[test]
    fn first_frame_header_matches_dlm() {
        let frame = build_frame(HALVES[0], &[]);
        assert_eq!(frame.header.len(), 128);
        assert_eq!(frame.header_aux, 0);
        assert_eq!(&frame.header[..8], &hex("2200800000001800")[..]);
    }

    #[test]
    fn config_kick_matches_dlm() {
        let record = config_kick_record(&[0x0, 0x1c, 0xe0, 0x1a4, 0x1d4, 0x1ec]);
        assert_eq!(record.len(), 80);
        assert_eq!(&record[16..20], &hex("1e008001")[..]);
        assert_eq!(record[10], 6);
    }

    #[test]
    fn full_motion_keeps_all_positions_current_across_reuse() {
        let mut mem = Memory::new();
        let mut all = std::collections::BTreeMap::new();
        for i in 0..2040u16 {
            all.insert((i / 30, i % 30), vec![0; 256]);
        }
        let keys = all.keys().copied().collect::<Vec<_>>();
        for frame in 0..40 {
            for item in all.values_mut() {
                item[0] = frame;
            }
            assert_eq!(mem.frame(&keys, &all).dropped, 0);
            assert_eq!(mem.live.len(), 2040);
            assert_eq!(mem.holes.by_size.len(), mem.holes.by_addr.len());
        }
    }

    #[test]
    fn memory_never_overwrites_a_recent_list_and_every_listed_strip_reads_back() {
        // Simulate the device: apply every element write to the device memory, then
        // check each list entry reads back the current item for its position.
        let mut seed = 0x1234_5678u32;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let item = |x: u16, y: u16, r: u32| {
            let len = 40 + (r % 1400) as usize;
            let mut v = vec![(r & 0xff) as u8; len];
            v[..2].copy_from_slice(&((len - 2) as u16).to_le_bytes());
            v[2..4].copy_from_slice(&[0x01, 0x28]);
            v[4..6].copy_from_slice(&x.to_le_bytes());
            v[6..8].copy_from_slice(&y.to_le_bytes());
            v
        };
        let mut all = std::collections::BTreeMap::new();
        for y in 0..68u16 {
            for x in 0..30u16 {
                let r = rnd();
                all.insert((y * 16, x * 64), item(x * 64, y * 16, r));
            }
        }
        let mut mem = Memory::new();
        let mut ram = vec![0u8; MEMORY_END as usize];
        let mut recent: std::collections::VecDeque<Vec<(u32, u32)>> = Default::default();
        let mut last_list: Vec<(u32, u32)> = Vec::new();
        // What the device shows: the item each listed address held when it was kicked.
        let mut shown: std::collections::BTreeMap<(u16, u16), Vec<u8>> = Default::default();
        for frame in 0..460 {
            let mut changed = Vec::new();
            let count = if frame >= 400 { 0 } else if frame % 50 == 7 { 2040 } else { (rnd() % 120) as usize };
            for _ in 0..count {
                let r = rnd();
                let key = (((r >> 8) % 68) as u16 * 16, ((r >> 16) % 30) as u16 * 64);
                let it = item(key.1, key.0, rnd());
                all.insert(key, it);
                changed.push(key);
            }
            let f = mem.frame(&changed, &all);
            // Every address a recent list named must be untouched by this frame's writes.
            if frame > 0 {
                recent.push_back(std::mem::take(&mut last_list));
                while recent.len() > PROTECT_DEPTH {
                    recent.pop_front();
                }
            }
            let prev: Vec<(u32, u32)> = recent.iter().flatten().copied().collect();
            let mut list = Vec::new();
            for rec in &f.records {
                let body = &rec[16..];
                let mut p = 0;
                while p + 8 <= body.len() {
                    let l = u16::from_le_bytes([body[p], body[p + 1]]) as usize;
                    if l < 6 {
                        break;
                    }
                    let op = u16::from_le_bytes([body[p + 2], body[p + 3]]);
                    let ad = u32::from_le_bytes(body[p + 4..p + 8].try_into().unwrap());
                    let data = &body[p + 8..p + 2 + l];
                    if op == 0x80 {
                        for &(pa, pn) in &prev {
                            assert!(
                                ad + data.len() as u32 <= pa || pa + pn <= ad,
                                "frame {frame} overwrote a strip a recent list reads"
                            );
                        }
                    }
                    if op == 0x80 || op == 0x180 {
                        assert!(ad as usize + data.len() <= MEMORY_END as usize, "write past the end of device memory");
                        ram[ad as usize..ad as usize + data.len()].copy_from_slice(data);
                    }
                    if op == 0x81 {
                        let n = u16::from_le_bytes([data[0], data[1]]) as usize;
                        list = ram[ad as usize..ad as usize + n]
                            .chunks(4)
                            .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
                            .collect();
                    }
                    p += 2 + l;
                }
            }
            let strips: Vec<u32> = if frame == 0 { list[2..].to_vec() } else { list.clone() };
            assert_eq!(strips.len(), all.len());
            for (addr, (key, _)) in strips.iter().zip(all.iter()) {
                let a = *addr as usize;
                let n = u16::from_le_bytes([ram[a], ram[a + 1]]) as usize + 2;
                let item = ram[a..a + n].to_vec();
                let x = u16::from_le_bytes([item[4], item[5]]);
                let y = u16::from_le_bytes([item[6], item[7]]);
                assert_eq!((y, x), *key, "frame {frame}: list entry holds another position");
                assert_eq!(a as u32 / BANK, (a + n - 1) as u32 / BANK, "frame {frame}: strip crosses a bank");
                last_list.push((*addr, (n as u32 + 3) & !3));
                shown.insert(*key, item);
            }
            if !mem.has_pending() {
                assert_eq!(shown, all, "frame {frame}: settled picture differs");
            }
            if frame >= 400 && !mem.has_pending() {
                break;
            }
            assert!(frame < 460, "changes never drained");
        }
    }

    #[test]
    fn strips_round_trip_into_list() {
        let mut ella = vec![0u8; 16];
        let mut body = Vec::new();
        for _ in 0..3 {
            body.extend_from_slice(&54u16.to_le_bytes());
            body.extend_from_slice(&[0x01, 0x28]);
            body.extend_from_slice(&[0u8; 52]);
        }
        let (body, _) = pad16(body);
        ella[2..4].copy_from_slice(&((16 + body.len() - 4) as u16).to_le_bytes());
        ella.extend(body);
        let items = items_from_ella(&[ella]);
        assert_eq!(items.len(), 3);
        let frame = build_frame(HALVES[0], &items);
        assert_eq!(frame.strips, 3);
        // One data record of three 64-byte elements, one list record carrying the kick.
        assert_eq!(frame.records.len(), 2);
        assert_eq!(frame.records[0].len(), 16 + 192);
        assert_eq!(&frame.records[0][16..24], &hex("3e008000b0241800")[..]);
    }
}
