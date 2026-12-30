//! Bullet time spreads out a floating workspace's windows, so that none hides another and each
//! has room for its letter: where they all go (`slots`), and how each gets there and back
//! (`Spread`). Generic over the window type, so it's unit-tested without Wayland.
//!
//! Windows that don't overlap stay exactly where they are. Otherwise they are set out in rows or
//! columns, in the order they already sit in, each as big as it can be and never bigger than it
//! is, picking whichever arrangement shrinks and moves them least.

use crate::{anim::Tween, motion};

/// x, y, width and height, in logical pixels.
pub type Area = [f64; 4];

/// How far each window is moved about its centre, across and down, and how big it's drawn.
pub type Shift = [f64; 3];

/// Where it is, at its own size.
const STILL: Shift = [0.0, 0.0, 1.0];
/// Between windows once they are spread, room for the ring round the chosen one.
const GAP: f64 = 24.0;
/// Windows touching or crossing by no more than this aren't in each other's way.
const TOUCHING: f64 = 2.0;
/// Up to this many windows every way of breaking them into lines is tried; past it, even lines.
const TRY_ALL: usize = 8;
/// What moving a window right across the area costs, against shrinking it.
const TRAVEL_COST: f64 = 0.25;

fn centre(r: &Area) -> (f64, f64) {
    (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
}

fn overlap(a: &Area, b: &Area) -> bool {
    let across = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let down = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    across > TOUCHING && down > TOUCHING
}

/// Across for down, and back again: columns are rows seen this way.
fn turned(r: &Area) -> Area {
    [r[1], r[0], r[3], r[2]]
}

/// Where each of `windows` goes in `area` for none to cover another. Windows in the same place
/// go in the order they're given.
pub fn slots(area: Area, windows: &[Area]) -> Vec<Area> {
    let clear = windows
        .iter()
        .enumerate()
        .all(|(i, a)| windows[i + 1..].iter().all(|b| !overlap(a, b)));
    if clear {
        return windows.to_vec();
    }
    let sideways: Vec<Area> = windows.iter().map(turned).collect();
    let rows = best_rows(area, windows);
    let columns = best_rows(turned(&area), &sideways);
    if columns.0 > rows.0 {
        columns.1.iter().map(turned).collect()
    } else {
        rows.1
    }
}

/// The best way to set `windows` out in rows, and how good it is: higher is better.
fn best_rows(area: Area, windows: &[Area]) -> (f64, Vec<Area>) {
    let mut order: Vec<usize> = (0..windows.len()).collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (centre(&windows[a]), centre(&windows[b]));
        a.1.total_cmp(&b.1).then(a.0.total_cmp(&b.0))
    });
    let mut best = (f64::NEG_INFINITY, windows.to_vec());
    for lines in line_breaks(windows.len()) {
        let mut rows: Vec<Vec<usize>> = Vec::new();
        let mut rest = order.as_slice();
        for length in lines {
            let (row, after) = rest.split_at(length);
            let mut row = row.to_vec();
            row.sort_by(|&a, &b| centre(&windows[a]).0.total_cmp(&centre(&windows[b]).0));
            rows.push(row);
            rest = after;
        }
        let set_out = set_out_rows(area, windows, &rows);
        let score = score(area, windows, &set_out);
        if score > best.0 {
            best = (score, set_out);
        }
    }
    best
}

/// Ways to break `count` windows into lines, as each line's length.
fn line_breaks(count: usize) -> Vec<Vec<usize>> {
    if count > TRY_ALL {
        return (1..=count)
            .map(|lines| {
                (0..lines)
                    .map(|line| (line + 1) * count / lines - line * count / lines)
                    .collect()
            })
            .collect();
    }
    // Each bit says whether a line ends after that window.
    (0..1usize << (count - 1))
        .map(|ends| {
            let mut lines = vec![1];
            for after in 0..count - 1 {
                if ends & (1 << after) != 0 {
                    lines.push(1);
                } else if let Some(line) = lines.last_mut() {
                    *line += 1;
                }
            }
            lines
        })
        .collect()
}

/// `windows` in `rows`, each row as tall as its windows allow it to be and the whole centred.
fn set_out_rows(area: Area, windows: &[Area], rows: &[Vec<usize>]) -> Vec<Area> {
    let gaps = |count: usize| GAP * count.saturating_sub(1) as f64;
    // Never bigger than it is: a row's height only bounds a window taller than the row.
    let scale = |index: usize, height: f64| (height / windows[index][3]).min(1.0);
    let mut heights: Vec<f64> = rows
        .iter()
        .map(|row| {
            let room = (area[2] - gaps(row.len())).max(1.0);
            let width = |height: f64| {
                row.iter()
                    .map(|&index| windows[index][2] * scale(index, height))
                    .sum::<f64>()
            };
            let tallest = row
                .iter()
                .fold(1.0, |h: f64, &index| h.max(windows[index][3]));
            if width(tallest) <= room {
                return tallest;
            }
            // The width only grows with the height, so halving closes in on the one that fits.
            let (mut fits, mut too_tall) = (0.0, tallest);
            for _ in 0..24 {
                let middle = (fits + too_tall) / 2.0;
                if width(middle) <= room {
                    fits = middle;
                } else {
                    too_tall = middle;
                }
            }
            fits
        })
        .collect();
    let room = (area[3] - gaps(rows.len())).max(1.0);
    let squeeze = (room / heights.iter().sum::<f64>()).min(1.0);
    heights.iter_mut().for_each(|height| *height *= squeeze);

    let mut set_out = windows.to_vec();
    let mut y = area[1] + (area[3] - heights.iter().sum::<f64>() - gaps(rows.len())) / 2.0;
    for (row, &height) in rows.iter().zip(&heights) {
        let width: f64 = row
            .iter()
            .map(|&index| windows[index][2] * scale(index, height))
            .sum();
        let mut x = area[0] + (area[2] - width - gaps(row.len())) / 2.0;
        for &index in row {
            let k = scale(index, height);
            let (w, h) = (windows[index][2] * k, windows[index][3] * k);
            set_out[index] = [x, y + (height - h) / 2.0, w, h];
            x += w + GAP;
        }
        y += height + GAP;
    }
    set_out
}

/// How good `set_out` is: windows kept near their own size, and near where they were. The bigger
/// a window is the more it counts, so a maximised one isn't shrunk smaller than those it hid.
fn score(area: Area, windows: &[Area], set_out: &[Area]) -> f64 {
    let across = area[2].hypot(area[3]).max(1.0);
    windows
        .iter()
        .zip(set_out)
        .map(|(was, now)| {
            let ((ax, ay), (bx, by)) = (centre(was), centre(now));
            let shrunk = (now[2] / was[2]).ln();
            was[2] * was[3] * (shrunk - TRAVEL_COST * (bx - ax).hypot(by - ay) / across)
        })
        .sum()
}

/// The way from `was` to `slot`, about the centre.
pub fn shift(was: &Area, slot: &Area) -> Shift {
    let ((ax, ay), (bx, by)) = (centre(was), centre(slot));
    [bx - ax, by - ay, slot[2] / was[2].max(1.0)]
}

/// How far each window is spread, while bullet time is open or closing. The zoom carries them out
/// and back, so on its own this only moves when the windows change with bullet time open: one
/// closing, or going to another workspace.
#[derive(Debug)]
pub struct Spread<T> {
    shifts: Vec<(T, Tween<3>)>,
    open: bool,
}

impl<T> Default for Spread<T> {
    fn default() -> Self {
        Self {
            shifts: Vec::new(),
            open: false,
        }
    }
}

impl<T: PartialEq> Spread<T> {
    /// Every window that is spread, and how far. Any other goes back to where it is.
    pub fn set(&mut self, spread: Vec<(T, Shift)>, now: f64, duration: f64) {
        for (window, tween) in &mut self.shifts {
            if !spread.iter().any(|(kept, _)| kept == window) {
                tween.retarget(STILL, now, duration, motion::HYPR);
            }
        }
        self.shifts
            .retain(|(_, tween)| tween.to != STILL || !tween.done(now));
        for (window, to) in spread {
            match self.shifts.iter_mut().find(|(known, _)| *known == window) {
                Some((_, tween)) => tween.retarget(to, now, duration, motion::HYPR),
                None => {
                    let mut tween = Tween::at_rest(if self.open { STILL } else { to });
                    tween.retarget(to, now, duration, motion::HYPR);
                    self.shifts.push((window, tween));
                }
            }
        }
        self.open = true;
    }

    /// Bullet time has closed.
    pub fn clear(&mut self) {
        self.shifts.clear();
        self.open = false;
    }

    /// How far `window` is spread, when it is.
    pub fn of(&self, window: &T, now: f64) -> Option<Shift> {
        self.shifts
            .iter()
            .find(|(known, _)| known == window)
            .map(|(_, tween)| tween.value(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Area = [10.0, 50.0, 1516.0, 900.0];

    fn check(windows: &[Area]) -> Vec<Area> {
        let set_out = slots(AREA, windows);
        for (i, a) in set_out.iter().enumerate() {
            assert!(
                a[0] >= AREA[0] - 0.1
                    && a[1] >= AREA[1] - 0.1
                    && a[0] + a[2] <= AREA[0] + AREA[2] + 0.1
                    && a[1] + a[3] <= AREA[1] + AREA[3] + 0.1,
                "{a:?} is inside"
            );
            assert!(a[2] <= windows[i][2] + 0.1, "never bigger than it is");
            let shape = |r: &Area| r[2] / r[3];
            assert!((shape(a) - shape(&windows[i])).abs() < 0.01, "same shape");
            for b in &set_out[i + 1..] {
                assert!(!overlap(a, b), "{a:?} covers {b:?}");
            }
        }
        set_out
    }

    #[test]
    fn windows_clear_of_each_other_stay_put() {
        let windows = [[20.0, 60.0, 500.0, 400.0], [600.0, 300.0, 700.0, 500.0]];
        assert_eq!(slots(AREA, &windows), windows);
        assert_eq!(slots(AREA, &windows[..1]), windows[..1]);
        assert!(slots(AREA, &[]).is_empty());
    }

    #[test]
    fn windows_hidden_behind_a_maximised_one_come_out_and_it_stays_the_biggest() {
        let set_out = check(&[
            AREA,
            [400.0, 250.0, 760.0, 480.0],
            [430.0, 280.0, 760.0, 480.0],
        ]);
        assert!(set_out[0][2] > set_out[1][2] && set_out[0][2] > set_out[2][2]);
        assert!(set_out[0][2] > AREA[2] / 2.0, "{set_out:?}");
    }

    #[test]
    fn any_number_of_windows_fits() {
        for count in 2..=14 {
            let step = |i: usize| i as f64 * 32.0;
            let cascade: Vec<Area> = (0..count)
                .map(|i| [50.0 + step(i), 60.0 + step(i % 8), 800.0, 560.0])
                .collect();
            check(&cascade);
            check(&vec![AREA; count]);
        }
    }

    #[test]
    fn windows_keep_the_side_they_were_on() {
        let set_out = check(&[[700.0, 100.0, 700.0, 700.0], [100.0, 100.0, 700.0, 700.0]]);
        assert!(set_out[1][0] < set_out[0][0]);
        let set_out = check(&[[100.0, 480.0, 1300.0, 400.0], [100.0, 60.0, 1300.0, 440.0]]);
        assert!(set_out[1][1] < set_out[0][1]);
    }

    #[test]
    fn a_window_leaving_goes_back_and_the_rest_glide() {
        let mut spread = Spread::default();
        spread.set(vec![("a", [100.0, 0.0, 0.5]), ("b", STILL)], 0.0, 1.0);
        // Opening, the zoom does the moving.
        assert_eq!(spread.of(&"a", 0.0), Some([100.0, 0.0, 0.5]));
        spread.set(vec![("c", [40.0, 0.0, 0.8])], 1.0, 1.0);
        assert_eq!(spread.of(&"a", 1.0), Some([100.0, 0.0, 0.5]));
        assert_eq!(spread.of(&"c", 1.0), Some(STILL));
        spread.set(vec![("c", [40.0, 0.0, 0.8])], 3.0, 1.0);
        assert_eq!(spread.of(&"a", 3.0), None);
        assert_eq!(spread.of(&"c", 3.0), Some([40.0, 0.0, 0.8]));
        spread.clear();
        assert_eq!(spread.of(&"c", 3.0), None);
    }
}
