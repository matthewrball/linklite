// SPDX-License-Identifier: GPL-2.0

//! Strip geometry and the encoding of one strip.
//!
//! A strip is the unit the dock accepts: sixteen blocks, laid out per family, carrying Y, Cb
//! and Cr for a rectangle of the surface. Geometry says how a surface is cut into them.

use super::*;

pub(crate) const STRIP_ROW_BLOCKS: usize = 8; // blocks in one coded half
pub(crate) const STRIP_BLOCKS: usize = 16;

/// Everything about a dock's video encoding that differs between platforms.
///
/// Passed by value rather than held in shared state: two docks of different generations may
/// encode concurrently, and each frame must carry its own dock's layout.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Geometry {
    /// `log2` of the strip width in pixels. A strip is always [`STRIP_BLOCKS`] blocks of
    /// `DIM` x `DIM` split into two halves of [`STRIP_ROW_BLOCKS`]; the docks differ only in
    /// how those blocks are laid over pixels. Ridge puts them 8 across x 2 down (64x16), the
    /// DL7400 16 across x 1 down (128x8). Same block count, same coded strip.
    ///
    /// Held as shifts because a strip is a power of two in each direction, so every geometry
    /// query is a shift or a mask: dividing by a value the compiler cannot bound would put a
    /// panic path into the codec's hot functions.
    strip_w_shift: u32,
    /// `log2` of the strip height in pixels; see [`Geometry::strip_w_shift`].
    strip_h_shift: u32,
    /// Whether image records are emitted with even y-bands before odd ones.
    ///
    /// Ridge sends them in raster order; the DL7400 interlaces, which its own records show as
    /// a y sequence of 0, 16, 32 ... over 8-row strips before it returns for 8, 24, 40 ...
    pub(crate) interlaced_bands: bool,
    /// Whether an image record's `sub` carries the y-band parity in bit 4.
    ///
    /// Ridge does, which also means one of its records can never span two bands. Navarro's
    /// image records carry only the connector, and fill to the stride cap across band
    /// boundaries.
    pub(crate) band_parity_bit: bool,
    /// How the dock encodes a connector in a video record's `sub` field, as a left shift.
    ///
    /// Ridge puts the bare connector number there (0, 1). Navarro shifts it by three: its
    /// records use `0x00`/`0x08`/`0x10`/`0x18` and its stream-open ids are
    /// `0x07`/`0x0f`/`0x17`/`0x1f` -- the same eight-apart spacing.
    pub(crate) connector_selector_shift: u8,
    /// The bits a connector's stream id sets over its record `sub`.
    ///
    /// A dock names each video stream by its connector's record `sub` with a fixed low pattern
    /// set: Ridge uses `0x08 | connector`, Navarro `(connector << 3) | 7`. The same id is the
    /// wire `sub` of the stream's control records, the value its `RepeaterAuth_Stream_Manage`
    /// restatement declares, and the byte-7 tweak deriving the stream's AES-CTR nonce from its
    /// SKE RIV.
    pub(crate) stream_id_mask: u8,
    /// How many buffers the dock rotates through as it presents frames; see
    /// `DockProfile::dock_buffers`.
    pub(crate) dock_buffers: u8,
    /// Bits a steady-state image record adds to its `sub`; see
    /// `DockProfile::steady_record_sub_bit`.
    ///
    /// Cleared for the frames that open a stream, which the vendor sends without it.
    pub(crate) steady_sub_bit: u8,
    /// Bits per channel of the surface being encoded; see [`Depth`].
    ///
    /// Geometry is otherwise fixed per dock, and this is not -- a connector moves between
    /// depths at runtime when a compositor turns HDR on. It lives here because it is the one
    /// remaining thing the codec needs to know that is neither a block coordinate nor a
    /// coefficient, and `Geometry` is already threaded through every path that would have to
    /// carry it separately. [`Geometry::new`] gives [`Depth::Eight`]; a 10-bit connector asks
    /// for [`Geometry::with_depth`].
    depth: Depth,
    /// Which dialect of the shared unary code this dock's decoder reads.
    ///
    /// The same profile field states the dock's code tables in its stream configuration, so
    /// the code vino emits and the code it declares cannot drift apart.
    coding: super::super::video_arm::CodeTables,
    /// The dialect of the AC escapes alone, where a decoder states its two AC tables in a form
    /// that differs from the rest (a Firefly reads wide AC and narrow everything else).
    ac_coding: super::super::video_arm::CodeTables,
}
impl Geometry {
    /// Build a dock's geometry from its profile.
    ///
    /// `strip_blocks_x` must divide [`STRIP_BLOCKS`]; anything else falls back to the Ridge
    /// layout rather than producing a strip that is not a whole number of blocks.
    pub(crate) fn new(
        strip_blocks_x: usize,
        interlaced_bands: bool,
        band_parity_bit: bool,
        connector_selector_shift: u8,
        stream_id_mask: u8,
        dock_buffers: u8,
    ) -> Self {
        let (strip_w_shift, strip_h_shift) = match strip_blocks_x {
            16 => (7, 3), // 128 x 8
            _ => (6, 4),  // 64 x 16
        };
        Self {
            strip_w_shift,
            strip_h_shift,
            interlaced_bands,
            band_parity_bit,
            connector_selector_shift,
            stream_id_mask,
            dock_buffers: dock_buffers.max(1),
            steady_sub_bit: 0,
            depth: Depth::Eight,
            coding: super::super::video_arm::CodeTables::Wide,
            ac_coding: super::super::video_arm::CodeTables::Wide,
        }
    }

    /// The same dock geometry at a different sample depth; see [`Geometry::depth`].
    #[inline]
    pub(crate) fn with_depth(self, depth: Depth) -> Self {
        Self { depth, ..self }
    }

    /// Select the bitstream dialect; see [`Geometry::coding`].
    pub(crate) fn with_coding(self, coding: super::super::video_arm::CodeTables) -> Self {
        Self {
            coding,
            ac_coding: coding,
            ..self
        }
    }

    /// Spell the AC escapes in `ac_coding` while everything else keeps [`Geometry::coding`].
    pub(crate) fn with_ac_coding(self, ac_coding: super::super::video_arm::CodeTables) -> Self {
        Self { ac_coding, ..self }
    }

    /// The same geometry with the steady-state record bit set; see
    /// [`Geometry::steady_sub_bit`].
    pub(crate) fn with_steady_sub_bit(self, bit: u8) -> Self {
        Self {
            steady_sub_bit: bit,
            ..self
        }
    }

    /// The same geometry for a frame that opens a stream, which carries no steady-state bit.
    pub(crate) fn opening(self) -> Self {
        Self {
            steady_sub_bit: 0,
            ..self
        }
    }

    /// Which dialect of the shared unary code this dock's decoder reads.
    #[inline]
    pub(crate) fn coding(&self) -> super::super::video_arm::CodeTables {
        self.coding
    }

    /// Bits per channel this frame is being encoded at.
    #[inline]
    pub(crate) fn depth(&self) -> Depth {
        self.depth
    }

    /// `log2` of the strip width; see [`Geometry::strip_w_shift`].
    #[inline]
    pub(crate) fn strip_w_shift(&self) -> u32 {
        self.strip_w_shift
    }

    /// `log2` of the strip height; see [`Geometry::strip_w_shift`].
    #[inline]
    pub(crate) fn strip_h_shift(&self) -> u32 {
        self.strip_h_shift
    }

    /// Strip width in pixels: [`Geometry::strip_w_shift`] blocks across, each `DIM` square.
    #[inline]
    pub(crate) fn strip_w(&self) -> usize {
        1usize << self.strip_w_shift
    }

    /// Strip height in pixels; see [`Geometry::strip_w`].
    #[inline]
    pub(crate) fn strip_h(&self) -> usize {
        1usize << self.strip_h_shift
    }

    /// Damage macro-tile: 4x4 strips. A touched macro-tile must be resent in full because the
    /// dock rotates its backing buffers at this granularity.
    #[inline]
    pub(crate) fn macro_w(&self) -> usize {
        4 * self.strip_w()
    }

    /// Damage macro-tile height; see [`Geometry::macro_w`].
    #[inline]
    pub(crate) fn macro_h(&self) -> usize {
        4 * self.strip_h()
    }

    /// Encode `connector` the way this dock expects it in a record `sub` field.
    #[inline]
    pub(crate) fn connector_selector(&self, connector: u8) -> u8 {
        connector << self.connector_selector_shift
    }

    /// The content-stream id of `connector` on this dock; see [`Geometry::stream_id_mask`].
    #[inline]
    pub(crate) fn stream_id(&self, connector: u8) -> u16 {
        u16::from(self.connector_selector(connector) | self.stream_id_mask)
    }
}
/// The Ridge layout, and the value every geometry-free code path starts from.
pub(crate) const RIDGE_GEOMETRY: Geometry = Geometry {
    strip_w_shift: 6,
    strip_h_shift: 4,
    interlaced_bands: false,
    band_parity_bit: true,
    connector_selector_shift: 0,
    stream_id_mask: 0x08,
    dock_buffers: 2,
    // The geometry-free starting point describes a stream that has not opened yet.
    steady_sub_bit: 0,
    depth: Depth::Eight,
    coding: super::super::video_arm::CodeTables::Wide,
    ac_coding: super::super::video_arm::CodeTables::Wide,
};

/// `log2(DIM)`, so a block index splits into (x, y) by shift and mask rather than division.
pub(crate) const DIM_SHIFT: u32 = 3;

/// Round a byte count up to an even number (every coder sub-region is even-aligned).
pub(crate) fn round_even(n: usize) -> usize {
    n + (n & 1)
}
/// Starting capacity of the buffer a strip is coded into: enough for all but busy strips, so
/// the buffer rarely grows mid-strip.
const STRIP_SCRATCH: usize = 2048;

std::thread_local! {
    /// Per-worker reusable scratch buffer for [`StripCoder`], avoiding a malloc/free on every strip.
    static SCRATCH_BUF: core::cell::RefCell<Vec<u8>> = core::cell::RefCell::new(Vec::with_capacity(STRIP_SCRATCH));
}

fn take_scratch() -> KVec<u8> {
    let mut v = SCRATCH_BUF.with(|cell| cell.try_borrow_mut().map(|mut b| core::mem::take(&mut *b)).unwrap_or_default());
    v.clear();
    if v.capacity() < STRIP_SCRATCH {
        v.reserve(STRIP_SCRATCH);
    }
    KVec::from_vec(v)
}

fn return_scratch(buf: KVec<u8>) {
    let mut v = buf.into_vec();
    // Avoid retaining huge outliers forever, while keeping the common scratch warm.
    if v.capacity() <= 16_384 {
        v.clear();
        let _ = SCRATCH_BUF.with(|cell| {
            if let Ok(mut b) = cell.try_borrow_mut() {
                if b.capacity() < v.capacity() {
                    *b = v;
                }
            }
        });
    }
}
/// One quantized colour block: the three planes' 64 coefficients and exact last-significant
/// AC positions. Built by [`colour_block`] from a block's per-plane samples.
#[derive(Clone)]
pub(crate) struct ColourBlock {
    pub(crate) qcr: [i32; COEFFS],
    pub(crate) qcb: [i32; COEFFS],
    pub(crate) qy: [i32; COEFFS],
    pub(crate) lcr: usize,
    pub(crate) lcb: usize,
    pub(crate) ly: usize,
}
impl ColourBlock {
    /// An all-zero block, for [`colour_block_into`] to overwrite.
    pub(crate) const fn zeroed() -> Self {
        Self {
            qcr: [0; COEFFS],
            qcb: [0; COEFFS],
            qy: [0; COEFFS],
            lcr: 0,
            lcb: 0,
            ly: 0,
        }
    }
}
/// Return the exact chroma AC extent.
/// Only the KUnit tests call this now: `colour_block` computes the same extent branch-free with
/// [`last_significant`].
#[cfg(CONFIG_DRM_VINO_KUNIT_TEST)]
pub(crate) fn chroma_last(q: &[i32; COEFFS]) -> usize {
    (1..COEFFS).rev().find(|&i| q[i] != 0).unwrap_or(0)
}
/// Transform + quantize one block's three planes (each 64 samples in the codec's x64 fixed
/// point: `cr[i] = 64*(B-G)`, `cb[i] = 64*(R-G)`, `y[i] = 64*G + 64*((Cb+Cr)>>2)`). Luma uses
/// the per-position `quantize`; chroma AC uses `quantize_chroma_ac`; all DCs use
/// `quantize_dc_round`.
///
/// `#[inline(never)]`: see `haar2d`'s doc comment -- part of the kernel-stack-overflow fix.
#[inline(never)]
pub(crate) fn colour_block(
    cr: &[i32; PIXELS],
    cb: &[i32; PIXELS],
    y: &[i32; PIXELS],
) -> ColourBlock {
    let mut block = ColourBlock::zeroed();
    colour_block_into(cr, cb, y, &mut block);
    block
}
/// [`colour_block`] written into `block`, overwriting every field. The frame encoder reuses one
/// block per strip this way instead of zeroing a fresh one and copying it out for every block.
#[inline(never)]
pub(crate) fn colour_block_into(
    cr: &[i32; PIXELS],
    cb: &[i32; PIXELS],
    y: &[i32; PIXELS],
    block: &mut ColourBlock,
) {
    // Text has large flat regions and often no chroma at all. A constant
    // plane transforms to its original sample at DC and zero everywhere
    // else. Clear the previous block's ACs even when its last index was zero.
    let plane = |samples: &[i32; PIXELS], q: &mut [i32; COEFFS], chroma: bool| {
        if samples[1..] == samples[..PIXELS - 1] {
            q[0] = quantize_dc_round(usize::from(chroma), samples[0]);
            q[1..].fill(0);
            0
        } else if chroma {
            quant_chroma_plane(&transform(samples), q)
        } else {
            quant_luma_plane(&transform(samples), q)
        }
    };
    block.lcr = plane(cr, &mut block.qcr, true);
    block.lcb = plane(cb, &mut block.qcb, true);
    block.ly = plane(y, &mut block.qy, false);
}

#[cfg(test)]
#[test]
fn flat_planes_match_the_transform_after_a_detailed_block() {
    let mut block = ColourBlock::zeroed();
    let ramp = core::array::from_fn(|i| (i as i32 - 32) * 64);
    for v in [-65472, -16320, -32, 0, 32, 16320, 65472] {
        let flat = [v; PIXELS];
        colour_block_into(&ramp, &ramp, &ramp, &mut block);
        colour_block_into(&flat, &ramp, &flat, &mut block);
        let mut reference = [0; COEFFS];
        assert_eq!(block.lcr, quant_chroma_plane(&transform(&flat), &mut reference));
        assert_eq!(block.qcr, reference);
        assert_eq!(block.lcb, quant_chroma_plane(&transform(&ramp), &mut reference));
        assert_eq!(block.qcb, reference);
        assert_eq!(block.ly, quant_luma_plane(&transform(&flat), &mut reference));
        assert_eq!(block.qy, reference);
    }
}

/// Quantise one chroma plane (DC step 64, AC `quantize_chroma_ac`); returns its last
/// significant AC position. Bands are `<first, end, shift>`.
#[inline(always)]
fn quant_chroma_plane(t: &[i32; COEFFS], q: &mut [i32; COEFFS]) -> usize {
    q[0] = quantize_dc_round(1, t[0]);
    quant_chroma::<1, 3, 4>(t, q);
    quant_chroma::<3, 4, 5>(t, q);
    quant_chroma::<4, 12, 4>(t, q);
    quant_chroma::<12, 48, 5>(t, q);
    quant_chroma::<48, 64, 6>(t, q);
    last_significant(q)
}
/// Quantise the luma plane (DC step 16, AC `quantize`); returns its last significant AC
/// position. Bands are `<first, end, shift, bias>`; a zero bias truncates towards zero.
#[inline(always)]
fn quant_luma_plane(t: &[i32; COEFFS], q: &mut [i32; COEFFS]) -> usize {
    q[0] = quantize_dc_round(0, t[0]);
    quant_luma::<1, 3, 4, 8>(t, q);
    quant_luma::<3, 4, 5, 16>(t, q);
    quant_luma::<4, 12, 2, 2>(t, q);
    quant_luma::<12, 16, 3, 4>(t, q);
    quant_luma::<16, 48, 1, 0>(t, q);
    quant_luma::<48, 64, 2, 2>(t, q);
    last_significant(q)
}
/// `quantize_chroma_ac` over `LO..HI`, where every position has shift `S`.
#[inline(always)]
fn quant_chroma<const LO: usize, const HI: usize, const S: u32>(
    t: &[i32; COEFFS],
    q: &mut [i32; COEFFS],
) {
    for (i, (q, &t)) in q[LO..HI].iter_mut().zip(&t[LO..HI]).enumerate() {
        *q = (t + (1 << (S - 1))) >> S;
        debug_assert_eq!(*q, quantize_chroma_ac(t, LO + i));
    }
}
/// `quantize` over `LO..HI`, where every position has `(shift, bias) == (S, B)`.
#[inline(always)]
fn quant_luma<const LO: usize, const HI: usize, const S: u32, const B: i32>(
    t: &[i32; COEFFS],
    q: &mut [i32; COEFFS],
) {
    for (i, (q, &t)) in q[LO..HI].iter_mut().zip(&t[LO..HI]).enumerate() {
        let v = if B == 0 {
            // Truncate towards zero.
            let m = t.abs() >> S;
            if t < 0 {
                -m
            } else {
                m
            }
        } else {
            (t + B) >> S
        };
        *q = v.clamp(-2048, 2047);
        debug_assert_eq!(*q, quantize(t, LO + i));
    }
}
/// The last significant AC position (`1..COEFFS`), or 0 when every AC coefficient is zero.
///
/// A branch-free max over `i` where `q[i] != 0` rather than an early-exit reverse scan, so it
/// vectorises where the target allows. Position 0 (the DC) only ever contributes 0.
#[inline(always)]
fn last_significant(q: &[i32; COEFFS]) -> usize {
    let mut last = 0u32;
    for (i, &v) in (0u32..).zip(q) {
        last = last.max(if v != 0 { i } else { 0 });
    }
    last as usize
}
/// Codes one strip a block at a time, so the frame encoder never holds all sixteen quantized
/// blocks at once.
///
/// A strip is a 16-byte header and three byte-aligned coded regions: main (every block's
/// significance tree, then every block's DC deltas), row0 (AC of blocks 0..8) and row1 (AC of
/// blocks 8..16), each zero-padded to an even length, with two extra zero bytes after main.
/// Rows are coded as blocks arrive, in block order, into one scratch buffer; main needs only
/// each block's three last positions and three DCs, which are kept until [`StripCoder::finish`].
struct StripCoder {
    geometry: Geometry,
    /// Row0 then row1, then (in [`StripCoder::finish`]) main, in one scratch buffer.
    bits: Bits,
    /// Byte length of row0 including its padding, once row1 has begun.
    row0_len: usize,
    /// Per block `(lcr, lcb, ly)` and `(Cr, Cb, Y)` DC, in block order.
    lasts: [(usize, usize, usize); STRIP_BLOCKS],
    dcs: [(i32, i32, i32); STRIP_BLOCKS],
    n: usize,
}
impl StripCoder {
    fn new(geometry: Geometry) -> Result<Self> {
        let scratch = take_scratch();
        Ok(Self {
            geometry,
            bits: Bits::over(scratch, geometry.coding()).with_ac(geometry.ac_coding),
            row0_len: 0,
            lasts: [(0, 0, 0); STRIP_BLOCKS],
            dcs: [(0, 0, 0); STRIP_BLOCKS],
            n: 0,
        })
    }

    /// Code the next block (raster order: 0..8 top 8-px half, 8..16 bottom).
    fn push(&mut self, b: &ColourBlock) -> Result {
        if self.n == STRIP_BLOCKS {
            return Err(kernel::error::code::EINVAL);
        }
        if self.n == STRIP_ROW_BLOCKS {
            // Row0 is complete: pad it and start row1 byte-aligned after it.
            self.row0_len = self.bits.align_even()?;
        }
        self.bits.colour_block_ac(
            &b.qcr,
            &b.qcb,
            &b.qy,
            b.lcr,
            b.lcb,
            b.ly,
            self.geometry.depth(),
        )?;
        self.lasts[self.n] = (b.lcr, b.lcb, b.ly);
        self.dcs[self.n] = (b.qcr[0], b.qcb[0], b.qy[0]);
        self.n += 1;
        Ok(())
    }

    /// Code the next 8-bit block from `i16` planes (NEON fast path).
    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    #[inline(always)]
    fn push_i16(
        &mut self,
        qcr: &[i16; COEFFS],
        qcb: &[i16; COEFFS],
        qy: &[i16; COEFFS],
        lcr: usize,
        lcb: usize,
        ly: usize,
        dcs: (i32, i32, i32),
    ) -> Result {
        if self.n == STRIP_ROW_BLOCKS {
            self.row0_len = self.bits.align_even()?;
        }
        if (lcr | lcb | ly) != 0 {
            self.bits.colour_block_ac_i16(qcr, qcb, qy, lcr, lcb, ly)?;
        }
        self.lasts[self.n] = (lcr, lcb, ly);
        self.dcs[self.n] = dcs;
        self.n += 1;
        Ok(())
    }

    /// Code main after the rows in the scratch, then lay out the strip body (or directly a
    /// length-prefixed, 4-byte-padded Firefly item when `firefly_max_body` is `Some(limit)`).
    fn finish_with(mut self, x: u16, y: u16, firefly_max_body: Option<usize>) -> Result<KVec<u8>> {
        if self.n != STRIP_BLOCKS {
            return_scratch(self.bits.into_buf());
            return Err(kernel::error::code::EINVAL);
        }
        let rows_len = self.bits.align_even()?;
        self.bits
            .write_strip_main(&self.lasts, &self.dcs, self.geometry.depth())?;
        let scratch_slice = self.bits.finish_in_place()?;
        let (rows, main) = scratch_slice.split_at(rows_len);
        let w18 = 16 + round_even(main.len()) + 2;
        let w1c = w18 + self.row0_len;
        // The 2-byte tail overlaps the end of the row1 region (len = w1c + round_even(row1)).
        let body_len = w18 + rows_len;

        if let Some(max_body) = firefly_max_body {
            if body_len > max_body {
                return_scratch(self.bits.into_buf());
                return Err(kernel::error::code::EOVERFLOW);
            }
        }

        let (prefix, total_len) = match firefly_max_body {
            Some(_) => (2usize, (body_len + 2).next_multiple_of(4)),
            None => (0usize, body_len),
        };

        // Bodies are cached by the scanout for every strip on screen, so allocate exactly.
        let mut out = KVec::with_capacity(total_len, GFP_KERNEL)?;
        out.resize(prefix + 16, 0, GFP_KERNEL)?;
        if prefix == 2 {
            out[0..2].copy_from_slice(&((total_len - 2) as u16).to_le_bytes());
        }
        let h = &mut out[prefix..prefix + 16];
        h[0] = 0x01;
        h[1] = 0x28;
        h[2..4].copy_from_slice(&x.to_le_bytes());
        // Strip y is the band's top edge.
        h[4..6].copy_from_slice(&y.to_le_bytes());
        h[10..12].copy_from_slice(&(w18 as u16).to_le_bytes());
        h[12..14].copy_from_slice(&(w1c as u16).to_le_bytes());
        out.extend_from_slice(main, GFP_KERNEL)?;
        out.resize(prefix + w18, 0, GFP_KERNEL)?;
        out.extend_from_slice(rows, GFP_KERNEL)?;
        if out.len() < total_len {
            out.resize(total_len, 0, GFP_KERNEL)?;
        }
        return_scratch(self.bits.into_buf());
        Ok(out)
    }

    /// Code main after the rows in the scratch, then lay out the exactly sized strip body.
    fn finish(self, x: u16, y: u16) -> Result<KVec<u8>> {
        self.finish_with(x, y, None)
    }
}
/// Encode one 64x16 COLOUR strip at pixel `(x, y)` from its 16 quantized colour blocks
/// (raster: 0..8 top 8-px half, 8..16 bottom).
///
/// `#[inline(never)]`: see `haar2d`'s doc comment -- part of the kernel-stack-overflow fix.
#[inline(never)]
pub(crate) fn colour_strip(
    geometry: Geometry,
    blocks: &[ColourBlock],
    x: u16,
    y: u16,
) -> Result<KVec<u8>> {
    let mut coder = StripCoder::new(geometry)?;
    for b in blocks {
        coder.push(b)?;
    }
    coder.finish(x, y)
}
/// A pixel source for the strip encoder, read eight pixels of one row at a time.
///
/// Every `FnMut(x, y) -> (R, G, B)` is one, reading pixel by pixel. A source that can read a
/// whole run at once implements [`PixelRows::row8`] directly, and saves a call, an address
/// computation and a bounds check per pixel.
pub(crate) trait PixelRows {
    /// The `[R, G, B]` channels of the eight pixels `(x..x + 8, y)`, at the plane's own depth.
    fn row8(&mut self, x: usize, y: usize, rgb: &mut [[i32; DIM]; 3]);
}
impl<F: FnMut(usize, usize) -> (u16, u16, u16)> PixelRows for F {
    #[inline(always)]
    fn row8(&mut self, x: usize, y: usize, rgb: &mut [[i32; DIM]; 3]) {
        for c in 0..DIM {
            let (r, g, b) = self(x + c, y);
            (rgb[0][c], rgb[1][c], rgb[2][c]) = (r.into(), g.into(), b.into());
        }
    }
}
/// Gather and quantize one 64x16 strip's 16 colour blocks from a pixel source, handing each to
/// `each` in raster order (0..8 top 8-px half, 8..16 bottom), matching [`colour_strip`].
/// `px` reads the 8-bit `(R, G, B)` at absolute frame coordinates; `(ox, oy)` is the strip's
/// top-left pixel. Each block's three planes are built in the codec's x64 fixed point via
/// [`colour`] (per-pixel `(Y, Cb, Cr)`, stored `(Cr, Cb, Y)` for [`colour_block`]).
///
/// One block and one set of planes are live at a time and reused, so nothing is allocated,
/// zeroed or copied per block.
#[inline(always)]
fn for_each_strip_block(
    geometry: Geometry,
    ox: usize,
    oy: usize,
    px: &mut impl PixelRows,
    mut each: impl FnMut(&ColourBlock) -> Result,
) -> Result {
    let mut block = ColourBlock::zeroed();
    // Every element is overwritten for each block before it is read.
    let (mut cr, mut cb, mut y) = ([0i32; PIXELS], [0i32; PIXELS], [0i32; PIXELS]);
    let across_shift = geometry.strip_w_shift() - DIM_SHIFT;
    for k in 0..STRIP_BLOCKS {
        let (bx, by) = (k & ((1usize << across_shift) - 1), k >> across_shift);
        for row in 0..DIM {
            let mut rgb = [[0i32; DIM]; 3];
            px.row8(ox + bx * DIM, oy + by * DIM + row, &mut rgb);
            let at = row * DIM;
            for c in 0..DIM {
                let (yv, cbv, crv) = colour(rgb[0][c], rgb[1][c], rgb[2][c]);
                (cr[at + c], cb[at + c], y[at + c]) = (crv, cbv, yv);
            }
        }
        colour_block_into(&cr, &cb, &y, &mut block);
        each(&block)?;
    }
    Ok(())
}
/// Gather one 64x16 strip's 16 colour blocks from a pixel source; see
/// [`for_each_strip_block`].
///
/// `#[inline(never)]`: see `haar2d`'s doc comment -- part of the kernel-stack-overflow fix.
/// The block array is heap allocated because it is about 12 KiB and nested copies can exhaust
/// the kernel stack.
#[inline(never)]
pub(crate) fn colour_strip_blocks(
    geometry: Geometry,
    ox: usize,
    oy: usize,
    px: &mut impl PixelRows,
) -> Result<KVec<ColourBlock>> {
    let mut blocks = KVec::with_capacity(STRIP_BLOCKS, GFP_KERNEL)?;
    for_each_strip_block(geometry, ox, oy, px, |b| {
        blocks.push(b.clone(), GFP_KERNEL)?;
        Ok(())
    })?;
    Ok(blocks)
}
/// Encode ONE 64x16 strip whose top-left output pixel is `(sx, sy)`.
///
/// This is the unit of work both frame encoders are built from, and it is the reason a
/// parallel encode is possible at all: a strip reads only its own 64x16 region through `px`
/// and produces its own independent byte vector, sharing no state with any other strip. The
/// scanout encoder in `drm_sink.rs` fans batches of these across CPUs; see `EncodeChunk`.
///
/// Equivalent to [`colour_strip_blocks`] then [`colour_strip`], but codes each block as it is
/// quantized instead of collecting all sixteen first.
#[inline(never)]
pub(crate) fn colour_strip_at(
    geometry: Geometry,
    sx: usize,
    sy: usize,
    px: &mut impl PixelRows,
) -> Result<KVec<u8>> {
    let mut coder = StripCoder::new(geometry)?;
    for_each_strip_block(geometry, sx, sy, px, |b| coder.push(b))?;
    coder.finish(sx as u16, sy as u16)
}

/// Fused 8-bit NEON strip encoder for packed RGB888 surfaces.
///
/// Because 8-bit channels (`0..=255`) produce colour samples `64 * s` with `s` in `-255..=255`,
/// all three levels of the 2D Haar transform cancel the `* 64` / `>> 6` factor and fit inside
/// `i16` (`|64 * 255| = 16320 <= 32767`). Each 8x8 plane stays in 8 `int16x8_t` registers
/// across constant detection, 2D Haar, quantization, optional motion trimming, and
/// `last_significant`, producing bytes identical to the portable `i32` path.
#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn colour_strip_rgb8_neon(
    geometry: Geometry,
    width: usize,
    rgb: &[u8],
    sx: usize,
    sy: usize,
    mirror: bool,
    trim: Option<(i16, i16)>,
    firefly_max_body: Option<usize>,
) -> Result<KVec<u8>> {
    use core::arch::aarch64::*;

    debug_assert!(geometry.depth() == Depth::Eight);
    let strip_w = geometry.strip_w();
    let strip_h = geometry.strip_h();
    // Validate before computing offsets or doing pointer arithmetic, even in release builds.
    if sx.saturating_add(strip_w) > width
        || sy.saturating_add(strip_h).saturating_mul(width).saturating_mul(3) > rgb.len()
    {
        return Err(kernel::error::code::EINVAL);
    }

    #[inline(always)]
    unsafe fn haar_quant_plane_neon(
        rows: [int16x8_t; 8],
        chroma: bool,
        trim_thresh: i16,
        q_out: &mut [i16; COEFFS],
    ) -> (i32, usize) {
        let first_val = vgetq_lane_s16::<0>(rows[0]);
        let first = vdupq_n_s16(first_val);
        let d01 = vorrq_s16(veorq_s16(rows[0], first), veorq_s16(rows[1], first));
        let d23 = vorrq_s16(veorq_s16(rows[2], first), veorq_s16(rows[3], first));
        let d45 = vorrq_s16(veorq_s16(rows[4], first), veorq_s16(rows[5], first));
        let d67 = vorrq_s16(veorq_s16(rows[6], first), veorq_s16(rows[7], first));
        let diff = vorrq_s16(vorrq_s16(d01, d23), vorrq_s16(d45, d67));
        if vmaxvq_u16(vreinterpretq_u16_s16(diff)) == 0 {
            let dc = if chroma {
                i32::from(first_val)
            } else {
                i32::from(first_val) * 4
            };
            return (dc, 0);
        }

        // Level 1: column pass on pairs (0,1), (2,3), (4,5), (6,7), then row pass.
        let s0 = vaddq_s16(rows[0], rows[1]);
        let d0 = vsubq_s16(rows[0], rows[1]);
        let s1 = vaddq_s16(rows[2], rows[3]);
        let d1 = vsubq_s16(rows[2], rows[3]);
        let s2 = vaddq_s16(rows[4], rows[5]);
        let d2 = vsubq_s16(rows[4], rows[5]);
        let s3 = vaddq_s16(rows[6], rows[7]);
        let d3 = vsubq_s16(rows[6], rows[7]);

        let se02 = vuzp1q_s16(s0, s2);
        let so02 = vuzp2q_s16(s0, s2);
        let se13 = vuzp1q_s16(s1, s3);
        let so13 = vuzp2q_s16(s1, s3);
        let ll1_02 = vaddq_s16(se02, so02);
        let hl1_02 = vsubq_s16(se02, so02);
        let ll1_13 = vaddq_s16(se13, so13);
        let hl1_13 = vsubq_s16(se13, so13);

        let de02 = vuzp1q_s16(d0, d2);
        let do02 = vuzp2q_s16(d0, d2);
        let de13 = vuzp1q_s16(d1, d3);
        let do13 = vuzp2q_s16(d1, d3);
        let lh1_02 = vaddq_s16(de02, do02);
        let hh1_02 = vsubq_s16(de02, do02);
        let lh1_13 = vaddq_s16(de13, do13);
        let hh1_13 = vsubq_s16(de13, do13);

        let morton = |b02: int16x8_t, b13: int16x8_t| -> (int16x8_t, int16x8_t) {
            let ev = vuzp1q_s16(b02, b13);
            let od = vuzp2q_s16(b02, b13);
            (
                vcombine_s16(vget_low_s16(ev), vget_low_s16(od)),
                vcombine_s16(vget_high_s16(ev), vget_high_s16(od)),
            )
        };
        let (t2, t3) = morton(hl1_02, hl1_13);
        let (t4, t5) = morton(lh1_02, lh1_13);
        let (t6, t7) = morton(hh1_02, hh1_13);

        // Level 2 on ll1_02 (rows 0, 2) and ll1_13 (rows 1, 3).
        let v02 = vaddq_s16(ll1_02, ll1_13);
        let d02 = vsubq_s16(ll1_02, ll1_13);
        let ve = vuzp1q_s16(v02, d02);
        let vo = vuzp2q_s16(v02, d02);
        let sum2 = vaddq_s16(ve, vo); // low: ll2, high: lh2 (8..12)
        let dif2 = vsubq_s16(ve, vo); // low: hl2 (4..8), high: hh2 (12..16)

        // Level 3 on ll2.
        let p0 = i32::from(vgetq_lane_s16::<0>(sum2));
        let p1 = i32::from(vgetq_lane_s16::<1>(sum2));
        let p2 = i32::from(vgetq_lane_s16::<2>(sum2));
        let p3 = i32::from(vgetq_lane_s16::<3>(sum2));
        let (l0, l1, h0, h1) = (p0 + p1, p2 + p3, p0 - p1, p2 - p3);
        let (c0, c1, c2, c3) = (l0 + l1, h0 + h1, l0 - l1, h0 - h1);

        let dc = if chroma { (c0 + 32) >> 6 } else { (c0 + 8) >> 4 };
        let q1_s = ((c1 + 8) >> 4) as i16;
        let q2_s = ((c2 + 8) >> 4) as i16;
        let q3_s = ((c3 + 16) >> 5) as i16;

        let hl2 = vget_low_s16(dif2);
        let lh2 = vget_high_s16(sum2);
        let hh2 = vget_high_s16(dif2);

        let (mut qhl2, mut q1, mut q2, mut q3, mut q4, mut q5, mut q6, mut q7) = if chroma {
            let b8 = vdup_n_s16(8);
            let b16 = vdup_n_s16(16);
            let b16q = vdupq_n_s16(16);
            let b32q = vdupq_n_s16(32);
            (
                vshr_n_s16::<4>(vadd_s16(hl2, b8)),
                vcombine_s16(
                    vshr_n_s16::<4>(vadd_s16(lh2, b8)),
                    vshr_n_s16::<5>(vadd_s16(hh2, b16)),
                ),
                vshrq_n_s16::<5>(vaddq_s16(t2, b16q)),
                vshrq_n_s16::<5>(vaddq_s16(t3, b16q)),
                vshrq_n_s16::<5>(vaddq_s16(t4, b16q)),
                vshrq_n_s16::<5>(vaddq_s16(t5, b16q)),
                vshrq_n_s16::<6>(vaddq_s16(t6, b32q)),
                vshrq_n_s16::<6>(vaddq_s16(t7, b32q)),
            )
        } else {
            let b2 = vdup_n_s16(2);
            let b4 = vdup_n_s16(4);
            let b2q = vdupq_n_s16(2);
            let trunc1 = |v: int16x8_t| vshrq_n_s16::<1>(vsubq_s16(v, vshrq_n_s16::<15>(v)));
            (
                vshr_n_s16::<2>(vadd_s16(hl2, b2)),
                vcombine_s16(
                    vshr_n_s16::<2>(vadd_s16(lh2, b2)),
                    vshr_n_s16::<3>(vadd_s16(hh2, b4)),
                ),
                trunc1(t2),
                trunc1(t3),
                trunc1(t4),
                trunc1(t5),
                vshrq_n_s16::<2>(vaddq_s16(t6, b2q)),
                vshrq_n_s16::<2>(vaddq_s16(t7, b2q)),
            )
        };

        if trim_thresh > 0 {
            let th4 = vdup_n_s16(trim_thresh);
            let th8 = vdupq_n_s16(trim_thresh);
            qhl2 = vand_s16(qhl2, vreinterpret_s16_u16(vcgt_s16(vabs_s16(qhl2), th4)));
            let trim8 = |v: int16x8_t| vandq_s16(v, vreinterpretq_s16_u16(vcgtq_s16(vabsq_s16(v), th8)));
            q1 = trim8(q1);
            q2 = trim8(q2);
            q3 = trim8(q3);
            q4 = trim8(q4);
            q5 = trim8(q5);
            q6 = trim8(q6);
            q7 = trim8(q7);
        }

        let lo0_arr = [0i16, q1_s, q2_s, q3_s];
        let q0 = vcombine_s16(vld1_s16(lo0_arr.as_ptr()), qhl2);

        // Compute last significant AC index across q0..q7 in registers (lane 0 masked to 0).
        const IDX: [[u16; 8]; 8] = [
            [0, 1, 2, 3, 4, 5, 6, 7],
            [8, 9, 10, 11, 12, 13, 14, 15],
            [16, 17, 18, 19, 20, 21, 22, 23],
            [24, 25, 26, 27, 28, 29, 30, 31],
            [32, 33, 34, 35, 36, 37, 38, 39],
            [40, 41, 42, 43, 44, 45, 46, 47],
            [48, 49, 50, 51, 52, 53, 54, 55],
            [56, 57, 58, 59, 60, 61, 62, 63],
        ];
        let pos = |v: int16x8_t, k: usize| {
            vandq_u16(vtstq_s16(v, v), vld1q_u16(IDX[k].as_ptr()))
        };
        let m01 = vmaxq_u16(pos(q0, 0), pos(q1, 1));
        let m23 = vmaxq_u16(pos(q2, 2), pos(q3, 3));
        let m45 = vmaxq_u16(pos(q4, 4), pos(q5, 5));
        let m67 = vmaxq_u16(pos(q6, 6), pos(q7, 7));
        let last = usize::from(vmaxvq_u16(vmaxq_u16(vmaxq_u16(m01, m23), vmaxq_u16(m45, m67))));

        if last != 0 {
            let dst = q_out.as_mut_ptr();
            vst1q_s16(dst, q0);
            vst1q_s16(dst.add(8), q1);
            vst1q_s16(dst.add(16), q2);
            vst1q_s16(dst.add(24), q3);
            vst1q_s16(dst.add(32), q4);
            vst1q_s16(dst.add(40), q5);
            vst1q_s16(dst.add(48), q6);
            vst1q_s16(dst.add(56), q7);
        }
        (dc, last)
    }

    let (trim_y, trim_c) = trim.unwrap_or((0, 0));
    let mut coder = StripCoder::new(geometry)?;
    let across_shift = geometry.strip_w_shift() - DIM_SHIFT;
    let across_mask = (1usize << across_shift) - 1;
    let row_stride = width * 3;
    let rgb_ptr = rgb.as_ptr();
    let (mut qcr, mut qcb, mut qy) = ([0i16; COEFFS], [0i16; COEFFS], [0i16; COEFFS]);

    for k in 0..STRIP_BLOCKS {
        let (bx, by) = (k & across_mask, k >> across_shift);
        let x = sx + bx * DIM;
        let src_x = if mirror { width - x - DIM } else { x };
        let base_y = sy + by * DIM;

        // SAFETY: NEON is enabled by `cfg`, and the assertion above proves every
        // `(base_y + row, src_x..src_x + 8)` lies within `rgb`.
        let ((dcr, lcr), (dcb, lcb), (dy, ly)) = unsafe {
            let zero = vdupq_n_s16(0);
            let (mut cr_rows, mut cb_rows, mut y_rows) = ([zero; 8], [zero; 8], [zero; 8]);
            let mut chroma_any = zero;
            let first_row = rgb_ptr.add(base_y * row_stride + src_x * 3);
            for row in 0..DIM {
                let mut lanes = vld3_u8(first_row.add(row * row_stride));
                if mirror {
                    lanes.0 = vrev64_u8(lanes.0);
                    lanes.1 = vrev64_u8(lanes.1);
                    lanes.2 = vrev64_u8(lanes.2);
                }
                let r = vreinterpretq_s16_u16(vmovl_u8(lanes.0));
                let g = vreinterpretq_s16_u16(vmovl_u8(lanes.1));
                let b = vreinterpretq_s16_u16(vmovl_u8(lanes.2));
                let cb = vsubq_s16(r, g);
                let cr = vsubq_s16(b, g);
                let yv = vaddq_s16(g, vshrq_n_s16::<2>(vaddq_s16(cb, cr)));
                chroma_any = vorrq_s16(chroma_any, vorrq_s16(cb, cr));
                cr_rows[row] = cr;
                cb_rows[row] = cb;
                y_rows[row] = yv;
            }
            let (cr_res, cb_res) = if vmaxvq_u16(vreinterpretq_u16_s16(chroma_any)) == 0 {
                ((0, 0), (0, 0))
            } else {
                (
                    haar_quant_plane_neon(cr_rows, true, trim_c, &mut qcr),
                    haar_quant_plane_neon(cb_rows, true, trim_c, &mut qcb),
                )
            };
            (
                cr_res,
                cb_res,
                haar_quant_plane_neon(y_rows, false, trim_y, &mut qy),
            )
        };
        coder.push_i16(&qcr, &qcb, &qy, lcr, lcb, ly, (dcr, dcb, dy))?;
    }
    coder.finish_with(sx as u16, sy as u16, firefly_max_body)
}
/// A strip's `y` (the EP08 record bands group strips by row). Reads the `y` field the strip
/// builders write at byte offset 4 ([`colour_strip`] / [`solid_strip`]).
pub(crate) fn strip_y(s: &[u8]) -> u16 {
    u16::from_le_bytes([s[4], s[5]])
}
/// A strip's `x`, written by the strip builders at byte offset 2.
pub(crate) fn strip_x(s: &[u8]) -> u16 {
    u16::from_le_bytes([s[2], s[3]])
}

#[cfg(CONFIG_DRM_VINO_KUNIT_TEST)]
#[kunit_tests(vino_haar_strip)]
mod tests {
    use super::*;

    #[test]
    fn haar_colour_and_quantize() {
        use video::haar;
        // Colour transform against captured transform-DC values: white maps to Y=16320,
        // achromatic pixels have zero chroma, and red's floored luma is 4032.
        assert_eq!(haar::colour(255, 255, 255), (16320, 0, 0));
        assert_eq!(haar::colour(128, 128, 128), (128 * 64, 0, 0));
        assert_eq!(haar::colour(255, 0, 0), (4032, 64 * 255, 0));
        // Green has two negative signed-chroma components.
        assert_eq!(haar::colour(0, 255, 0), (8128, -64 * 255, -64 * 255));
        assert_eq!(haar::colour(0, 0, 255), (4032, 0, 64 * 255));
        // White Y_DC=16320 quantizes to 1020 at DC position zero.
        assert_eq!(haar::quantize(16320, 0), 1020);
        // AC clamps to the 12-bit signed long-token range.
        assert_eq!(haar::quantize(1_000_000, 16), 2047);
        assert_eq!(haar::quantize(-1_000_000, 16), -2048);
    }

    /// The colour transform is depth-agnostic: it carries code words, applies no transfer function
    /// and no matrix, and the host has already encoded whatever curve the sink wants.
    #[test]
    fn haar_colour_carries_ten_bit_unchanged() {
        use video::haar;
        assert_eq!(haar::colour(1023, 1023, 1023), (64 * 1023, 0, 0));
        assert_eq!(haar::colour(512, 512, 512), (512 * 64, 0, 0));
        assert_eq!(haar::colour(1023, 0, 0), (64 * (1023 >> 2), 64 * 1023, 0));
        // 10-bit white quantises to 4092 at DC, which is why the ceiling has to move.
        //
        // Through `quantize_dc_round`, which is what the encoder applies to coefficient zero. The
        // AC quantiser is the wrong function to assert here: its clamp to the 12-bit signed token
        // range caps the value at 2047, and the DC never reaches it. That clamp is deliberate --
        // an over-range AC magnitude saturates in `esc` and only loses detail, whereas an
        // over-sized ceiling desynchronises the dock's decoder outright.
        let (y, _, _) = haar::colour(1023, 1023, 1023);
        assert_eq!(
            haar::quantize_dc_round(0, haar::transform(&[y; haar::BLOCK])[0]),
            4092
        );
    }

    /// The same quantised blocks encode to different bytes at the two depths.
    ///
    /// This is the whole of the HDR difference on this wire, so it is worth a test that would fail
    /// if the depth ever stopped reaching the entropy coder: a DC of 4092 saturates to category
    /// 10's largest value at 8 bits and survives intact at 10.
    #[test]
    fn haar_strip_encoding_follows_the_depth() -> Result {
        use video::haar::{self, Depth};
        let white = haar::colour(1023, 1023, 1023).0;
        let plane = [white; haar::PIXELS];
        let zero = [0i32; haar::PIXELS];
        let mut blocks = KVec::new();
        for _ in 0..16 {
            blocks.push(haar::colour_block(&zero, &zero, &plane), GFP_KERNEL)?;
        }
        let geometry = haar::RIDGE_GEOMETRY;
        let eight = haar::colour_strip(geometry, &blocks, 0, 0)?;
        let ten = haar::colour_strip(geometry.with_depth(Depth::Ten), &blocks, 0, 0)?;
        assert_ne!(eight[..], ten[..]);
        // Saturating at the lower ceiling costs bits, so the 8-bit encoding is the shorter one.
        assert!(eight.len() <= ten.len());
        Ok(())
    }

    #[test]
    fn haar_chroma_last_is_exact() {
        use video::haar::{chroma_last, COEFFS};
        let mut q = [0i32; COEFFS];
        assert_eq!(chroma_last(&q), 0);
        for exact in [1usize, 2, 3, 4, 7, 8, 11, 15, 16, 27, 31, 32, 48, 62, 63] {
            q.fill(0);
            q[exact] = 1;
            assert_eq!(chroma_last(&q), exact);
        }
    }
}
