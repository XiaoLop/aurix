use std::time::Duration;

use eframe::egui::Context;

use super::{ROW_STEP, VISIBLE_RESULTS};

const SHRINK_DELAY: f64 = 0.09;
const SELECTION_TIME: f64 = 0.10;

/// Geometry only: neither the list of candidates nor its hit targets are delayed.
#[derive(Default)]
pub(super) struct ListMotion {
    rows: usize,
    shrink: Option<(usize, f64)>,
    highlight: Option<Highlight>,
}

struct Highlight {
    from: f32,
    row: usize,
    start: f64,
}

impl Highlight {
    fn position(&self, now: f64) -> f32 {
        let t = ((now - self.start) / SELECTION_TIME).clamp(0., 1.) as f32;
        let end = self.row as f32;
        end + (self.from - end) * (1. - t).powi(3)
    }
}

impl ListMotion {
    pub fn rows(&mut self, ctx: &Context, count: usize, animate: bool) -> usize {
        let count = count.min(VISIBLE_RESULTS);
        if !animate || count == 0 {
            self.highlight = None;
        }
        if animate && count < self.rows {
            let now = ctx.input(|i| i.time);
            let due = match self.shrink {
                Some((pending, due)) if pending == count => due,
                _ => now + SHRINK_DELAY,
            };
            if now < due {
                self.shrink = Some((count, due));
                crate::request_repaint_in(ctx, Duration::from_secs_f64(due - now));
                return self.rows;
            }
        }
        self.shrink = None;
        self.rows = count;
        count
    }

    pub fn highlight_y(&mut self, ctx: &Context, row: usize, animate: bool) -> f32 {
        let now = ctx.input(|i| i.time);
        let highlight = self.highlight.get_or_insert(Highlight {
            from: row as f32,
            row,
            start: now,
        });
        let position = highlight.position(now);
        if !animate || (position - row as f32).abs() > 1.5 {
            // Wrap-around, jumps and page changes shouldn't sweep over unrelated results.
            highlight.from = row as f32;
            highlight.row = row;
            return row as f32 * ROW_STEP;
        }
        if highlight.row != row {
            highlight.from = position;
            highlight.row = row;
            highlight.start = now;
        }
        if position != row as f32 {
            ctx.request_repaint();
        }
        position * ROW_STEP
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::RawInput;

    #[test]
    fn growth_is_immediate_and_shrink_waits_only_for_a_stable_target() {
        let ctx = Context::default();
        let mut motion = ListMotion::default();
        for (time, count, animated, expected) in [
            (0., 12, true, 4),
            (0.01, 2, true, 4),
            (0.05, 3, true, 4),
            (0.11, 3, true, 4),
            (0.15, 3, true, 3),
            (0.16, 4, true, 4),
            (0.17, 1, true, 4),
            (0.18, 4, true, 4),
            (0.30, 1, true, 4),
            (0.31, 0, false, 0),
        ] {
            let _ = ctx.run(
                RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ctx| {
                    assert_eq!(motion.rows(ctx, count, animated), expected);
                },
            );
        }
    }

    #[test]
    fn highlight_follows_a_new_key_and_snaps_across_pages_or_in_reduced_motion() {
        let ctx = Context::default();
        let mut motion = ListMotion::default();
        let mut row_y = |time, row, animate| {
            let mut y = 0.;
            let _ = ctx.run(
                RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ctx| {
                    y = motion.highlight_y(ctx, row, animate);
                },
            );
            y
        };
        assert_eq!(row_y(0., 0, true), 0.);
        assert_eq!(row_y(0.01, 1, true), 0.);
        let turning = row_y(0.05, 0, true);
        assert!(turning > 0. && turning < ROW_STEP);
        assert!(row_y(0.06, 0, true) < turning);
        assert_eq!(row_y(0.07, 3, true), 3. * ROW_STEP);
        assert_eq!(row_y(0.08, 2, false), 2. * ROW_STEP);
    }
}
