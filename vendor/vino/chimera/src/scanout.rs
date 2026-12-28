// SPDX-License-Identifier: GPL-2.0-or-later

//! What to send for one presented frame, following the driver's `drm_sink/scanout.rs`.
//!
//! DLM does not stream whole frames. It hashes the surface a strip at a time, sends only the
//! macro-tiles whose content moved, and sends absolutely nothing while the desktop is still --
//! measured at 100.86 MB/s under load and exactly 0 bytes idle. The rig used to send a complete
//! 3600-strip keyframe for every frame the compositor produced, which is both orders of magnitude
//! more bytes and a different wire shape from the one the dock was designed around.
//!
//! Two pieces of state per head reproduce it:
//!
//! * **content hashes** -- one per strip, so a frame's changed strips are known without the
//!   compositor telling us. libevdi does report damage rectangles, but they describe what the
//!   client redrew, not what ended up different.
//! * **a retransmit debt** -- the dock rotates `dock_buffers` buffers, and one presentation
//!   reaches exactly one of them. A changed strip is therefore charged
//!   the dock's `damage_frames` transmissions and stays selected until it has paid them, which is
//!   what stops a strip from ghosting between an old and a new copy on alternate refreshes.
//!
//! Hashes and debt are published only once the frame has actually reached the dock ([`presented`]),
//! so a transport failure leaves the previous dock-visible state intact and the next frame repairs
//! it.
//!
//! [`presented`]: HeadScanout::presented

use crate::kvino;

/// What one presented frame should put on the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Send every strip, `dock_buffers` times, so all of the dock's buffers hold this image.
    Keyframe,
    /// Send the strips these half-open `(x0, y0, x1, y1)` clips select, once.
    Damage(Vec<(usize, usize, usize, usize)>),
    /// Send nothing: no strip's content moved and no strip still owes a retransmission.
    Idle,
}

/// Cap on the number of damage rectangles handed to the codec. Change too scattered to describe
/// exactly within it is sent as a coarser superset (local LinkLite patch).
const MAX_RECTS: usize = 128;

/// One frame's worth of EP08 records, and how many times to present it.
pub struct Frame {
    pub records: Vec<Vec<u8>>,
    pub presentations: u32,
}

/// Per-head content shadow and retransmit ledger.
pub struct HeadScanout {
    /// The dock being fed: it states the strip size and how a change is spread over its buffers.
    dock: kvino::DockProfile,
    w_pad: usize,
    h_pad: usize,
    hashes: Vec<u64>,
    debt: Vec<u8>,
    keyframe_owed: bool,
    /// Hashes computed by [`HeadScanout::plan`], published by [`HeadScanout::presented`].
    pending: Vec<u64>,
    /// The last encoded body of each strip, and the content hash it was encoded from.
    ///
    /// `damage_repeats` transmissions of one change are the same bytes three times over; encoding
    /// them once is what keeps a delta's cost proportional to what actually moved. A body is only
    /// served when its recorded hash still matches the strip's current content -- a body paired
    /// with newer pixels would paint stale content the dock then keeps, with nothing scheduled to
    /// repair it.
    bodies: Vec<Option<Vec<u8>>>,
    body_hashes: Vec<u64>,
    /// Strips that changed since the last [`HeadScanout::settle`]. Local LinkLite patch:
    /// once the surface goes still they are sent to every dock buffer again, so a transmission the
    /// dock missed or put in the wrong buffer while things were moving cannot leave a stale box.
    touched: Vec<bool>,
    /// Whether the last plan was the coarse superset for change too scattered for [`MAX_RECTS`].
    /// Local LinkLite patch, for performance counters.
    last_plan_coarse: bool,
}

impl HeadScanout {
    pub fn new(dock: kvino::DockProfile) -> Self {
        Self {
            dock,
            w_pad: 0,
            h_pad: 0,
            hashes: Vec::new(),
            debt: Vec::new(),
            keyframe_owed: true,
            pending: Vec::new(),
            bodies: Vec::new(),
            body_hashes: Vec::new(),
            touched: Vec::new(),
            last_plan_coarse: false,
        }
    }

    /// Require a full keyframe for the next frame.
    ///
    /// The dock's framebuffer is undefined until one arrives, so every mode-set owes this; so does
    /// anything else that leaves what the dock holds unknown.
    pub fn owe_keyframe(&mut self) {
        self.keyframe_owed = true;
    }

    /// Whether the last [`HeadScanout::plan_dirty`] fell back to a coarse superset because the
    /// change was too scattered for [`MAX_RECTS`] exact rectangles. Local LinkLite patch.
    pub fn last_plan_coarse(&self) -> bool {
        self.last_plan_coarse
    }

    /// Whether some strip still owes a transmission.
    ///
    /// A delta pays one of its the dock's `damage_frames` transmissions per presented frame, so a
    /// desktop that goes still immediately after a change would strand the rest and leave the
    /// dock's other buffers holding stale pixels -- which it shows as ghosting the moment it
    /// rotates. The caller must re-present the last surface while this holds, even though the
    /// compositor has produced nothing new.
    pub fn owes_retransmission(&self) -> bool {
        self.keyframe_owed || self.debt.iter().any(|&d| d > 0)
    }

    /// Owe every strip touched since the last settle a fresh round of transmissions to all of the
    /// dock's buffers. Returns whether anything was owed. Call once the surface has gone still.
    pub fn settle(&mut self) -> bool {
        let mut owed = false;
        for (touched, debt) in self.touched.iter_mut().zip(self.debt.iter_mut()) {
            if core::mem::take(touched) {
                *debt = (*debt).max(self.dock.damage_frames());
                owed = true;
            }
        }
        owed
    }

    /// Decide what to send for `rgb`, a padded surface of `w_pad` x `h_pad` packed RGB888.
    pub fn plan(&mut self, w_pad: usize, h_pad: usize, rgb: &[u8]) -> Plan {
        self.plan_dirty(w_pad, h_pad, rgb, None)
    }

    /// [`HeadScanout::plan`] where only strips meeting `dirty` (half-open `(x0, y0, x1, y1)`
    /// pixel rectangles) can have changed since the last planned surface; `None` means anything
    /// may have. Only those strips are hashed. Local LinkLite patch: the macOS capture
    /// reports exactly what changed, and hashing a whole 4K surface for a ticking clock was the
    /// largest steady CPU cost.
    pub fn plan_dirty(
        &mut self,
        w_pad: usize,
        h_pad: usize,
        rgb: &[u8],
        dirty: Option<&[(usize, usize, usize, usize)]>,
    ) -> Plan {
        self.plan_dirty_mirrored(w_pad, h_pad, rgb, dirty, false)
    }

    /// [`HeadScanout::plan_dirty`] with optional horizontal mirroring: when `mirror` is true,
    /// `rgb` is the unmirrored surface while `dirty` and the returned plan are in mirrored
    /// coordinates. Strip `(tx, ty)` hashes the unmirrored source strip `(tiles_x - 1 - tx, ty)`,
    /// avoiding a full-surface mirror copy.
    pub(crate) fn plan_dirty_mirrored(
        &mut self,
        w_pad: usize,
        h_pad: usize,
        rgb: &[u8],
        dirty: Option<&[(usize, usize, usize, usize)]>,
        mirror: bool,
    ) -> Plan {
        let (strip_w, strip_h) = self.dock.strip_dims();
        let tiles_x = w_pad / strip_w;
        let tiles_y = h_pad / strip_h;
        let expected = tiles_x * tiles_y;

        // A surface of a different size says nothing about the one the dock is holding.
        if self.w_pad != w_pad || self.h_pad != h_pad || self.hashes.len() != expected {
            self.w_pad = w_pad;
            self.h_pad = h_pad;
            self.hashes = vec![0; expected];
            self.debt = vec![0; expected];
            self.bodies = vec![None; expected];
            self.body_hashes = vec![0; expected];
            self.touched = vec![false; expected];
            self.keyframe_owed = true;
        }

        self.pending = match dirty {
            Some(rects) if !self.keyframe_owed => {
                strip_hashes_within(rgb, w_pad, h_pad, strip_w, strip_h, &self.hashes, rects, mirror)
            }
            _ => strip_hashes(rgb, w_pad, h_pad, strip_w, strip_h, mirror),
        };
        if self.keyframe_owed {
            return Plan::Keyframe;
        }

        // Charge every strip whose content moved, then select every strip that still owes a
        // transmission -- including ones that changed on an earlier frame and have not yet reached
        // every dock buffer.
        for (i, &hash) in self.pending.iter().enumerate() {
            if self.hashes[i] != hash {
                self.debt[i] = self.dock.damage_frames();
                self.touched[i] = true;
            }
        }
        // Change too scattered to list exactly (App Exposé, a desktop swipe) is sent as a coarse
        // superset once, like any delta, rather than as a keyframe presented to every dock buffer
        // back to back: the retransmit debt still carries each changed strip to every buffer, and a
        // superset only resends strips the dock already holds (local LinkLite patch).
        let exact = owed_rects(&self.debt, tiles_x, tiles_y, strip_w, strip_h);
        self.last_plan_coarse = exact.is_none();
        let rects =
            exact.unwrap_or_else(|| coarse_owed_rects(&self.debt, tiles_x, tiles_y, strip_w, strip_h));
        if rects.is_empty() { Plan::Idle } else { Plan::Damage(rects) }
    }

    /// Firefly addresses individual strips, so consume the exact change mask even
    /// when the rectangle list would overflow. The session retains the latest
    /// encoded item until it reaches device memory, including across repaints.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn firefly_items(&self, plan: &Plan, rgb: &[u8], motion: bool) -> Result<Vec<Vec<u8>>, crate::kshim::Error> {
        let (_, indexed) = self.firefly_indexed_items(plan, rgb, motion, false)?;
        Ok(indexed.into_iter().map(|(_, item)| item).collect())
    }

    /// [`HeadScanout::firefly_items`] with optional inline horizontal mirroring of `rgb`,
    /// returning `(strip_slot, encoded_item)` pairs in row-major slot order plus the total
    /// strip count so the session can index its strip table directly without a BTreeMap.
    pub(crate) fn firefly_indexed_items(
        &self,
        plan: &Plan,
        rgb: &[u8],
        motion: bool,
        mirror: bool,
    ) -> Result<(usize, Vec<(usize, Vec<u8>)>), crate::kshim::Error> {
        let (w, h) = self.dock.strip_dims();
        let cols = self.w_pad / w;
        let total = self.pending.len();
        let mut work: Vec<_> = self.pending.iter().enumerate()
            .filter(|&(i, hash)| *plan == Plan::Keyframe || *hash != self.hashes[i])
            .map(|(i, _)| (i, None)).collect();
        // Scale worker count to actual strip work: each fused NEON strip takes only ~1-4 us,
        // so waking 19 threads for 100-500 strips spends more CPU in pthread wakeup/mutex
        // contention than in encoding.
        let threads = (work.len() / 192).clamp(1, crate::pool::threads().min(12));
        par_for_each_mut(&mut work, threads, |_, (i, slot)| {
            let (x, y) = (*i % cols * w, *i / cols * h);
            *slot = Some(kvino::encode_firefly_strip(self.dock, self.w_pad, rgb, x, y, mirror, motion));
        });
        let items: Result<Vec<(usize, Vec<u8>)>, crate::kshim::Error> = work
            .into_iter()
            .map(|(i, item)| Ok((i, item.expect("strip encoded")?)))
            .collect();
        Ok((total, items?))
    }

    /// Encode the strips `plan` selects into EP08 records, reusing bodies that are still current.
    ///
    /// `rgb` must be the surface [`HeadScanout::plan`] was called with. Returns `None` when the
    /// plan selects no strip, in which case nothing at all goes on the wire.
    pub fn encode(
        &mut self,
        plan: &Plan,
        rgb: &[u8],
        head: u8,
    ) -> Result<Option<Frame>, crate::kshim::Error> {
        let (strip_w, strip_h) = self.dock.strip_dims();
        let tiles_x = self.w_pad / strip_w;
        let (coords, presentations) = match plan {
            Plan::Idle => return Ok(None),
            Plan::Damage(clips) => (
                kvino::strip_coords(self.dock, self.w_pad, self.h_pad, Some(clips))?,
                // Consecutive copies land in the same dock buffer on most hardware, so a delta is
                // presented as few times as the dock needs and its repeats are spread across
                // later frames by the retransmit debt.
                self.dock.delta_presentations(),
            ),
            // A keyframe must reach EVERY dock buffer: one presentation updates only one of them,
            // and the ledger is cleared on the strength of this frame, so a keyframe that comes up
            // short leaves stale pixels nothing will ever repair.
            Plan::Keyframe => (
                kvino::strip_coords(self.dock, self.w_pad, self.h_pad, None)?,
                self.dock.keyframe_presentations(),
            ),
        };
        if coords.is_empty() {
            return Ok(None);
        }

        // Strips without a current cached body are encoded across cores: each strip's body
        // depends only on its own pixels, and a 4K keyframe is 8100 of them.
        let mut fresh: Vec<(usize, usize, usize, Option<Result<Vec<u8>, crate::kshim::Error>>)> =
            Vec::new();
        for &(sx, sy) in &coords {
            let index = (sy / strip_h) * tiles_x + (sx / strip_w);
            let current = self.pending[index];
            if self.bodies[index].is_none() || self.body_hashes[index] != current {
                fresh.push((index, sx, sy, None));
            }
        }
        let (dock, w_pad) = (self.dock, self.w_pad);
        par_for_each_mut(&mut fresh, crate::pool::threads(), |_, (_, sx, sy, body)| {
            *body = Some(kvino::encode_strip(dock, w_pad, rgb, *sx, *sy));
        });
        for (index, _, _, body) in fresh {
            self.bodies[index] = Some(body.expect("every fresh strip was encoded")?);
            self.body_hashes[index] = self.pending[index];
        }

        let mut strips: Vec<&[u8]> = Vec::with_capacity(coords.len());
        for &(sx, sy) in &coords {
            let index = (sy / strip_h) * tiles_x + (sx / strip_w);
            strips.push(self.bodies[index].as_deref().expect("body cached above"));
        }
        Ok(Some(Frame {
            records: kvino::frame_records(self.dock, &strips, head)?,
            presentations,
        }))
    }

    /// Record that `plan`'s frame reached the dock.
    ///
    /// A keyframe rewrites the whole surface in every buffer, so it clears the ledger outright.
    /// A delta pays one transmission for every strip that still owed one.
    pub fn presented(&mut self, plan: &Plan) {
        match plan {
            Plan::Idle => return,
            Plan::Keyframe => {
                self.debt.iter_mut().for_each(|d| *d = 0);
                self.keyframe_owed = false;
            }
            Plan::Damage(_) => {
                for d in self.debt.iter_mut() {
                    *d = d.saturating_sub(1);
                }
            }
        }
        self.hashes = core::mem::take(&mut self.pending);
    }
}

/// Hash each strip of a packed RGB888 surface.
///
/// Only change detection rests on this, so it is a cheap multiply-xor ([`StripHasher`]) with a
/// position-dependent seed; the driver uses xxh64 for the same purpose. What matters is that two
/// different strips of pixels are overwhelmingly unlikely to agree, and that a strip's own hash is
/// stable across frames.
/// Hash one full strip row (`ty`) in row-major order so `rgb` streams sequentially through
/// L1/L2 cache instead of striding across `strip_h` scanlines per strip.
fn hash_band_row_major(
    rgb: &[u8],
    w_pad: usize,
    strip_w: usize,
    strip_h: usize,
    tiles_x: usize,
    ty: usize,
    mirror: bool,
    out: &mut [u64],
) {
    let row = w_pad * 3;
    let span = strip_w * 3;
    let base_y = ty * strip_h;
    const STACK_TILES: usize = 64;
    let init = |src_tx: usize| {
        let seed_tx = if mirror { tiles_x - 1 - src_tx } else { src_tx };
        StripHasher::new(
            StripHasher::PRIME ^ (seed_tx as u64).rotate_left(17) ^ (ty as u64).rotate_left(43),
        )
    };
    let mut stack = [StripHasher::new(0); STACK_TILES];
    let mut heap = Vec::new();
    let hashers: &mut [StripHasher] = if tiles_x <= STACK_TILES {
        for (src_tx, h) in stack[..tiles_x].iter_mut().enumerate() {
            *h = init(src_tx);
        }
        &mut stack[..tiles_x]
    } else {
        heap.extend((0..tiles_x).map(init));
        &mut heap
    };
    for dy in 0..strip_h {
        let row_bytes = &rgb[(base_y + dy) * row..(base_y + dy) * row + tiles_x * span];
        if span == 192 {
            for (h, chunk) in hashers.iter_mut().zip(row_bytes.chunks_exact(192)) {
                h.line_192(chunk.try_into().unwrap());
            }
        } else {
            for (h, chunk) in hashers.iter_mut().zip(row_bytes.chunks_exact(span)) {
                h.line(chunk);
            }
        }
    }
    for (src_tx, h) in hashers.iter().enumerate() {
        let dst_tx = if mirror { tiles_x - 1 - src_tx } else { src_tx };
        out[dst_tx] = h.finish();
    }
}

fn strip_hashes(
    rgb: &[u8],
    w_pad: usize,
    h_pad: usize,
    strip_w: usize,
    strip_h: usize,
    mirror: bool,
) -> Vec<u64> {
    let tiles_x = w_pad / strip_w;
    let tiles_y = h_pad / strip_h;
    let mut hashes = vec![0u64; tiles_x * tiles_y];
    // Hardware CRC32 in row-major order hashes a 1080p surface in ~0.2 ms on one core;
    // fan out across strip rows only on larger (e.g. 4K) surfaces.
    let threads = hash_threads(hashes.len());
    if threads == 1 {
        for (ty, row_out) in hashes.chunks_exact_mut(tiles_x).enumerate() {
            hash_band_row_major(rgb, w_pad, strip_w, strip_h, tiles_x, ty, mirror, row_out);
        }
    } else {
        let mut bands: Vec<(usize, &mut [u64])> = hashes.chunks_exact_mut(tiles_x).enumerate().collect();
        crate::pool::for_each_mut(&mut bands, threads, |_, (ty, row_out)| {
            hash_band_row_major(rgb, w_pad, strip_w, strip_h, tiles_x, *ty, mirror, row_out);
        });
    }
    hashes
}

/// `previous` with only the strips meeting `rects` re-hashed.
#[allow(clippy::too_many_arguments)]
fn strip_hashes_within(
    rgb: &[u8],
    w_pad: usize,
    h_pad: usize,
    strip_w: usize,
    strip_h: usize,
    previous: &[u64],
    rects: &[(usize, usize, usize, usize)],
    mirror: bool,
) -> Vec<u64> {
    let tiles_x = w_pad / strip_w;
    let tiles_y = h_pad / strip_h;
    // Fast path: a single full-surface rect (scrolling, full-window SCK damage) hashes every
    // strip row-major with zero selection bitmap overhead.
    if rects.len() == 1 && rects[0].0 == 0 && rects[0].1 == 0 && rects[0].2 >= w_pad && rects[0].3 >= h_pad {
        return strip_hashes(rgb, w_pad, h_pad, strip_w, strip_h, mirror);
    }
    let mut selected = vec![false; tiles_x * tiles_y];
    let mut count = 0usize;
    for &(x0, y0, x1, y1) in rects {
        let (x1, y1) = (x1.min(w_pad), y1.min(h_pad));
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        for ty in y0 / strip_h..y1.div_ceil(strip_h) {
            for tx in x0 / strip_w..x1.div_ceil(strip_w) {
                let idx = ty * tiles_x + tx;
                if !selected[idx] {
                    selected[idx] = true;
                    count += 1;
                }
            }
        }
    }
    let mut hashes = previous.to_vec();
    let threads = hash_threads(count);
    if threads == 1 {
        for (ty, (sel_row, out_row)) in selected
            .chunks_exact(tiles_x)
            .zip(hashes.chunks_exact_mut(tiles_x))
            .enumerate()
        {
            let row_sel = sel_row.iter().filter(|&&s| s).count();
            if row_sel == 0 {
                continue;
            }
            if row_sel == tiles_x {
                hash_band_row_major(rgb, w_pad, strip_w, strip_h, tiles_x, ty, mirror, out_row);
            } else {
                for (tx, &sel) in sel_row.iter().enumerate() {
                    if sel {
                        let src_tx = if mirror { tiles_x - 1 - tx } else { tx };
                        out_row[tx] = strip_hash(rgb, w_pad, strip_w, strip_h, src_tx, ty, tx);
                    }
                }
            }
        }
        return hashes;
    }
    let mut work: Vec<(usize, u64)> = Vec::with_capacity(count);
    for (i, &sel) in selected.iter().enumerate() {
        if sel {
            work.push((i, 0));
        }
    }
    par_for_each_mut(&mut work, threads, |_, (i, out)| {
        let (tx, ty) = (*i % tiles_x, *i / tiles_x);
        let src_tx = if mirror { tiles_x - 1 - tx } else { tx };
        *out = strip_hash(rgb, w_pad, strip_w, strip_h, src_tx, ty, tx);
    });
    for (i, hash) in work {
        hashes[i] = hash;
    }
    hashes
}

#[inline]
fn hash_threads(strips: usize) -> usize {
    #[cfg(all(target_arch = "aarch64", target_feature = "crc"))]
    const STRIPS_PER_THREAD: usize = 1024;
    #[cfg(not(all(target_arch = "aarch64", target_feature = "crc")))]
    const STRIPS_PER_THREAD: usize = 512;
    (strips / STRIPS_PER_THREAD).clamp(1, crate::pool::STREAMING_THREADS)
}

#[inline]
fn strip_hash(
    rgb: &[u8],
    w_pad: usize,
    strip_w: usize,
    strip_h: usize,
    src_tx: usize,
    ty: usize,
    seed_tx: usize,
) -> u64 {
    let row = w_pad * 3;
    let span = strip_w * 3;
    let mut h = StripHasher::new(
        StripHasher::PRIME ^ (seed_tx as u64).rotate_left(17) ^ (ty as u64).rotate_left(43),
    );
    let base_y = ty * strip_h;
    let x_off = src_tx * span;
    for dy in 0..strip_h {
        let start = (base_y + dy) * row + x_off;
        h.line(&rgb[start..start + span]);
    }
    h.finish()
}

/// Change-detection hash of a strip, fed one pixel line at a time. Local LinkLite patch.
///
/// On aarch64 with hardware CRC32 (Apple Silicon), four independent `__crc32cd` lanes process
/// 32 bytes per step in parallel with zero inter-lane dependency, then fold into 64 bits.
/// Elsewhere, eight independent multiply-xor lanes take 64 bytes per step. A hash is only ever
/// compared with another from this same hasher, seed and line split.
#[cfg(all(target_arch = "aarch64", target_feature = "crc"))]
#[derive(Clone, Copy)]
pub struct StripHasher {
    lanes: [u32; 4],
}

#[cfg(all(target_arch = "aarch64", target_feature = "crc"))]
impl StripHasher {
    pub const PRIME: u64 = 0x9e37_79b1_85eb_ca87;

    #[inline(always)]
    pub fn new(seed: u64) -> Self {
        let s1 = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let s2 = seed.wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
        Self {
            lanes: [seed as u32, (seed >> 32) as u32, s1 as u32, (s2 >> 32) as u32],
        }
    }

    #[inline(always)]
    pub fn line_192(&mut self, line: &[u8; 192]) {
        use core::arch::aarch64::__crc32cd;
        let (mut l0, mut l1, mut l2, mut l3) =
            (self.lanes[0], self.lanes[1], self.lanes[2], self.lanes[3]);
        let p = line.as_ptr();
        // SAFETY: `crc` target feature is verified by `cfg`, and `line` is 192 = 6 * 32 bytes.
        unsafe {
            for step in 0..6 {
                let q = p.add(step * 32);
                l0 = __crc32cd(l0, q.cast::<u64>().read_unaligned());
                l1 = __crc32cd(l1, q.add(8).cast::<u64>().read_unaligned());
                l2 = __crc32cd(l2, q.add(16).cast::<u64>().read_unaligned());
                l3 = __crc32cd(l3, q.add(24).cast::<u64>().read_unaligned());
            }
        }
        self.lanes = [l0, l1, l2, l3];
    }

    #[inline(always)]
    pub fn line(&mut self, line: &[u8]) {
        use core::arch::aarch64::{__crc32cb, __crc32cd, __crc32ch, __crc32cw};
        let (mut l0, mut l1, mut l2, mut l3) =
            (self.lanes[0], self.lanes[1], self.lanes[2], self.lanes[3]);
        let mut p = line.as_ptr();
        let mut rem = line.len();
        // SAFETY: `crc` target feature is verified by `cfg`, and every load is within `rem`.
        unsafe {
            while rem >= 32 {
                l0 = __crc32cd(l0, p.cast::<u64>().read_unaligned());
                l1 = __crc32cd(l1, p.add(8).cast::<u64>().read_unaligned());
                l2 = __crc32cd(l2, p.add(16).cast::<u64>().read_unaligned());
                l3 = __crc32cd(l3, p.add(24).cast::<u64>().read_unaligned());
                p = p.add(32);
                rem -= 32;
            }
            if rem >= 8 {
                l0 = __crc32cd(l0, p.cast::<u64>().read_unaligned());
                p = p.add(8);
                rem -= 8;
            }
            if rem >= 8 {
                l1 = __crc32cd(l1, p.cast::<u64>().read_unaligned());
                p = p.add(8);
                rem -= 8;
            }
            if rem >= 8 {
                l2 = __crc32cd(l2, p.cast::<u64>().read_unaligned());
                p = p.add(8);
                rem -= 8;
            }
            if rem >= 4 {
                l3 = __crc32cw(l3, p.cast::<u32>().read_unaligned());
                p = p.add(4);
                rem -= 4;
            }
            if rem >= 2 {
                l3 = __crc32ch(l3, p.cast::<u16>().read_unaligned());
                p = p.add(2);
                rem -= 2;
            }
            if rem >= 1 {
                l3 = __crc32cb(l3, *p);
            }
        }
        self.lanes = [l0, l1, l2, l3];
    }

    #[inline(always)]
    pub fn finish(&self) -> u64 {
        let lo = u64::from(self.lanes[0]) | (u64::from(self.lanes[1]) << 32);
        let hi = u64::from(self.lanes[2]) | (u64::from(self.lanes[3]) << 32);
        let mut h = (lo ^ hi.rotate_left(17)).wrapping_mul(Self::PRIME);
        h ^= h >> 33;
        h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
        h ^ (h >> 33)
    }
}

#[cfg(not(all(target_arch = "aarch64", target_feature = "crc")))]
#[derive(Clone, Copy)]
pub struct StripHasher {
    lanes: [u64; 8],
}

#[cfg(not(all(target_arch = "aarch64", target_feature = "crc")))]
impl StripHasher {
    pub const PRIME: u64 = 0x9e37_79b1_85eb_ca87;

    pub fn new(seed: u64) -> Self {
        // Distinct lane seeds, so equal data in different lanes hashes differently.
        Self { lanes: core::array::from_fn(|i| seed ^ (i as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f)) }
    }

    fn mix(h: u64, word: u64) -> u64 {
        (h ^ word).wrapping_mul(Self::PRIME).rotate_left(31)
    }

    #[inline(always)]
    pub fn line_192(&mut self, line: &[u8; 192]) {
        self.line(line);
    }

    pub fn line(&mut self, line: &[u8]) {
        let word = |bytes: &[u8]| u64::from_le_bytes(bytes.try_into().unwrap_or([0; 8]));
        let mut steps = line.chunks_exact(64);
        for step in &mut steps {
            for (lane, bytes) in self.lanes.iter_mut().zip(step.chunks_exact(8)) {
                *lane = Self::mix(*lane, word(bytes));
            }
        }
        // At most seven whole words remain, one per lane, then at most seven bytes.
        let mut words = steps.remainder().chunks_exact(8);
        for (lane, bytes) in self.lanes.iter_mut().zip(&mut words) {
            *lane = Self::mix(*lane, word(bytes));
        }
        for &byte in words.remainder() {
            self.lanes[0] = (self.lanes[0] ^ u64::from(byte)).wrapping_mul(Self::PRIME);
        }
    }

    pub fn finish(&self) -> u64 {
        self.lanes[1..].iter().fold(self.lanes[0], |h, &lane| Self::mix(h, lane))
    }
}

/// Below this many items a pass runs on the calling thread: waking workers costs more than a
/// small damage region takes to encode.
const PARALLEL_MIN_ITEMS: usize = 64;

/// Run `f(index, item)` over `items` on at most `threads` threads of the shared worker pool.
/// Local LinkLite patch; see vendor/vino/UPSTREAM.md.
fn par_for_each_mut<T: Send>(items: &mut [T], threads: usize, f: impl Fn(usize, &mut T) + Sync) {
    if items.len() < PARALLEL_MIN_ITEMS {
        items.iter_mut().enumerate().for_each(|(i, item)| f(i, item));
        return;
    }
    crate::pool::for_each_mut(items, threads, f);
}

/// Turn the strips that still owe a transmission into tile-aligned damage rectangles.
///
/// Runs of owing strips within one band become one rectangle, and a rectangle directly above an
/// identical span is grown downwards rather than added -- the same merge the driver does, because
/// each rectangle costs the codec an overlap test per strip. `None` means the change is too
/// scattered to describe within [`MAX_RECTS`]; see [`coarse_owed_rects`].
fn owed_rects(
    debt: &[u8],
    tiles_x: usize,
    tiles_y: usize,
    strip_w: usize,
    strip_h: usize,
) -> Option<Vec<(usize, usize, usize, usize)>> {
    let mut rects: Vec<(usize, usize, usize, usize)> = Vec::new();
    for ty in 0..tiles_y {
        let mut tx = 0usize;
        while tx < tiles_x {
            if debt[ty * tiles_x + tx] == 0 {
                tx += 1;
                continue;
            }
            let run_start = tx;
            while tx < tiles_x && debt[ty * tiles_x + tx] > 0 {
                tx += 1;
            }
            let (x0, x1) = (run_start * strip_w, tx * strip_w);
            let y0 = ty * strip_h;
            let y1 = y0 + strip_h;
            match rects
                .iter_mut()
                .rev()
                .find(|prior| prior.0 == x0 && prior.2 == x1 && prior.3 == y0)
            {
                Some(prior) => prior.3 = y1,
                None => {
                    if rects.len() == MAX_RECTS {
                        return None;
                    }
                    rects.push((x0, y0, x1, y1));
                }
            }
        }
    }
    Some(rects)
}

/// At most [`MAX_RECTS`] rectangles covering every owing strip: owing strips are grouped into
/// bands of whole strip rows, and each band becomes one rectangle spanning its owing columns.
fn coarse_owed_rects(
    debt: &[u8],
    tiles_x: usize,
    tiles_y: usize,
    strip_w: usize,
    strip_h: usize,
) -> Vec<(usize, usize, usize, usize)> {
    let band = tiles_y.div_ceil(MAX_RECTS).max(1);
    let mut rects = Vec::with_capacity(tiles_y.div_ceil(band));
    for ty0 in (0..tiles_y).step_by(band) {
        let ty1 = (ty0 + band).min(tiles_y);
        let mut span: Option<(usize, usize)> = None;
        for ty in ty0..ty1 {
            let row = &debt[ty * tiles_x..(ty + 1) * tiles_x];
            if let (Some(first), Some(last)) = (row.iter().position(|&d| d > 0), row.iter().rposition(|&d| d > 0)) {
                span = Some(span.map_or((first, last), |(a, b)| (a.min(first), b.max(last))));
            }
        }
        if let Some((first, last)) = span {
            rects.push((first * strip_w, ty0 * strip_h, (last + 1) * strip_w, ty1 * strip_h));
        }
    }
    rects
}

#[cfg(test)]
mod tests {
    #[test]
    fn firefly_motion_preserves_flat_colours_and_bounds_noise() {
        let dock = crate::kvino::DockProfile::named("firefly").unwrap();
        let mut head = super::HeadScanout::new(dock);
        let mut rgb = vec![123u8; 64 * 16 * 3];
        let plan = head.plan(64, 16, &rgb);
        assert_eq!(head.firefly_items(&plan, &rgb, false).unwrap(),
                   head.firefly_items(&plan, &rgb, true).unwrap());
        let mut seed = 123u32;
        for pixel in &mut rgb {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *pixel = (seed >> 24) as u8;
        }
        let plan = head.plan(64, 16, &rgb);
        for motion in [false, true] {
            let item = head.firefly_items(&plan, &rgb, motion).unwrap().remove(0);
            assert!(item.len() <= 1280);
            assert_eq!(item.len() % 4, 0);
            assert_eq!(crate::firefly::strip_position(&item), Some((0, 0)));
        }
    }

    #[test]
    fn direct_firefly_items_match_ella_even_for_scattered_motion() {
        let dock = crate::kvino::DockProfile::named("firefly").unwrap();
        let mut head = super::HeadScanout::new(dock);
        let (w,h) = (1920, 256);
        let mut rgb = vec![0; w*h*3];
        for pass in 0..3 {
            if pass == 1 {
                for i in (0..480).filter(|i| (i + i/30) % 2 == 0) {
                    let at = ((i / 30)*16*w + i%30*64)*3;
                    rgb[at..at+120].fill(255);
                }
            }
            let plan = head.plan(w,h,&rgb);
            let mut items = head.firefly_items(&plan, &rgb, false).unwrap();
            assert_eq!(items.len(), [480,240,0][pass]);
            if pass < 2 {
                let legacy = head.encode(&plan, &rgb, 0).unwrap().unwrap();
                let mut expected = crate::firefly::items_from_ella(&legacy.records);
                expected.retain(|item| {
                    let (y,x) = crate::firefly::strip_position(item).unwrap();
                    pass == 0 || (y/16+x/64)%2 == 0
                });
                expected.sort();
                items.sort();
                assert_eq!(items, expected);
            }
            head.presented(&plan);
        }
    }

    use super::*;

    fn surface(w: usize, h: usize, fill: u8) -> Vec<u8> {
        vec![fill; w * h * 3]
    }

    /// A 64x16-strip, double-buffered dock, which is what these surfaces are sized for.
    fn ridge() -> kvino::DockProfile {
        kvino::DockProfile::for_family(kvino::Family::Ridge).expect("Ridge")
    }

    #[test]
    fn first_frame_is_a_keyframe_and_clears_the_ledger() {
        let mut head = HeadScanout::new(ridge());
        let rgb = surface(128, 32, 0x20);
        assert_eq!(head.plan(128, 32, &rgb), Plan::Keyframe);
        head.presented(&Plan::Keyframe);
        // Same pixels again: nothing owed, nothing sent.
        assert_eq!(head.plan(128, 32, &rgb), Plan::Idle);
    }

    #[test]
    fn a_changed_strip_is_resent_until_every_dock_buffer_has_it() {
        let mut head = HeadScanout::new(ridge());
        let mut rgb = surface(128, 32, 0x20);
        head.plan(128, 32, &rgb);
        head.presented(&Plan::Keyframe);

        // Repaint the top-left strip only.
        for y in 0..16 {
            let row = y * 128 * 3;
            rgb[row..row + 64 * 3].fill(0xf0);
        }
        let plan = head.plan(128, 32, &rgb);
        assert_eq!(plan, Plan::Damage(vec![(0, 0, 64, 16)]));
        head.presented(&plan);

        // Still owed on the following frames, with the surface now unchanged.
        for _ in 1..ridge().damage_frames() {
            let plan = head.plan(128, 32, &rgb);
            assert_eq!(plan, Plan::Damage(vec![(0, 0, 64, 16)]));
            head.presented(&plan);
        }
        assert_eq!(head.plan(128, 32, &rgb), Plan::Idle);
    }

    /// Local LinkLite patch: change too scattered for MAX_RECTS exact rectangles (App
    /// Exposé, a desktop swipe) is planned as one coarse delta covering every changed strip, not a
    /// keyframe presented to every buffer at once, and it still reaches every dock buffer.
    #[test]
    fn scattered_change_is_a_coarse_delta_that_reaches_every_buffer() {
        let (w, h) = (64 * 20, 16 * 140);
        let mut head = HeadScanout::new(ridge());
        let mut rgb = surface(w, h, 0x20);
        head.plan(w, h, &rgb);
        head.presented(&Plan::Keyframe);

        // Every other strip of every strip row: 1400 separate runs, far beyond MAX_RECTS.
        for ty in 0..140 {
            for tx in (ty % 2..20).step_by(2) {
                for y in ty * 16..ty * 16 + 16 {
                    let row = (y * w + tx * 64) * 3;
                    rgb[row..row + 64 * 3].fill(0xf0);
                }
            }
        }
        let plan = head.plan(w, h, &rgb);
        let Plan::Damage(rects) = &plan else { panic!("expected a coarse delta, got {plan:?}") };
        assert!(rects.len() <= MAX_RECTS);
        for ty in 0..140 {
            for tx in (ty % 2..20).step_by(2) {
                let (x, y) = (tx * 64, ty * 16);
                assert!(rects.iter().any(|r| r.0 <= x && x < r.2 && r.1 <= y && y < r.3), "strip {tx},{ty} not covered");
            }
        }
        head.presented(&plan);
        // The remaining copies follow on later frames until every buffer holds the change.
        for _ in 1..ridge().damage_frames() {
            let plan = head.plan(w, h, &rgb);
            assert!(matches!(plan, Plan::Damage(_)));
            head.presented(&plan);
        }
        assert_eq!(head.plan(w, h, &rgb), Plan::Idle);
    }

    /// Local LinkLite patch: a dirty hint covering the change plans what a full hash
    /// plans, and strips outside it are not looked at.
    #[test]
    fn a_dirty_hint_plans_like_a_full_hash() {
        let mut hinted = HeadScanout::new(ridge());
        let mut full = HeadScanout::new(ridge());
        let mut rgb = surface(128, 32, 0x20);
        for head in [&mut hinted, &mut full] {
            let keyframe = head.plan(128, 32, &rgb);
            head.presented(&keyframe);
        }
        // Change one pixel in the bottom-right strip.
        let pixel = (20 * 128 + 100) * 3;
        rgb[pixel] = 0xff;
        let plan = hinted.plan_dirty(128, 32, &rgb, Some(&[(100, 20, 101, 21)]));
        assert_eq!(plan, full.plan(128, 32, &rgb));
        assert_eq!(plan, Plan::Damage(vec![(64, 16, 128, 32)]));
        // An empty hint sees nothing new, even though the surface differs from the last plan.
        let mut other = HeadScanout::new(ridge());
        let keyframe = other.plan(128, 32, &surface(128, 32, 0x20));
        other.presented(&keyframe);
        assert_eq!(other.plan_dirty(128, 32, &rgb, Some(&[])), Plan::Idle);
    }

    /// Local LinkLite patch: a settle re-owes what changed since the last settle, once.
    #[test]
    fn settle_resends_only_what_changed_since_the_last_settle() {
        let mut head = HeadScanout::new(ridge());
        let mut rgb = surface(128, 32, 0x20);
        let keyframe = head.plan(128, 32, &rgb);
        head.presented(&keyframe);
        // A keyframe already reached every buffer; nothing to settle.
        assert!(!head.settle());

        for y in 16..32 {
            let row = y * 128 * 3 + 64 * 3;
            rgb[row..row + 64 * 3].fill(0xf0);
        }
        loop {
            let plan = head.plan(128, 32, &rgb);
            if plan == Plan::Idle {
                break;
            }
            head.presented(&plan);
        }
        assert!(head.settle());
        for _ in 0..ridge().damage_frames() {
            let plan = head.plan(128, 32, &rgb);
            assert_eq!(plan, Plan::Damage(vec![(64, 16, 128, 32)]));
            head.presented(&plan);
        }
        assert_eq!(head.plan(128, 32, &rgb), Plan::Idle);
        assert!(!head.settle());
    }

    #[test]
    fn a_reused_body_is_the_bytes_a_fresh_encode_produces() {
        let mut head = HeadScanout::new(ridge());
        let mut rgb = surface(128, 32, 0x20);
        let plan = head.plan(128, 32, &rgb);
        head.encode(&plan, &rgb, 0).unwrap();
        head.presented(&plan);

        for y in 0..16 {
            let row = y * 128 * 3;
            for (x, px) in rgb[row..row + 64 * 3].chunks_exact_mut(3).enumerate() {
                px.copy_from_slice(&[x as u8, 0x40, 0x80]);
            }
        }
        // First delta encodes the changed strip; the retransmissions it still owes serve the
        // cached body, and must put exactly the same bytes on the wire.
        let first = head.plan(128, 32, &rgb);
        let fresh = head.encode(&first, &rgb, 0).unwrap().unwrap();
        head.presented(&first);
        let second = head.plan(128, 32, &rgb);
        let cached = head.encode(&second, &rgb, 0).unwrap().unwrap();
        assert_eq!(first, second);
        assert_eq!(fresh.records, cached.records);
        assert!(!fresh.records.is_empty());
    }

    #[test]
    fn a_keyframe_reaches_every_dock_buffer() {
        let mut head = HeadScanout::new(ridge());
        let rgb = surface(128, 32, 0x20);
        let plan = head.plan(128, 32, &rgb);
        let frame = head.encode(&plan, &rgb, 0).unwrap().unwrap();
        assert_eq!(frame.presentations, ridge().keyframe_presentations());
        head.presented(&plan);
        // A delta is presented once; its repeats are the debt, not back-to-back copies.
        let mut moved = rgb.clone();
        moved[..64 * 3].fill(0xff);
        let plan = head.plan(128, 32, &moved);
        assert_eq!(
            head.encode(&plan, &moved, 0)
                .unwrap()
                .unwrap()
                .presentations,
            ridge().delta_presentations()
        );
    }

    #[test]
    fn an_idle_frame_encodes_nothing() {
        let mut head = HeadScanout::new(ridge());
        let rgb = surface(128, 32, 0x20);
        let plan = head.plan(128, 32, &rgb);
        head.encode(&plan, &rgb, 0).unwrap();
        head.presented(&plan);
        let plan = head.plan(128, 32, &rgb);
        assert_eq!(plan, Plan::Idle);
        assert!(head.encode(&plan, &rgb, 0).unwrap().is_none());
    }

    #[test]
    fn a_new_surface_size_owes_a_keyframe() {
        let mut head = HeadScanout::new(ridge());
        head.plan(128, 32, &surface(128, 32, 0x20));
        head.presented(&Plan::Keyframe);
        assert_eq!(head.plan(192, 32, &surface(192, 32, 0x20)), Plan::Keyframe);
    }

    /// Local LinkLite patch: the lane-split hasher still sees every byte and its place.
    #[test]
    fn strip_hasher_notices_any_byte_and_any_line_swap() {
        let hash = |lines: &[&[u8]]| {
            let mut h = StripHasher::new(StripHasher::PRIME);
            lines.iter().for_each(|line| h.line(line));
            h.finish()
        };
        for len in [0usize, 1, 7, 8, 9, 63, 64, 65, 127, 192, 200] {
            let a: Vec<u8> = (0..len).map(|i| (i * 31 + 7) as u8).collect();
            let b: Vec<u8> = (0..len).map(|i| (i * 17 + 3) as u8).collect();
            let base = hash(&[&a, &b]);
            assert_eq!(base, hash(&[&a, &b]), "len {len}");
            if len > 0 {
                assert_ne!(base, hash(&[&b, &a]), "len {len}");
            }
            for i in 0..len {
                let mut flipped = a.clone();
                flipped[i] ^= 0x40;
                assert_ne!(base, hash(&[&flipped, &b]), "len {len} byte {i}");
            }
        }
    }

    #[test]
    fn owed_runs_merge_across_bands() {
        // Two vertically adjacent bands owing the same span become one rectangle.
        let debt = vec![1, 1, 0, 1, 1, 0];
        assert_eq!(owed_rects(&debt, 3, 2, 64, 16), Some(vec![(0, 0, 128, 32)]));
    }

    #[test]
    fn row_major_band_hash_matches_per_strip_hash() {
        for (tiles_x, mirror) in [(4usize, false), (4, true), (30, true), (70, false), (70, true)] {
            let (sw, sh) = (64, 16);
            let w_pad = tiles_x * sw;
            let rgb: Vec<u8> = (0..w_pad * sh * 3).map(|i| ((i * 29 + 13) & 255) as u8).collect();
            let mut got = vec![0u64; tiles_x];
            hash_band_row_major(&rgb, w_pad, sw, sh, tiles_x, 0, mirror, &mut got);
            for tx in 0..tiles_x {
                let src_tx = if mirror { tiles_x - 1 - tx } else { tx };
                let want = strip_hash(&rgb, w_pad, sw, sh, src_tx, 0, tx);
                assert_eq!(got[tx], want, "tiles_x={tiles_x} mirror={mirror} tx={tx}");
            }
        }
    }

    #[test]
    fn inline_mirrored_firefly_plan_and_items_match_explicit_mirror() {
        let dock = crate::kvino::DockProfile::named("firefly").unwrap();
        let (w, h) = (64 * 5, 16 * 3);
        let mirror_rgb = |src: &[u8]| -> Vec<u8> {
            src.chunks_exact(w * 3)
                .flat_map(|row| row.chunks_exact(3).rev().flatten().copied())
                .collect()
        };
        let mut inline = HeadScanout::new(dock);
        let mut explicit = HeadScanout::new(dock);
        let mut rgb = vec![12u8; w * h * 3];

        for pass in 0..4 {
            let dirty: Option<Vec<(usize, usize, usize, usize)>> = match pass {
                0 => None,
                1 => {
                    // Paint one strip on the left edge (lands on the right when mirrored).
                    for y in 16..32 {
                        for x in 0..64 {
                            let p = (y * w + x) * 3;
                            rgb[p..p + 3].copy_from_slice(&[(x * 3) as u8, (y * 5) as u8, 200]);
                        }
                    }
                    Some(vec![(0, 16, 64, 32)])
                }
                2 => {
                    // Full-screen change.
                    for (i, b) in rgb.iter_mut().enumerate() {
                        *b = ((i * 17 + pass * 31) & 255) as u8;
                    }
                    Some(vec![(0, 0, w, h)])
                }
                _ => Some(vec![]),
            };
            let m_dirty: Option<Vec<_>> = dirty.as_ref().map(|rects| {
                rects
                    .iter()
                    .map(|&(x0, y0, x1, y1)| (w - x1.min(w), y0, w - x0.min(w), y1))
                    .collect()
            });
            let mirrored = mirror_rgb(&rgb);
            let p_in = inline.plan_dirty_mirrored(w, h, &rgb, m_dirty.as_deref(), true);
            let p_ex = explicit.plan_dirty(w, h, &mirrored, m_dirty.as_deref());
            assert_eq!(p_in, p_ex, "pass {pass}");
            for motion in [false, true] {
                let (total, indexed) = inline.firefly_indexed_items(&p_in, &rgb, motion, true).unwrap();
                assert_eq!(total, 15);
                let got: Vec<Vec<u8>> = indexed.into_iter().map(|(_, it)| it).collect();
                let want = explicit.firefly_items(&p_ex, &mirrored, motion).unwrap();
                assert_eq!(got, want, "pass {pass} motion {motion}");
            }
            inline.presented(&p_in);
            explicit.presented(&p_ex);
        }
    }
}
