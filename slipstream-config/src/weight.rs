//! The Featherweight score, which Settings' About page shows: how light a desktop is in real use.
//! Three things count equally: the space it takes once installed, the memory it uses once you're
//! logged in, and how much of one processor core it keeps busy while nobody touches it. Each is put
//! on a 0–100 scale, and lower is lighter.
//!
//! Every desktop is measured the same way, Slipstream included: installed complete on the same
//! Arch Linux system, then logged in on the same virtual machine and left alone (the weigh
//! workflow, `scripts/weigh-install` and `scripts/weigh-session`). The figures are taken again
//! before each release.

/// One desktop's figures.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Desktop {
    pub name: &'static str,
    /// Packages it adds when installed, counting what those depend on.
    pub packages: u32,
    /// Megabytes it adds on disk.
    pub disk_mb: f64,
    /// Megabytes of memory used by what it starts once logged in.
    pub memory_mb: f64,
    /// Percent of one of the measuring machine's processors it keeps busy at rest.
    pub processor: f64,
}

impl Desktop {
    pub fn score(&self) -> f64 {
        score(self.disk_mb, self.memory_mb, self.processor)
    }
}

const fn desktop(
    name: &'static str,
    packages: u32,
    disk_mb: f64,
    memory_mb: f64,
    processor: f64,
) -> Desktop {
    Desktop {
        name,
        packages,
        disk_mb,
        memory_mb,
        processor,
    }
}

/// Slipstream as it comes, with the living wallpaper moving, which the other desktops don't have:
/// the difference from the still figure is what the living wallpaper costs.
pub const SLIPSTREAM: Desktop = desktop("Slipstream", 103, 293.0, 147.0, 6.3);
/// Slipstream with a still picture behind the windows, as every other desktop here is measured:
/// the like-for-like comparison, and the score Settings leads with.
pub const SLIPSTREAM_STILL: Desktop = desktop("Slipstream, still picture", 103, 293.0, 146.0, 0.8);

/// The desktops Slipstream is weighed against, each complete: with a bar, launcher,
/// notifications, lock screen and portals where it doesn't have its own.
pub const OTHERS: [Desktop; 7] = [
    desktop("sway", 134, 418.0, 84.0, 0.6),
    desktop("Xfce", 124, 325.0, 222.0, 0.1),
    desktop("Hyprland", 162, 592.0, 216.0, 0.1),
    desktop("niri", 269, 825.0, 184.0, 0.1),
    desktop("GNOME", 508, 1914.0, 558.0, 0.8),
    desktop("KDE Plasma", 498, 2725.0, 897.0, 1.1),
    desktop("COSMIC", 241, 2876.0, 940.0, 0.3),
];

/// One figure's share of the score: the values that score 0 and 100.
struct Part {
    low: f64,
    high: f64,
}

impl Part {
    /// 0–100 on a log scale, so halving a figure counts the same anywhere along it.
    fn scale(&self, value: f64) -> f64 {
        let at = (value / self.low).ln() / (self.high / self.low).ln();
        100.0 * at.clamp(0.0, 1.0)
    }
}

const DISK: Part = Part {
    low: 100.0,
    high: 5000.0,
};
const MEMORY: Part = Part {
    low: 25.0,
    high: 2000.0,
};
/// A share of one processor core: 0.1% is about the smallest difference a five-minute measurement
/// reliably tells apart, so even the quietest desktops are told apart, and a whole core kept busy while
/// nothing happens is the most a desktop at rest can cost.
const AT_REST: Part = Part {
    low: 0.1,
    high: 100.0,
};

/// The score from 0 (lightest) to 100, for `processor` percent of one measuring processor.
pub fn score(disk_mb: f64, memory_mb: f64, processor: f64) -> f64 {
    (DISK.scale(disk_mb) + MEMORY.scale(memory_mb) + AT_REST.scale(processor)) / 3.0
}

/// Where a score of `ours` places among the others: 1 is the lightest.
pub fn place(ours: f64) -> usize {
    1 + OTHERS.iter().filter(|other| other.score() < ours).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slipstream_scores_about_43_and_about_33_with_a_still_picture() {
        assert!(
            (SLIPSTREAM.score() - 42.6).abs() < 0.5,
            "{}",
            SLIPSTREAM.score()
        );
        assert!(
            (SLIPSTREAM_STILL.score() - 32.6).abs() < 0.5,
            "{}",
            SLIPSTREAM_STILL.score()
        );
    }

    #[test]
    fn the_desktops_come_out_lightest_first() {
        let mut all: Vec<(&str, f64)> = OTHERS.iter().map(|d| (d.name, d.score())).collect();
        all.push((SLIPSTREAM.name, SLIPSTREAM.score()));
        all.sort_by(|a, b| a.1.total_cmp(&b.1));
        let names: Vec<&str> = all.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            [
                "Xfce",
                "sway",
                "Hyprland",
                "niri",
                "Slipstream",
                "GNOME",
                "COSMIC",
                "KDE Plasma",
            ]
        );
        assert_eq!(place(SLIPSTREAM.score()), 5);
        assert_eq!(place(SLIPSTREAM_STILL.score()), 4);
    }

    #[test]
    fn each_part_stays_between_0_and_100() {
        assert_eq!(score(50.0, 10.0, 0.05), 0.0);
        assert_eq!(score(9000.0, 5000.0, 800.0), 100.0);
        assert!((MEMORY.scale(223.6) - 50.0).abs() < 0.1);
    }
}
