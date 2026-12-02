use std::collections::HashMap;

use image::RgbaImage;

const MIN_OVERLAP: usize = 24;
const MIN_MATCHING_ROWS: usize = 6;
const MAX_HEIGHT: usize = 32_000;
const MAX_PIXELS: usize = 24_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Progress {
    Ready(usize),
    NoOverlap,
    Limit,
}

pub(super) struct Stitcher {
    width: usize,
    frame_height: usize,
    rows: Vec<u8>,
    previous: Vec<u64>,
    limit_reached: bool,
}

impl Stitcher {
    pub(super) fn new(width: usize, height: usize, pixels: &[u8]) -> Self {
        let mut stitcher = Self {
            width,
            frame_height: height,
            rows: Vec::with_capacity(pixels.len()),
            previous: row_signatures(pixels, width),
            limit_reached: false,
        };
        stitcher.append_rows(pixels, 0);
        stitcher
    }

    pub(super) fn update(&mut self, pixels: &[u8]) -> Progress {
        if self.limit_reached {
            return Progress::Limit;
        }
        let current = row_signatures(pixels, self.width);
        let height = self.rows.len() / (self.width * 4);
        if self.previous == current {
            return Progress::Ready(height);
        }
        let Some(shift) = matching_shift(&self.previous, &current) else {
            return Progress::NoOverlap;
        };
        if shift == 0 {
            return Progress::Ready(height);
        }
        let Ok(shift) = usize::try_from(shift) else {
            return Progress::NoOverlap;
        };
        let Some(seam) = matching_seam(&self.previous[shift..], &current) else {
            return Progress::NoOverlap;
        };
        let new_height = height + shift;
        if new_height > MAX_HEIGHT || new_height > MAX_PIXELS / self.width {
            self.limit_reached = true;
            return Progress::Limit;
        }

        // Replace the previous viewport below the seam with the newer view. This
        // also moves any fixed footer to the end, instead of repeating it.
        let keep_rows = height - self.frame_height + shift + seam;
        self.rows.truncate(keep_rows * self.width * 4);
        self.append_rows(pixels, seam);
        self.previous = current;
        Progress::Ready(new_height)
    }

    pub(super) fn finish(self) -> RgbaImage {
        let height = self.rows.len() / (self.width * 4);
        RgbaImage::from_raw(self.width as u32, height as u32, self.rows).unwrap()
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

fn row_signatures(pixels: &[u8], width: usize) -> Vec<u64> {
    let samples = width.min(96);
    // Sample across each row and ignore the outer edges, where borders and
    // scrollbars tend to stay in place as the content moves.
    let columns: Vec<_> = (1..=samples)
        .map(|index| 4 * (index * width / (samples + 1)))
        .collect();
    pixels
        .chunks_exact(width * 4)
        .rev()
        .map(|row| {
            columns.iter().fold(0xcbf29ce484222325_u64, |hash, &x| {
                let pixel = u32::from_le_bytes([row[x], row[x + 1], row[x + 2], 0]);
                (hash ^ u64::from(pixel)).wrapping_mul(0x100000001b3)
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

fn matching_shift(previous: &[u64], current: &[u64]) -> Option<isize> {
    let previous_indexes = unique_rows(previous);
    let center = previous.len() - 1;
    let max_shift = previous.len().saturating_sub(MIN_OVERLAP);
    let mut votes = vec![0; previous.len() * 2 - 1];
    for (row, index) in unique_rows(current) {
        if let (Some(index), Some(Some(old_index))) = (index, previous_indexes.get(&row))
            && old_index.abs_diff(index) <= max_shift
        {
            votes[center + old_index - index] += 1;
        }
    }
    let (index, &best) = votes.iter().enumerate().max_by_key(|(_, count)| *count)?;
    (best >= MIN_MATCHING_ROWS && votes.iter().filter(|&&count| count == best).count() == 1)
        .then_some(index as isize - center as isize)
}

fn matching_seam(previous: &[u64], current: &[u64]) -> Option<usize> {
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
    fn keeps_the_last_good_frame_until_overlap_returns() {
        let first = viewport(20, &[], &[]);
        let mut stitcher = Stitcher::new(WIDTH, HEIGHT, &first);
        assert_eq!(
            stitcher.update(&viewport(10, &[], &[])),
            Progress::NoOverlap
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
}
