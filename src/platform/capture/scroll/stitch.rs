use std::collections::HashMap;

use image::RgbaImage;

const MIN_OVERLAP: usize = 24;
const MIN_MATCHING_ROWS: usize = 6;
const MAX_HEIGHT: usize = 32_000;
const MAX_PIXELS: usize = 24_000_000;
const STRIP_POINTS: usize = 24;
const MAX_UNDO_STEPS: usize = 24;
const MAX_SEAM_GAP: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Progress {
    Ready(usize),
    ScrolledBack(usize),
    NoOverlap,
    Limit,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct PreviewMetrics {
    pub(super) total_height: usize,
    pub(super) visible_src_height: usize,
    pub(super) max_scroll_px: usize,
    pub(super) scroll_from_bottom_px: usize,
}

#[derive(Clone, PartialEq, Eq)]
struct FrameSignatures {
    hashes: Vec<u64>,
    strips: Vec<[u8; STRIP_POINTS * 3]>,
}

impl FrameSignatures {
    fn from_bgra_bottom_up(pixels: &[u8], width: usize) -> Self {
        let row_count = pixels.len() / (width * 4);
        let hash_cols = interior_columns(width, width.min(96));
        let strip_cols = interior_columns(width, STRIP_POINTS);
        let mut hashes = Vec::with_capacity(row_count);
        let mut strips = Vec::with_capacity(row_count);
        for row in pixels.chunks_exact(width * 4).rev() {
            hashes.push(hash_row(row, &hash_cols, false));
            strips.push(sample_strip(row, &strip_cols, false));
        }
        Self { hashes, strips }
    }

    fn from_rgba_top_down(pixels: &[u8], width: usize) -> Self {
        let row_count = pixels.len() / (width * 4);
        let hash_cols = interior_columns(width, width.min(96));
        let strip_cols = interior_columns(width, STRIP_POINTS);
        let mut hashes = Vec::with_capacity(row_count);
        let mut strips = Vec::with_capacity(row_count);
        for row in pixels.chunks_exact(width * 4) {
            hashes.push(hash_row(row, &hash_cols, true));
            strips.push(sample_strip(row, &strip_cols, true));
        }
        Self { hashes, strips }
    }
}

struct UndoEntry {
    keep_bytes: usize,
    replaced_tail: Vec<u8>,
    previous: FrameSignatures,
}

pub(super) struct Stitcher {
    width: usize,
    frame_height: usize,
    rows: Vec<u8>,
    previous: FrameSignatures,
    discarded_viewport: Option<Vec<u64>>,
    undo_stack: Vec<UndoEntry>,
    limit_reached: bool,
}

impl Stitcher {
    pub(super) fn new(width: usize, height: usize, pixels: &[u8]) -> Self {
        let mut stitcher = Self {
            width,
            frame_height: height,
            rows: Vec::with_capacity(pixels.len()),
            previous: FrameSignatures::from_bgra_bottom_up(pixels, width),
            discarded_viewport: None,
            undo_stack: Vec::new(),
            limit_reached: false,
        };
        stitcher.append_rows(pixels, 0);
        stitcher
    }

    pub(super) fn width(&self) -> usize {
        self.width
    }

    pub(super) fn height(&self) -> usize {
        self.rows.len() / (self.width * 4)
    }

    pub(super) fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub(super) fn undo(&mut self) -> Option<Progress> {
        let entry = self.undo_stack.pop()?;
        self.rows.truncate(entry.keep_bytes);
        self.rows.extend_from_slice(&entry.replaced_tail);
        let discarded = std::mem::replace(&mut self.previous, entry.previous);
        // A second undo still leaves the same viewport visible on screen.
        self.discarded_viewport.get_or_insert(discarded.hashes);
        self.limit_reached = false;
        Some(Progress::Ready(self.height()))
    }

    pub(super) fn update(&mut self, pixels: &[u8]) -> Progress {
        if self.limit_reached {
            return Progress::Limit;
        }
        let current = FrameSignatures::from_bgra_bottom_up(pixels, self.width);
        let height = self.height();
        if self.discarded_viewport.as_ref() == Some(&current.hashes) {
            return Progress::Ready(height);
        }
        self.discarded_viewport = None;
        if self.previous.hashes == current.hashes {
            return Progress::Ready(height);
        }

        if let Some((shift, seam)) = find_frame_match(&self.previous, &current) {
            if shift == 0 {
                return Progress::Ready(height);
            }
            if shift < 0 {
                return Progress::ScrolledBack(height);
            }
            let shift = shift as usize;
            let new_height = height + shift;
            if new_height > MAX_HEIGHT || new_height > MAX_PIXELS / self.width {
                self.limit_reached = true;
                return Progress::Limit;
            }

            // Replace the previous viewport below the seam with the newer view. This
            // also moves any fixed footer to the end, instead of repeating it.
            let keep_rows = height - self.frame_height + shift + seam;
            let keep_bytes = keep_rows * self.width * 4;
            let replaced_tail = self.rows[keep_bytes..].to_vec();
            let previous = std::mem::replace(&mut self.previous, current);
            if self.undo_stack.len() >= MAX_UNDO_STEPS {
                self.undo_stack.remove(0);
            }
            self.undo_stack.push(UndoEntry {
                keep_bytes,
                replaced_tail,
                previous,
            });
            self.rows.truncate(keep_bytes);
            self.append_rows(pixels, seam);
            return Progress::Ready(new_height);
        }

        if is_mostly_stationary(&self.previous.strips, &current.strips) {
            return Progress::Ready(height);
        }

        if self.matches_recent_history(&current) {
            return Progress::ScrolledBack(height);
        }

        Progress::NoOverlap
    }

    pub(super) fn finish(self) -> RgbaImage {
        let height = self.height();
        RgbaImage::from_raw(self.width as u32, height as u32, self.rows).unwrap()
    }

    pub(super) fn render_preview_bgra(
        &self,
        dest: &mut [u8],
        dest_stride_px: usize,
        x0: usize,
        y0: usize,
        box_w: usize,
        box_h: usize,
        scroll_from_bottom_px: usize,
    ) -> PreviewMetrics {
        let total_height = self.height().max(1);
        let src_w = self.width.max(1);
        let scale_w = box_w as f64;
        let scaled_total_h = ((total_height as f64 * scale_w) / src_w as f64)
            .round()
            .max(1.0) as usize;
        let visible_src_height = ((box_h as f64 * src_w as f64) / scale_w)
            .round()
            .clamp(1.0, total_height as f64) as usize;
        let max_scroll_px = total_height.saturating_sub(visible_src_height);
        let clamped_scroll = scroll_from_bottom_px.min(max_scroll_px);
        let src_y_end = total_height.saturating_sub(clamped_scroll);
        let src_y_start = src_y_end.saturating_sub(visible_src_height);
        let draw_h = scaled_total_h.min(box_h);
        let draw_top_pad = 0;

        for dy in 0..draw_h {
            let sy = if draw_h <= 1 {
                src_y_start
            } else {
                src_y_start + (dy * (src_y_end - src_y_start)) / draw_h
            }
            .min(total_height - 1);
            let src_row_offset = sy * self.width * 4;
            let dst_row_offset = ((y0 + draw_top_pad + dy) * dest_stride_px + x0) * 4;
            for dx in 0..box_w {
                let sx = ((dx * self.width) / box_w.max(1)).min(self.width - 1);
                let si = src_row_offset + sx * 4;
                let di = dst_row_offset + dx * 4;
                if di + 3 < dest.len() && si + 3 < self.rows.len() {
                    dest[di] = self.rows[si + 2];
                    dest[di + 1] = self.rows[si + 1];
                    dest[di + 2] = self.rows[si];
                    dest[di + 3] = 255;
                }
            }
        }

        PreviewMetrics {
            total_height,
            visible_src_height,
            max_scroll_px,
            scroll_from_bottom_px: clamped_scroll,
        }
    }

    fn matches_recent_history(&self, current: &FrameSignatures) -> bool {
        let height = self.height();
        if height <= self.frame_height {
            return false;
        }
        let tail_rows = height.min(self.frame_height * 3);
        let start_row = height - tail_rows;
        let stride = self.width * 4;
        let tail = FrameSignatures::from_rgba_top_down(&self.rows[start_row * stride..], self.width);
        let max_start = tail_rows.saturating_sub(self.frame_height);
        let step = (self.frame_height / 4).max(16);
        let mut y = 0;
        while y <= max_start {
            let window_hashes = &tail.hashes[y..y + self.frame_height];
            let window_strips = &tail.strips[y..y + self.frame_height];
            if matching_shift_exact(window_hashes, &current.hashes).is_some()
                || is_mostly_stationary(window_strips, &current.strips)
            {
                return true;
            }
            y += step;
        }
        false
    }

    fn append_rows(&mut self, pixels: &[u8], start: usize) {
        let stride = self.width * 4;
        let added_len = (self.frame_height - start) * stride;
        let old_len = self.rows.len();
        self.rows.resize(old_len + added_len, 255);
        for (source, target) in pixels[..added_len]
            .chunks_exact(stride)
            .rev()
            .zip(self.rows[old_len..].chunks_exact_mut(stride))
        {
            for (bgra, rgba) in source.chunks_exact(4).zip(target.chunks_exact_mut(4)) {
                rgba.copy_from_slice(&[bgra[2], bgra[1], bgra[0], 255]);
            }
        }
    }
}

fn interior_columns(width: usize, samples: usize) -> Vec<usize> {
    let samples = samples.max(1);
    (1..=samples)
        .map(|index| 4 * (index * width / (samples + 1)).min(width.saturating_sub(1)))
        .collect()
}

fn hash_row(row: &[u8], columns: &[usize], rgba: bool) -> u64 {
    columns.iter().fold(0xcbf29ce484222325_u64, |hash, &x| {
        let pixel = if rgba {
            u32::from_le_bytes([row[x + 2], row[x + 1], row[x], 0])
        } else {
            u32::from_le_bytes([row[x], row[x + 1], row[x + 2], 0])
        };
        (hash ^ u64::from(pixel)).wrapping_mul(0x100000001b3)
    })
}

fn sample_strip(row: &[u8], columns: &[usize], rgba: bool) -> [u8; STRIP_POINTS * 3] {
    let mut strip = [0_u8; STRIP_POINTS * 3];
    for (index, &x) in columns.iter().take(STRIP_POINTS).enumerate() {
        let out = index * 3;
        if rgba {
            strip[out] = row[x];
            strip[out + 1] = row[x + 1];
            strip[out + 2] = row[x + 2];
        } else {
            strip[out] = row[x + 2];
            strip[out + 1] = row[x + 1];
            strip[out + 2] = row[x];
        }
    }
    strip
}

fn quantized_hashes(strips: &[[u8; STRIP_POINTS * 3]]) -> Vec<u64> {
    strips
        .iter()
        .map(|strip| {
            strip.iter().fold(0xcbf29ce484222325_u64, |hash, &channel| {
                (hash ^ u64::from(channel >> 4)).wrapping_mul(0x100000001b3)
            })
        })
        .collect()
}

fn unique_rows(rows: &[u64]) -> HashMap<u64, Option<usize>> {
    let mut indexes = HashMap::with_capacity(rows.len());
    for (index, &row) in rows.iter().enumerate() {
        indexes
            .entry(row)
            .and_modify(|value| *value = None)
            .or_insert(Some(index));
    }
    indexes
}

fn find_frame_match(
    previous: &FrameSignatures,
    current: &FrameSignatures,
) -> Option<(isize, usize)> {
    // 1. Exact unique-row voting (excluding stationary shift == 0).
    for shift in candidate_shifts(&previous.hashes, &current.hashes) {
        if let Some(seam) = seam_for_shift(previous, current, shift) {
            return Some((shift, seam));
        }
    }

    // 2. Tolerant quantized voting fallback (handles ClearType / translucent / hover noise).
    let prev_q = quantized_hashes(&previous.strips);
    let curr_q = quantized_hashes(&current.strips);
    for shift in candidate_shifts(&prev_q, &curr_q) {
        if let Some(seam) = seam_for_shift(previous, current, shift) {
            return Some((shift, seam));
        }
    }

    None
}

fn candidate_shifts(previous: &[u64], current: &[u64]) -> Vec<isize> {
    let previous_indexes = unique_rows(previous);
    let center = previous.len() - 1;
    let max_shift = previous.len().saturating_sub(MIN_OVERLAP);
    let mut votes = vec![0_usize; previous.len() * 2 - 1];
    for (row, index) in unique_rows(current) {
        if let (Some(index), Some(Some(old_index))) = (index, previous_indexes.get(&row))
            && *old_index != index
            && old_index.abs_diff(index) <= max_shift
        {
            votes[center + old_index - index] += 1;
        }
    }

    let mut ranked: Vec<(usize, usize)> = votes
        .iter()
        .enumerate()
        .filter(|&(_, &count)| count >= MIN_MATCHING_ROWS)
        .map(|(idx, &count)| (idx, count))
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1));

    // Preserve unique-maximum strictness when only one top candidate exists, or return top few
    // distinct-shift candidates so matching_seam can validate the real overlap.
    if ranked.len() >= 2 && ranked[0].1 == ranked[1].1 {
        let top_count = ranked[0].1;
        let tied: Vec<_> = ranked
            .into_iter()
            .take_while(|&(_, count)| count == top_count)
            .take(3)
            .map(|(idx, _)| idx as isize - center as isize)
            .collect();
        return tied;
    }

    ranked
        .into_iter()
        .take(3)
        .map(|(idx, _)| idx as isize - center as isize)
        .collect()
}

fn matching_shift_exact(previous: &[u64], current: &[u64]) -> Option<isize> {
    match candidate_shifts(previous, current).as_slice() {
        [shift] => Some(*shift),
        _ => None,
    }
}

fn seam_for_shift(
    previous: &FrameSignatures,
    current: &FrameSignatures,
    shift: isize,
) -> Option<usize> {
    if shift > 0 {
        let s = shift as usize;
        matching_seam_exact(&previous.hashes[s..], &current.hashes)
            .or_else(|| matching_seam_tolerant(&previous.strips[s..], &current.strips))
    } else if shift < 0 {
        let s = (-shift) as usize;
        matching_seam_exact(&previous.hashes, &current.hashes[s..])
            .or_else(|| matching_seam_tolerant(&previous.strips, &current.strips[s..]))
    } else {
        None
    }
}

fn matching_seam_exact(previous: &[u64], current: &[u64]) -> Option<usize> {
    let (mut start, mut length) = (0, 0);
    let mut run = 0;
    for (index, (before, after)) in previous.iter().zip(current).enumerate() {
        if before == after {
            run += 1;
            if run > length {
                start = index + 1 - run;
                length = run;
            }
        } else {
            run = 0;
        }
    }
    (length >= MIN_OVERLAP).then_some(start + length / 2)
}

fn matching_seam_tolerant(
    previous: &[[u8; STRIP_POINTS * 3]],
    current: &[[u8; STRIP_POINTS * 3]],
) -> Option<usize> {
    let (mut best_start, mut best_span, mut best_matches) = (0, 0, 0);
    let mut run_start = 0;
    let mut run_matches = 0;
    let mut gap = 0;

    for (index, (before, after)) in previous.iter().zip(current).enumerate() {
        if rows_similar(before, after) {
            if run_matches == 0 {
                run_start = index;
            }
            run_matches += 1;
            gap = 0;
            let span = index + 1 - run_start;
            if run_matches > best_matches {
                best_start = run_start;
                best_span = span;
                best_matches = run_matches;
            }
        } else if run_matches > 0 && gap < MAX_SEAM_GAP {
            gap += 1;
        } else {
            run_matches = 0;
            gap = 0;
        }
    }

    (best_matches >= MIN_OVERLAP && best_matches * 10 >= best_span.max(1) * 8)
        .then_some(best_start + best_span / 2)
}

fn rows_similar(a: &[u8; STRIP_POINTS * 3], b: &[u8; STRIP_POINTS * 3]) -> bool {
    let mut matched = 0_usize;
    let mut total_diff = 0_usize;
    for (ca, cb) in a.chunks_exact(3).zip(b.chunks_exact(3)) {
        let diff = ca[0].abs_diff(cb[0]).max(ca[1].abs_diff(cb[1])).max(ca[2].abs_diff(cb[2]));
        total_diff += usize::from(diff);
        if diff <= 10 {
            matched += 1;
        }
    }
    matched >= (STRIP_POINTS * 4) / 5 && total_diff <= STRIP_POINTS * 12
}

fn is_mostly_stationary(
    previous: &[[u8; STRIP_POINTS * 3]],
    current: &[[u8; STRIP_POINTS * 3]],
) -> bool {
    let total = previous.len().min(current.len());
    if total == 0 {
        return false;
    }
    let same = previous
        .iter()
        .zip(current)
        .filter(|(a, b)| rows_similar(a, b))
        .count();
    same * 10 >= total * 8
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 32;
    const HEIGHT: usize = 80;

    fn viewport(start: usize, header: &[usize], footer: &[usize]) -> Vec<u8> {
        let content = HEIGHT - header.len() - footer.len();
        let rows: Vec<_> = header
            .iter()
            .copied()
            .chain(start..start + content)
            .chain(footer.iter().copied())
            .collect();
        rows.into_iter()
            .rev()
            .flat_map(|row| {
                let [red, green, ..] = row.to_le_bytes();
                [19, green, red, 0].repeat(WIDTH)
            })
            .collect()
    }

    fn row_ids(image: &RgbaImage) -> Vec<usize> {
        image
            .rows()
            .map(|mut row| {
                let [red, green, blue, alpha] = row.next().unwrap().0;
                assert_eq!((blue, alpha), (19, 255));
                usize::from(u16::from_le_bytes([red, green]))
            })
            .collect()
    }

    #[test]
    fn stitches_multiple_viewports_and_ignores_stationary_frames() {
        let first = viewport(0, &[], &[]);
        let mut stitcher = Stitcher::new(WIDTH, HEIGHT, &first);
        assert_eq!(stitcher.update(&first), Progress::Ready(80));
        assert_eq!(
            stitcher.update(&viewport(32, &[], &[])),
            Progress::Ready(112)
        );
        assert_eq!(
            stitcher.update(&viewport(53, &[], &[])),
            Progress::Ready(133)
        );
        assert_eq!(row_ids(&stitcher.finish()), (0..133).collect::<Vec<_>>());
    }

    #[test]
    fn keeps_the_header_and_footer_once_across_the_stitch() {
        let header: Vec<_> = (500..506).collect();
        let footer: Vec<_> = (700..710).collect();
        let first = viewport(0, &header, &footer);
        let mut stitcher = Stitcher::new(WIDTH, HEIGHT, &first);
        assert_eq!(
            stitcher.update(&viewport(28, &header, &footer)),
            Progress::Ready(108)
        );
        assert_eq!(
            stitcher.update(&viewport(50, &header, &footer)),
            Progress::Ready(130)
        );
        let expected: Vec<_> = header.into_iter().chain(0..114).chain(footer).collect();
        assert_eq!(row_ids(&stitcher.finish()), expected);
    }

    #[test]
    fn keeps_stitching_even_when_sticky_header_and_footer_outnumber_scrolling_rows() {
        let header: Vec<_> = (500..525).collect();
        let footer: Vec<_> = (700..725).collect();
        let first = viewport(0, &header, &footer);
        let mut stitcher = Stitcher::new(WIDTH, HEIGHT, &first);
        // Only 30 scrolling rows with a 6-row shift -> 24 overlapping scrolling rows vs 50 fixed rows.
        assert_eq!(
            stitcher.update(&viewport(6, &header, &footer)),
            Progress::Ready(86)
        );
        let expected: Vec<_> = header.into_iter().chain(0..36).chain(footer).collect();
        assert_eq!(row_ids(&stitcher.finish()), expected);
    }

    #[test]
    fn distinguishes_upward_rollback_from_no_overlap_and_recovers() {
        let first = viewport(20, &[], &[]);
        let mut stitcher = Stitcher::new(WIDTH, HEIGHT, &first);
        assert_eq!(
            stitcher.update(&viewport(10, &[], &[])),
            Progress::ScrolledBack(80)
        );
        assert_eq!(
            stitcher.update(&viewport(85, &[], &[])),
            Progress::NoOverlap
        );
        assert_eq!(
            stitcher.update(&viewport(230, &[], &[])),
            Progress::NoOverlap
        );
        assert_eq!(
            stitcher.update(&viewport(60, &[], &[])),
            Progress::Ready(120)
        );
        assert_eq!(row_ids(&stitcher.finish()), (20..140).collect::<Vec<_>>());
    }

    #[test]
    fn keeps_stitching_after_a_frame_with_no_matching_history() {
        let first = viewport(0, &[], &[]);
        let mut stitcher = Stitcher::new(WIDTH, HEIGHT, &first);
        assert_eq!(
            stitcher.update(&viewport(32, &[], &[])),
            Progress::Ready(112)
        );

        let unrelated = [235, 240, 230, 0].repeat(WIDTH * HEIGHT);
        assert_eq!(stitcher.update(&unrelated), Progress::NoOverlap);
        assert_eq!(stitcher.height(), 112);
        assert_eq!(
            stitcher.update(&viewport(53, &[], &[])),
            Progress::Ready(133)
        );
        assert_eq!(row_ids(&stitcher.finish()), (0..133).collect::<Vec<_>>());
    }

    #[test]
    fn tolerates_minor_hover_or_caret_noise_inside_overlap() {
        let first = viewport(0, &[], &[]);
        let mut stitcher = Stitcher::new(WIDTH, HEIGHT, &first);
        let mut second = viewport(30, &[], &[]);
        // Mutate a single row inside the overlap seam (bottom-up BGRA row index 25).
        let row_offset = 25 * WIDTH * 4;
        for px in second[row_offset..row_offset + WIDTH * 4].chunks_exact_mut(4) {
            px.copy_from_slice(&[200, 200, 200, 0]);
        }
        assert_eq!(stitcher.update(&second), Progress::Ready(110));
    }

    #[test]
    fn undo_restores_previous_height_and_footer() {
        let header: Vec<_> = (500..504).collect();
        let footer: Vec<_> = (700..706).collect();
        let first = viewport(0, &header, &footer);
        let mut stitcher = Stitcher::new(WIDTH, HEIGHT, &first);
        assert!(!stitcher.can_undo());
        assert_eq!(
            stitcher.update(&viewport(28, &header, &footer)),
            Progress::Ready(108)
        );
        assert!(stitcher.can_undo());
        assert_eq!(stitcher.undo(), Some(Progress::Ready(80)));
        assert!(!stitcher.can_undo());
        let expected: Vec<_> = header.into_iter().chain(0..70).chain(footer).collect();
        assert_eq!(row_ids(&stitcher.finish()), expected);
    }

    #[test]
    fn sampling_the_same_viewport_after_undo_does_not_restore_discarded_rows() {
        let first = viewport(0, &[], &[]);
        let second = viewport(30, &[], &[]);
        let third = viewport(50, &[], &[]);
        let mut stitcher = Stitcher::new(WIDTH, HEIGHT, &first);
        assert_eq!(stitcher.update(&second), Progress::Ready(110));
        assert_eq!(stitcher.update(&third), Progress::Ready(130));

        assert_eq!(stitcher.undo(), Some(Progress::Ready(110)));
        assert_eq!(stitcher.update(&third), Progress::Ready(110));
        assert_eq!(stitcher.undo(), Some(Progress::Ready(80)));
        assert_eq!(stitcher.update(&third), Progress::Ready(80));
        assert_eq!(stitcher.update(&third), Progress::Ready(80));

        assert_eq!(stitcher.update(&first), Progress::Ready(80));
        assert_eq!(stitcher.update(&second), Progress::Ready(110));
        assert_eq!(row_ids(&stitcher.finish()), (0..110).collect::<Vec<_>>());
    }
}
