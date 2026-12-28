// SPDX-License-Identifier: GPL-2.0-or-later

//! Firefly (Elgato Prompter XL, `17e9:ff20`, and Elgato Prompter, `17e9:ff1a`) video framing.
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
#[cfg(test)]
const CONTROL_HEX: &str = "1a000b03040202000200800740040018020080074004001800000000";

/// The layout word of the mode block, as DLM states it for the XL's 1920x1088. The Prompter's
/// 1024x608 drew the same picture with this, `0x0f00` and `0x0d80`, so it is not derived.
const LAYOUT_WORD: u16 = 0x1800;

/// The mode block DLM writes ahead of a stream's first frame, for a surface of whole strips.
fn control_block(width: u16, height: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(28);
    let plane = [0x0002, width, height, LAYOUT_WORD];
    for word in [0x001a, 0x030b, 0x0204, 0x0002].into_iter().chain(plane).chain(plane).chain([0, 0]) {
        out.extend_from_slice(&u16::to_le_bytes(word));
    }
    out
}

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
/// used the bottom of each half; the whole 3 MiB was exercised on both Prompters with this code.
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
/// The two stretches of the strip log, `[start, end)`: after the low list slots, and after the
/// control block and the high list slots.
const LOG: [(u32, u32); 2] = [
    (DATA_OFFSET + LIST_SLOT, HALVES[0]),
    (HALVES[0] + DATA_OFFSET + LIST_SLOT, MEMORY_END),
];

/// Where every strip lives in device memory, and the uploads and list that draw the next frame.
///
/// Once a stream runs, DLM uploads only the strips that changed and kicks a full list of every
/// strip wherever it lives. Strip data here is a log: new strips go at the head, and live strips
/// near the tail are copied forward ahead of need so the space behind them comes free. Nothing a
/// recent list names is overwritten: writing under the decoder stalls EP 0x02.
pub struct Memory {
    /// The surface size in whole strips, which the first frame's mode block states.
    size: (u16, u16),
    addrs: std::collections::BTreeMap<(u16, u16), u32>,
    /// The strip stored at each of `addrs`, which is older than the newest one while it is pending.
    stored: std::collections::BTreeMap<(u16, u16), Vec<u8>>,
    /// Log entries oldest first: `(virtual start, length, position)`; `None` is padding.
    log: std::collections::VecDeque<(u32, u32, Option<(u16, u16)>)>,
    head: u32,
    kicks: u32,
    /// Positions whose newest strip is not in memory yet.
    pending: std::collections::BTreeSet<(u16, u16)>,
    /// Strip addresses of the most recent lists, newest last.
    history: std::collections::VecDeque<Vec<u32>>,
}

fn log_len() -> u32 {
    LOG.iter().map(|(a, b)| b - a).sum()
}

/// Physical address of a virtual log offset.
fn phys(v: u32) -> u32 {
    let first = LOG[0].1 - LOG[0].0;
    if v < first { LOG[0].0 + v } else { LOG[1].0 + (v - first) }
}

/// Strips never cross a multiple of this.
const BANK: u32 = 0x0008_0000;

/// Live strips within this many bytes of the tail are copied forward ahead of need, so the
/// space they vacate is free of every list the device may still read by the next frame.
const RESERVE: u32 = 0x0004_0000;

/// What a strip that grows while the sweep moves it has to leave, counted once every old copy has
/// come free. As long as this much comes back, the strip at the tail can always move: it is room
/// for the largest strips (a few KB) and the padding at a bank's end many times over.
const SWEEP_FLOOR: u32 = 0x0001_0000;

impl Memory {
    /// An empty memory for a surface of `width` x `height` pixels, both whole strips.
    pub fn new(width: u16, height: u16) -> Self {
        Self {
            size: (width, height),
            addrs: Default::default(),
            stored: Default::default(),
            log: Default::default(),
            head: 0,
            kicks: 0,
            pending: Default::default(),
            history: Default::default(),
        }
    }

    pub fn kicks(&self) -> u32 {
        self.kicks
    }

    /// Whether some changed strip still waits for room.
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Free bytes from the head up to the oldest entry.
    fn free(&self) -> u32 {
        match self.log.front() {
            None => log_len() - self.head.min(log_len()),
            Some(&(tail, _, _)) if tail >= self.head => tail - self.head,
            Some(_) => log_len() - self.head,
        }
    }

    /// Free bytes in all, including past the end of the log back round to the tail.
    fn total_free(&self) -> u32 {
        match self.log.front() {
            None => log_len(),
            Some(&(tail, _, _)) if tail >= self.head => tail - self.head,
            Some(&(tail, _, _)) => log_len() - self.head + tail,
        }
    }

    /// Bytes from the head before the stretch (or the log) ends.
    fn run(&self) -> u32 {
        let first = LOG[0].1 - LOG[0].0;
        let stretch = if self.head < first { first - self.head } else { log_len() - self.head };
        // DLM never lets a strip straddle a 512 KiB boundary; neither do we.
        let at = phys(self.head);
        stretch.min(BANK - at % BANK)
    }

    /// Reclaim tail entries that nothing references: not live now and not in the previous
    /// list (`protected`). Stops at the first entry still in use.
    fn reclaim(&mut self, protected: &std::collections::HashSet<u32>) {
        while let Some(&(start, _, pos)) = self.log.front() {
            let at = phys(start);
            let live = pos.is_some_and(|p| self.addrs.get(&p) == Some(&at));
            if live || (pos.is_some() && protected.contains(&at)) {
                break;
            }
            self.log.pop_front();
            if self.log.is_empty() {
                self.head = 0;
            }
        }
    }

    /// Room for `n` bytes at the head (padding past a stretch end if needed), or `None`.
    fn place(&mut self, n: u32, protected: &std::collections::HashSet<u32>) -> Option<u32> {
        self.reclaim(protected);
        if self.run() < n {
            let pad = self.run();
            if self.free() < pad {
                return None;
            }
            self.log.push_back((self.head, pad, None));
            self.head = (self.head + pad) % log_len();
            self.reclaim(protected);
        }
        if self.free() < n {
            return None;
        }
        let at = self.head;
        self.head = (self.head + n) % log_len();
        Some(at)
    }

    /// Build the frame that shows `all` (every strip, keyed by position) after `changed` were
    /// replaced. The first frame of a stream also writes and lists the control block and
    /// quantiser table; later ones list strips only, as DLM's do.
    ///
    /// Nothing the last [`PROTECT_DEPTH`] lists point at is overwritten: the device may still be
    /// decoding them. A changed strip that finds no room this frame keeps its old copy in the list
    /// and is written by a later frame ([`Memory::has_pending`]).
    pub fn frame(
        &mut self,
        changed: &[((u16, u16), Vec<u8>)],
        all: &std::collections::BTreeMap<(u16, u16), Vec<u8>>,
    ) -> Frame {
        let first = self.kicks == 0;
        let protected: std::collections::HashSet<u32> =
            self.history.iter().flatten().copied().chain(self.addrs.values().copied()).collect();
        if first {
            self.pending.extend(all.keys().copied());
        } else {
            self.pending.extend(changed.iter().map(|(k, _)| *k));
        }

        let mut records = Vec::new();
        let mut body = Vec::with_capacity(MAX_BODY);
        let mut write = |at: u32, item: &[u8], records: &mut Vec<Vec<u8>>| {
            let el = element(0x0080, at, item);
            if body.len() + el.len() > MAX_BODY {
                records.push(raw_record(std::mem::take(&mut body)));
            }
            body.extend(el);
        };

        self.reclaim(&protected);
        // Keep the tail moving: copy the live strips at the tail forward whenever room runs
        // short, so next frame their old copies (and everything dead behind them) come free.
        let need: u32 = self
            .pending
            .iter()
            .filter_map(|p| all.get(p))
            .map(|i| (i.len() as u32 + 3) & !3)
            .sum();
        let short = (need + 2 * RESERVE).saturating_sub(self.total_free());
        if !first && short > 0 {
            // Sweep just enough of the tail to make room for what is waiting (at most half the
            // free space a frame), so old copies and the dead space behind the tail come back.
            let window = short.min(self.total_free() / 2).max(RESERVE / 4);
            let mut span = 0u32;
            // Positions to move, each with the bytes between the tail and its strip. All of those
            // come free within a few frames: they are dead already or moved just before it.
            let mut near: Vec<((u16, u16), u32)> = Vec::new();
            for &(start, n, pos) in &self.log {
                if span >= window {
                    break;
                }
                if let Some(p) = pos {
                    if self.addrs.get(&p) == Some(&phys(start)) {
                        near.push((p, span));
                    }
                }
                span += n;
            }
            for (pos, behind) in near {
                let (Some(newest), Some(stored)) = (all.get(&pos), self.stored.get(&pos)) else {
                    continue;
                };
                // A pending position moves as its newest strip, which settles it too, unless that
                // has grown and would leave less than SWEEP_FLOOR: then the stored strip moves as
                // it is. A move of equal size gives back what it takes, so the sweep always goes
                // on; growing strips without this limit once filled the log for good. What comes
                // back later has to count, because the sweep's own copies keep the space free at
                // any one moment low, and a strip judged by that alone could wait forever.
                let comes_free = self.total_free() + behind + stored.len() as u32;
                let grown = newest.len() > stored.len()
                    && comes_free < newest.len() as u32 + SWEEP_FLOOR;
                let item = if grown { stored.clone() } else { newest.clone() };
                let n = (item.len() as u32 + 3) & !3;
                let Some(v) = self.place(n, &protected) else { break };
                let at = phys(v);
                write(at, &item, &mut records);
                self.addrs.insert(pos, at);
                self.log.push_back((v, n, Some(pos)));
                self.stored.insert(pos, item);
                if !grown {
                    self.pending.remove(&pos);
                }
            }
        }
        // New strips, leaving RESERVE free for the next frame's tail copies (the first frame has
        // an empty memory and must place everything).
        let todo: Vec<(u16, u16)> = self.pending.iter().copied().collect();
        for pos in todo {
            let Some(item) = all.get(&pos) else {
                self.pending.remove(&pos);
                continue;
            };
            let n = (item.len() as u32 + 3) & !3;
            if !first && self.total_free() < n + RESERVE {
                break;
            }
            let Some(v) = self.place(n, &protected) else { break };
            let at = phys(v);
            write(at, item, &mut records);
            self.addrs.insert(pos, at);
            self.stored.insert(pos, item.clone());
            self.log.push_back((v, n, Some(pos)));
            self.pending.remove(&pos);
        }
        drop(write);
        if !body.is_empty() {
            records.push(raw_record(body));
        }

        let (header, header_aux, mut list) = if first {
            let base = HALVES[0];
            let mut header = element(0x0080, base, &control_block(self.size.0, self.size.1));
            header.extend(element(0x0080, base + QUANT_OFFSET, &hex(QUANT_HEX)));
            let (header, aux) = pad16(header);
            (header, aux, vec![base, base + QUANT_OFFSET])
        } else {
            (Vec::new(), 0, Vec::new())
        };
        list.extend(all.keys().filter_map(|k| self.addrs.get(k).copied()));
        let list_addr = LIST_SLOTS[self.kicks as usize % LIST_SLOTS.len()];
        self.history.push_back(all.keys().filter_map(|k| self.addrs.get(k).copied()).collect());
        while self.history.len() > PROTECT_DEPTH {
            self.history.pop_front();
        }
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
    fn mode_block_states_the_panel_size() {
        assert_eq!(control_block(1920, 1088), hex(CONTROL_HEX));
        assert_eq!(
            control_block(1024, 608),
            hex("1a000b03040202000200000460020018020000046002001800000000")
        );
        let mut mem = Memory::new(1024, 608);
        let frame = mem.frame(&[], &Default::default());
        assert_eq!(frame.header[8..36], control_block(1024, 608)[..]);
    }

    #[test]
    fn config_kick_matches_dlm() {
        let record = config_kick_record(&[0x0, 0x1c, 0xe0, 0x1a4, 0x1d4, 0x1ec]);
        assert_eq!(record.len(), 80);
        assert_eq!(&record[16..20], &hex("1e008001")[..]);
        assert_eq!(record[10], 6);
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
        let mut mem = Memory::new(1920, 1088);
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
                all.insert(key, it.clone());
                changed.push((key, it));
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
    fn bursts_of_large_strips_never_wedge_the_memory() {
        // Desktop strips are a few hundred bytes and noise strips about 3 KB. Going back and forth
        // between them on the Prompter's 16x38 strips once filled the log until not even the strip
        // at its tail could move, and the panel kept a stale picture for good.
        let mut seed = 0x9e37_79b9u32;
        let mut strips = |least: u32, spread: u32| -> std::collections::BTreeMap<(u16, u16), Vec<u8>> {
            let mut all = std::collections::BTreeMap::new();
            for y in (0..608u16).step_by(16) {
                for x in (0..1024u16).step_by(64) {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    let len = ((least + seed % spread) & !3) as usize;
                    let mut v = vec![(seed >> 24) as u8; len];
                    v[..2].copy_from_slice(&(len as u16 - 2).to_le_bytes());
                    v[2..4].copy_from_slice(&[0x01, 0x28]);
                    v[4..6].copy_from_slice(&x.to_le_bytes());
                    v[6..8].copy_from_slice(&y.to_le_bytes());
                    all.insert((y, x), v);
                }
            }
            all
        };
        let mut desktop: Vec<_> = (0..8).map(|_| strips(100, 540)).collect();
        // Half of a scrolling desktop is flat and does not change, so old strips reach the tail.
        let flat = desktop[0].clone();
        for all in &mut desktop {
            all.extend(flat.iter().filter(|((y, _), _)| y % 32 == 0).map(|(k, v)| (*k, v.clone())));
        }
        let noise: Vec<_> = (0..8).map(|_| strips(3000, 200)).collect();
        for stop in [0usize, 27, 30, 31, 40] {
            let mut mem = Memory::new(1024, 608);
            let mut last = std::collections::BTreeMap::new();
            let mut show = |mem: &mut Memory, all: &std::collections::BTreeMap<_, Vec<u8>>| {
                let changed: Vec<_> = all
                    .iter()
                    .filter(|(k, v)| last.get(*k) != Some(*v))
                    .map(|(k, v)| (*k, v.clone()))
                    .collect();
                last = all.clone();
                mem.frame(&changed, all);
            };
            for burst in 0..4 {
                for n in 0..20 + burst + stop % 7 {
                    show(&mut mem, &desktop[n % 8]);
                }
                for n in 0..10 + stop {
                    show(&mut mem, &noise[n % 8]);
                }
            }
            show(&mut mem, &desktop[0]);
            let mut kicks = 0;
            while mem.has_pending() {
                mem.frame(&[], &desktop[0]);
                kicks += 1;
                assert!(kicks < 100, "stop {stop}: {} strips never found room", mem.pending.len());
            }
        }
    }

    #[test]
    fn a_strip_that_grows_in_a_nearly_full_memory_still_arrives() {
        // The sweep's own copies keep the free space under RESERVE here. Judged by that alone, the
        // one strip that grew was moved at its old size on every lap and never shown.
        for (width, height, len) in [(1024u16, 608u16, 4600usize), (1920, 1088, 1380)] {
            let strip = |x: u16, y: u16, len: usize| {
                let mut v = vec![0u8; len];
                v[..2].copy_from_slice(&(len as u16 - 2).to_le_bytes());
                v[2..4].copy_from_slice(&[0x01, 0x28]);
                v[4..6].copy_from_slice(&x.to_le_bytes());
                v[6..8].copy_from_slice(&y.to_le_bytes());
                v
            };
            let mut all = std::collections::BTreeMap::new();
            for y in (0..height).step_by(16) {
                for x in (0..width).step_by(64) {
                    all.insert((y, x), strip(x, y, len));
                }
            }
            let mut mem = Memory::new(width, height);
            mem.frame(&[], &all);
            let at = (height - 16, width - 64);
            let grown = strip(at.1, at.0, len + 4);
            all.insert(at, grown.clone());
            mem.frame(&[(at, grown)], &all);
            let mut kicks = 0;
            while mem.has_pending() {
                mem.frame(&[], &all);
                kicks += 1;
                assert!(kicks < 150, "{width}x{height}: the grown strip never arrived");
            }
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
