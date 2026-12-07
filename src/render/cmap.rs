//! Intensity → terminal colour: a display window, then grayscale in truecolor or the xterm-256 gray ramp.

use ratatui::style::Color;

/// Which colours the terminal can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    TrueColor,
    Ansi256,
}

impl ColorMode {
    /// Truecolor when the terminal says so (COLORTERM, or a TERM known to support it); otherwise 256 colours.
    /// Apple Terminal and many ssh sessions don't advertise truecolor, and 24-bit escapes come out garbled there.
    pub fn detect() -> ColorMode {
        let ct = std::env::var("COLORTERM").unwrap_or_default().to_lowercase();
        let term = std::env::var("TERM").unwrap_or_default().to_lowercase();
        let prog = std::env::var("TERM_PROGRAM").unwrap_or_default();
        if ct == "truecolor" || ct == "24bit" {
            return ColorMode::TrueColor;
        }
        if prog == "Apple_Terminal" {
            return ColorMode::Ansi256;
        }
        if ["direct", "kitty", "alacritty", "wezterm", "ghostty", "foot"].iter().any(|t| term.contains(t))
            || ["iTerm.app", "WezTerm", "vscode", "ghostty"].contains(&prog.as_str())
        {
            ColorMode::TrueColor
        } else {
            ColorMode::Ansi256
        }
    }
}

/// Display window: values at or below `lo` are black, at or above `hi` white.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    pub lo: f32,
    pub hi: f32,
}

impl Window {
    pub fn center(&self) -> f32 {
        (self.lo + self.hi) / 2.0
    }

    pub fn width(&self) -> f32 {
        self.hi - self.lo
    }

    /// 0..=1, or None for NaN (drawn as background).
    #[inline]
    pub fn norm(&self, v: f32) -> Option<f32> {
        if v.is_nan() {
            return None;
        }
        let d = self.hi - self.lo;
        Some(if d > 0.0 {
            ((v - self.lo) / d).clamp(0.0, 1.0)
        } else if v > self.lo {
            1.0
        } else {
            0.0
        })
    }
}

/// Colour maps for intensities. Gray is the default; the others help with low-contrast structure, parametric maps
/// and (cool-warm) signed values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "tui", derive(clap::ValueEnum))]
pub enum Colormap {
    Gray,
    Hot,
    Inferno,
    Viridis,
    #[cfg_attr(feature = "tui", value(name = "cool-warm"))]
    CoolWarm,
}

impl Colormap {
    pub const ALL: [Colormap; 5] =
        [Colormap::Gray, Colormap::Hot, Colormap::Inferno, Colormap::Viridis, Colormap::CoolWarm];

    pub fn name(self) -> &'static str {
        match self {
            Colormap::Gray => "gray",
            Colormap::Hot => "hot",
            Colormap::Inferno => "inferno",
            Colormap::Viridis => "viridis",
            Colormap::CoolWarm => "cool-warm",
        }
    }

    pub fn next(self) -> Colormap {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Colormap {
        Self::ALL[(self as usize + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    /// RGB for a normalised value in 0..=1.
    pub fn rgb(self, n: f32) -> [u8; 3] {
        let n = n.clamp(0.0, 1.0) as f64;
        let to8 = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        match self {
            Colormap::Gray => {
                let g = to8(n);
                [g, g, g]
            }
            Colormap::Hot => [to8(3.0 * n), to8(3.0 * n - 1.0), to8(3.0 * n - 2.0)],
            Colormap::Inferno => poly(&INFERNO, n).map(to8),
            Colormap::Viridis => poly(&VIRIDIS, n).map(to8),
            Colormap::CoolWarm => {
                // Moreland-style diverging: blue -> light gray -> red
                let (a, b, f) = if n < 0.5 {
                    ([59.0, 76.0, 192.0], [221.0, 221.0, 221.0], n * 2.0)
                } else {
                    ([221.0, 221.0, 221.0], [180.0, 4.0, 38.0], n * 2.0 - 1.0)
                };
                std::array::from_fn(|i| (a[i] + (b[i] - a[i]) * f).round() as u8)
            }
        }
    }

    /// Outline colour for the overview box (distinct from the crosshair and the map).
    pub fn box_color(self) -> [u8; 3] {
        match self {
            Colormap::Hot | Colormap::Inferno => [235, 235, 235],
            _ => [255, 190, 40],
        }
    }

    /// The crosshair's colours in a pane of `plane`: its vertical line, then its horizontal one. Each line is where
    /// another plane cuts this one; with `linked` it is drawn in that plane's colour (`PLANE_RGB`), else both in
    /// `crosshair`.
    pub fn cross_colors(self, plane: crate::render::Plane, linked: bool) -> [[u8; 3]; 2] {
        if linked {
            let (ax, ay) = plane.axes();
            [PLANE_RGB[ax], PLANE_RGB[ay]]
        } else {
            [self.crosshair(); 2]
        }
    }

    /// A crosshair colour that stands out against this map.
    pub fn crosshair(self) -> [u8; 3] {
        match self {
            Colormap::Gray | Colormap::CoolWarm => [64, 210, 120],
            Colormap::Hot | Colormap::Inferno => [0, 200, 255],
            Colormap::Viridis => [255, 70, 70],
        }
    }
}

/// Each axis's colour (canonical x, y, z), which is also the colour of the plane it is the normal of: x (left–right,
/// sagittal) vermillion, y (front–back, coronal) bluish green, z (up–down, axial) blue. The diffusion direction
/// colours' red / green / blue, shifted towards the Okabe–Ito palette so that the x and y lines stay apart for
/// red–green colour blindness. With plane colours on (the default; `P` switches) they mark every axis: the crosshair
/// lines, the pane titles, the orientation letters, the coordinates and the gradient compass.
pub const PLANE_RGB: [[u8; 3]; 3] = [[230, 97, 40], [0, 170, 120], [60, 130, 230]];

/// Degree-6 polynomial fits of matplotlib's viridis and inferno (per channel, coefficients c0..c6).
const VIRIDIS: [[f64; 3]; 7] = [
    [0.2777273272234177, 0.005407344544966578, 0.3340998053353061],
    [0.1050930431085774, 1.404613529898575, 1.384590162594685],
    [-0.3308618287255563, 0.214847559468213, 0.09509516302823659],
    [-4.634230498983486, -5.799100973351585, -19.33244095627987],
    [6.228269936347081, 14.17993336680509, 56.69055260068105],
    [4.776384997670288, -13.74514537774601, -65.35303263337234],
    [-5.435455855934631, 4.645852612178535, 26.3124352495832],
];
const INFERNO: [[f64; 3]; 7] = [
    [0.0002189403691192265, 0.001651004631001012, -0.01948089843709184],
    [0.1065134194856116, 0.5639564367884091, 3.932712388889277],
    [11.60249308247187, -3.972853965665698, -15.9423941062914],
    [-41.70399613139459, 17.43639888205313, 44.35414519872813],
    [77.162935699427, -33.40235894210092, -81.80730925738993],
    [-71.31942824499214, 32.62606426397723, 73.20951985803202],
    [25.13112622477341, -12.24266895238567, -23.07032500287172],
];

fn poly(c: &[[f64; 3]; 7], t: f64) -> [f64; 3] {
    std::array::from_fn(|i| c.iter().rev().fold(0.0, |acc, k| acc * t + k[i]))
}

/// Terminal colour for an RGB triple.
#[inline]
pub fn term_color(rgb: [u8; 3], mode: ColorMode) -> Color {
    match mode {
        ColorMode::TrueColor => Color::Rgb(rgb[0], rgb[1], rgb[2]),
        ColorMode::Ansi256 => Color::Indexed(xterm256(rgb)),
    }
}

/// Nearest xterm-256 colour: the gray ramp for grays, else the 6×6×6 cube.
pub fn xterm256([r, g, b]: [u8; 3]) -> u8 {
    if r == g && g == b {
        // 16 = black, 232..=255 = 24 grays, 231 = white
        return match (r as f32 / 255.0 * 25.0).round() as u8 {
            0 => 16,
            25 => 231,
            k => 231 + k,
        };
    }
    let level = |v: u8| -> u8 {
        match v {
            0..48 => 0,
            48..115 => 1,
            _ => ((v - 35) / 40).min(5),
        }
    };
    16 + 36 * level(r) + 6 * level(g) + level(b)
}

/// Terminal colour of a normalised value under a colormap.
#[inline]
pub fn color(n: f32, map: Colormap, mode: ColorMode) -> Color {
    term_color(map.rgb(n), mode)
}
