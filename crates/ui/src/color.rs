//! Material color: a small port of material-color-utilities (HCT = CAM16 hue/chroma + CIELAB L* tone) and the
//! light/dark schemes App Hub draws with (ADR 0010, `docs/claude/ui-design.md`).
//!
//! Ported from material-color-utilities (Copyright 2021 Google LLC, Apache License 2.0): `ColorUtils`, `Cam16`,
//! `ViewingConditions` and the 2021 HCT solver loop; scheme tones follow `color_spec_2025` (TonalSpot). Pure Rust,
//! no unsafe, never panics (all inputs are clamped).

use crate::math::{atan2, exp, ln, pow, sin_cos};
use std::f64::consts::PI;
use std::sync::OnceLock;

/// 0xAARRGGBB.
pub type Argb = u32;

// ---------------------------------------------------------------------------------------------------------------
// Color utilities

const SRGB_TO_XYZ: [[f64; 3]; 3] = [
    [0.41233895, 0.35762064, 0.18051042],
    [0.2126, 0.7152, 0.0722],
    [0.01932141, 0.11916382, 0.95034478],
];
const XYZ_TO_SRGB: [[f64; 3]; 3] = [
    [3.2413774792388685, -1.5376652402851851, -0.49885366846268053],
    [-0.9691452513005321, 1.8758853451067872, 0.04156585616912061],
    [0.05562093689691305, -0.20395524564742123, 1.0571799111220335],
];
const WHITE_POINT_D65: [f64; 3] = [95.047, 100.0, 108.883];

fn channel(argb: Argb, shift: u32) -> u8 {
    ((argb >> shift) & 0xFF) as u8
}

/// 0..255 sRGB channel to linear 0..100.
fn linearized(c: u8) -> f64 {
    let n = c as f64 / 255.0;
    if n <= 0.040449936 {
        n / 12.92 * 100.0
    } else {
        pow((n + 0.055) / 1.055, 2.4) * 100.0
    }
}

/// Linear 0..100 to a 0..255 sRGB channel (clamped).
fn delinearized(l: f64) -> u8 {
    let n = l / 100.0;
    let d = if n <= 0.0031308 {
        n * 12.92
    } else {
        1.055 * pow(n, 1.0 / 2.4) - 0.055
    };
    let v = (d * 255.0).round();
    if v.is_finite() { v.clamp(0.0, 255.0) as u8 } else { 0 }
}

/// Opaque color from 0..255 channels.
pub const fn from_rgb(r: u8, g: u8, b: u8) -> Argb {
    0xFF00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32
}

fn argb_from_linrgb(l: [f64; 3]) -> Argb {
    from_rgb(delinearized(l[0]), delinearized(l[1]), delinearized(l[2]))
}

fn xyz_from_argb(argb: Argb) -> [f64; 3] {
    let lin = [
        linearized(channel(argb, 16)),
        linearized(channel(argb, 8)),
        linearized(channel(argb, 0)),
    ];
    mul(&SRGB_TO_XYZ, lin)
}

fn argb_from_xyz(xyz: [f64; 3]) -> Argb {
    argb_from_linrgb(mul(&XYZ_TO_SRGB, xyz))
}

fn mul(m: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

fn lab_f(t: f64) -> f64 {
    let e = 216.0 / 24389.0;
    let kappa = 24389.0 / 27.0;
    if t > e { t.cbrt() } else { (kappa * t + 16.0) / 116.0 }
}

fn lab_invf(ft: f64) -> f64 {
    let e = 216.0 / 24389.0;
    let kappa = 24389.0 / 27.0;
    let ft3 = ft * ft * ft;
    if ft3 > e { ft3 } else { (116.0 * ft - 16.0) / kappa }
}

/// CIELAB L* (0..100) from relative luminance Y (0..100).
pub fn lstar_from_y(y: f64) -> f64 {
    116.0 * lab_f(y / 100.0) - 16.0
}

/// Relative luminance Y (0..100) from L*.
pub fn y_from_lstar(lstar: f64) -> f64 {
    100.0 * lab_invf((lstar + 16.0) / 116.0)
}

/// Tone (L*) of a color.
pub fn tone_of(argb: Argb) -> f64 {
    lstar_from_y(xyz_from_argb(argb)[1])
}

fn argb_from_lstar(lstar: f64) -> Argb {
    let c = delinearized(y_from_lstar(lstar));
    from_rgb(c, c, c)
}

/// WCAG contrast ratio of two colors (1..21).
pub fn contrast(a: Argb, b: Argb) -> f64 {
    let (ya, yb) = (xyz_from_argb(a)[1], xyz_from_argb(b)[1]);
    let (hi, lo) = if ya > yb { (ya, yb) } else { (yb, ya) };
    (hi + 5.0) / (lo + 5.0)
}

fn sanitize_degrees(d: f64) -> f64 {
    let r = d % 360.0;
    if r < 0.0 { r + 360.0 } else { r }
}

// ---------------------------------------------------------------------------------------------------------------
// CAM16 (default viewing conditions: D65, adapting luminance from L* 50, average surround)

struct Viewing {
    n: f64,
    aw: f64,
    nbb: f64,
    ncb: f64,
    c: f64,
    nc: f64,
    rgb_d: [f64; 3],
    fl: f64,
    fl_root: f64,
    z: f64,
}

const CAT16: [[f64; 3]; 3] = [
    [0.401288, 0.650173, -0.051461],
    [-0.250268, 1.204414, 0.045854],
    [-0.002079, 0.048952, 0.953127],
];

fn viewing() -> &'static Viewing {
    static V: OnceLock<Viewing> = OnceLock::new();
    V.get_or_init(|| {
        let adapting = (200.0 / PI) * y_from_lstar(50.0) / 100.0;
        let background_lstar = 50.0;
        let surround = 2.0;
        let w = WHITE_POINT_D65;
        let rgb_w = mul(&CAT16, w);
        let f = 0.8 + surround / 10.0;
        let c = if f >= 0.9 {
            0.59 + (0.69 - 0.59) * ((f - 0.9) * 10.0)
        } else {
            0.525 + (0.59 - 0.525) * ((f - 0.8) * 10.0)
        };
        let d = (f * (1.0 - (1.0 / 3.6) * exp((-adapting - 42.0) / 92.0))).clamp(0.0, 1.0);
        let nc = f;
        let rgb_d = [
            d * (100.0 / rgb_w[0]) + 1.0 - d,
            d * (100.0 / rgb_w[1]) + 1.0 - d,
            d * (100.0 / rgb_w[2]) + 1.0 - d,
        ];
        let k = 1.0 / (5.0 * adapting + 1.0);
        let k4 = k * k * k * k;
        let k4f = 1.0 - k4;
        let fl = k4 * adapting + 0.1 * k4f * k4f * (5.0 * adapting).cbrt();
        let n = y_from_lstar(background_lstar) / w[1];
        let z = 1.48 + n.sqrt();
        let nbb = 0.725 / pow(n, 0.2);
        let ncb = nbb;
        let af = |i: usize| pow(fl * rgb_d[i] * rgb_w[i] / 100.0, 0.42);
        let a = |i: usize| 400.0 * af(i) / (af(i) + 27.13);
        let aw = (2.0 * a(0) + a(1) + 0.05 * a(2)) * nbb;
        Viewing {
            n,
            aw,
            nbb,
            ncb,
            c,
            nc,
            rgb_d,
            fl,
            fl_root: pow(fl, 0.25),
            z,
        }
    })
}

#[derive(Debug, Clone, Copy)]
struct Cam16 {
    hue: f64,
    chroma: f64,
    j: f64,
    jstar: f64,
    astar: f64,
    bstar: f64,
}

impl Cam16 {
    fn from_argb(argb: Argb) -> Cam16 {
        let v = viewing();
        let xyz = xyz_from_argb(argb);
        let rgb_c = mul(&CAT16, xyz);
        let adapt = |i: usize| {
            let d = v.rgb_d[i] * rgb_c[i];
            let af = pow(v.fl * d.abs() / 100.0, 0.42);
            d.signum() * 400.0 * af / (af + 27.13)
        };
        let (ra, ga, ba) = (adapt(0), adapt(1), adapt(2));
        let a = (11.0 * ra + -12.0 * ga + ba) / 11.0;
        let b = (ra + ga - 2.0 * ba) / 9.0;
        let u = (20.0 * ra + 20.0 * ga + 21.0 * ba) / 20.0;
        let p2 = (40.0 * ra + 20.0 * ga + ba) / 20.0;
        let hue = sanitize_degrees(atan2(b, a).to_degrees());
        let hue_rad = hue.to_radians();
        let ac = p2 * v.nbb;
        let j = 100.0 * pow((ac / v.aw).max(0.0), v.c * v.z);
        let hue_prime = if hue < 20.14 { hue + 360.0 } else { hue };
        let e_hue = 0.25 * (sin_cos(hue_prime.to_radians() + 2.0).1 + 3.8);
        let p1 = 50000.0 / 13.0 * e_hue * v.nc * v.ncb;
        let t = p1 * a.hypot(b) / (u + 0.305);
        let alpha = pow(t.max(0.0), 0.9) * pow(1.64 - pow(0.29, v.n), 0.73);
        let chroma = alpha * (j / 100.0).sqrt();
        Self::with(hue, chroma, j, hue_rad)
    }

    fn with(hue: f64, chroma: f64, j: f64, hue_rad: f64) -> Cam16 {
        let v = viewing();
        let m = chroma * v.fl_root;
        let jstar = (1.0 + 100.0 * 0.007) * j / (1.0 + 0.007 * j);
        let mstar = 1.0 / 0.0228 * ln(1.0 + 0.0228 * m);
        Cam16 {
            hue,
            chroma,
            j,
            jstar,
            astar: mstar * sin_cos(hue_rad).1,
            bstar: mstar * sin_cos(hue_rad).0,
        }
    }

    fn from_jch(j: f64, chroma: f64, hue: f64) -> Cam16 {
        Self::with(hue, chroma, j, hue.to_radians())
    }

    fn distance(&self, o: &Cam16) -> f64 {
        let (dj, da, db) = (self.jstar - o.jstar, self.astar - o.astar, self.bstar - o.bstar);
        1.41 * pow((dj * dj + da * da + db * db).sqrt(), 0.63)
    }

    /// sRGB of this CAM16 color (channels clipped).
    fn to_argb(self) -> Argb {
        let v = viewing();
        let alpha = if self.chroma == 0.0 || self.j == 0.0 {
            0.0
        } else {
            self.chroma / (self.j / 100.0).sqrt()
        };
        let t = pow(alpha / pow(1.64 - pow(0.29, v.n), 0.73), 1.0 / 0.9);
        let h_rad = self.hue.to_radians();
        let e_hue = 0.25 * (sin_cos(h_rad + 2.0).1 + 3.8);
        let ac = v.aw * pow(self.j / 100.0, 1.0 / v.c / v.z);
        let p1 = e_hue * (50000.0 / 13.0) * v.nc * v.ncb;
        let p2 = ac / v.nbb;
        let (h_sin, h_cos) = sin_cos(h_rad);
        let gamma = 23.0 * (p2 + 0.305) * t / (23.0 * p1 + 11.0 * t * h_cos + 108.0 * t * h_sin);
        let a = gamma * h_cos;
        let b = gamma * h_sin;
        let ra = (460.0 * p2 + 451.0 * a + 288.0 * b) / 1403.0;
        let ga = (460.0 * p2 - 891.0 * a - 261.0 * b) / 1403.0;
        let ba = (460.0 * p2 - 220.0 * a - 6300.0 * b) / 1403.0;
        let un = |x: f64, i: usize| {
            let base = (27.13 * x.abs() / (400.0 - x.abs())).max(0.0);
            x.signum() * (100.0 / v.fl) * pow(base, 1.0 / 0.42) / v.rgb_d[i]
        };
        let (rf, gf, bf) = (un(ra, 0), un(ga, 1), un(ba, 2));
        let x = 1.86206786 * rf - 1.01125463 * gf + 0.14918677 * bf;
        let y = 0.38752654 * rf + 0.62144744 * gf - 0.00897398 * bf;
        let z = -0.01584150 * rf - 0.03412294 * gf + 1.04996444 * bf;
        if !(x.is_finite() && y.is_finite() && z.is_finite()) {
            return 0xFF00_0000;
        }
        argb_from_xyz([x, y, z])
    }
}

/// HCT of a color: (hue 0..360, chroma, tone 0..100).
pub fn hct_of(argb: Argb) -> (f64, f64, f64) {
    let cam = Cam16::from_argb(argb);
    (cam.hue, cam.chroma, tone_of(argb))
}

/// The sRGB color closest to the requested HCT: tone is kept, chroma is lowered until the color fits the gamut
/// (material-color-utilities 2021 `Hct.getInt` search).
pub fn hct(hue: f64, chroma: f64, tone: f64) -> Argb {
    let (hue, chroma, tone) = (
        if hue.is_finite() { sanitize_degrees(hue) } else { 0.0 },
        if chroma.is_finite() { chroma.max(0.0) } else { 0.0 },
        if tone.is_finite() { tone.clamp(0.0, 100.0) } else { 50.0 },
    );
    if chroma < 1.0 || tone.round() <= 0.0 || tone.round() >= 100.0 {
        return argb_from_lstar(tone);
    }
    let (mut low, mut high, mut mid) = (0.0f64, chroma, chroma);
    let mut first = true;
    let mut answer = None;
    while (low - high).abs() >= 0.4 {
        let possible = find_cam_by_j(hue, mid, tone);
        if first {
            if let Some(c) = possible {
                return c.to_argb();
            }
            first = false;
            mid = low + (high - low) / 2.0;
            continue;
        }
        match possible {
            None => high = mid,
            Some(c) => {
                answer = Some(c);
                low = mid;
            }
        }
        mid = low + (high - low) / 2.0;
    }
    answer.map_or_else(|| argb_from_lstar(tone), Cam16::to_argb)
}

/// Binary search over J for a CAM16 color with this hue/chroma whose clipped sRGB has the wanted L*.
fn find_cam_by_j(hue: f64, chroma: f64, tone: f64) -> Option<Cam16> {
    let (mut low, mut high) = (0.0f64, 100.0f64);
    let (mut best_dl, mut best_de) = (1000.0f64, 1000.0f64);
    let mut best = None;
    while (low - high).abs() > 0.01 {
        let mid = low + (high - low) / 2.0;
        let clipped = Cam16::from_jch(mid, chroma, hue).to_argb();
        let clipped_l = tone_of(clipped);
        let dl = (tone - clipped_l).abs();
        if dl < 0.2 {
            let cam = Cam16::from_argb(clipped);
            let de = cam.distance(&Cam16::from_jch(cam.j, cam.chroma, hue));
            if de <= 1.0 && de <= best_de {
                best_dl = dl;
                best_de = de;
                best = Some(cam);
            }
        }
        if best_dl == 0.0 && best_de == 0.0 {
            break;
        }
        if clipped_l < tone {
            low = mid;
        } else {
            high = mid;
        }
    }
    best
}

/// A hue/chroma pair; tones are made on demand.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub hue: f64,
    pub chroma: f64,
}

impl Palette {
    pub fn tone(&self, t: f64) -> Argb {
        hct(self.hue, self.chroma, t)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Schemes (2025 spec, TonalSpot variant)

/// Color roles used by the widget kit. All opaque 0xAARRGGBB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scheme {
    pub dark: bool,
    pub surface: Argb,
    pub surface_container_lowest: Argb,
    pub surface_container_low: Argb,
    pub surface_container: Argb,
    pub surface_container_high: Argb,
    pub surface_container_highest: Argb,
    pub surface_bright: Argb,
    pub on_surface: Argb,
    pub on_surface_variant: Argb,
    pub outline: Argb,
    pub outline_variant: Argb,
    pub inverse_surface: Argb,
    pub inverse_on_surface: Argb,
    pub primary: Argb,
    pub on_primary: Argb,
    pub primary_container: Argb,
    pub on_primary_container: Argb,
    pub secondary: Argb,
    pub on_secondary: Argb,
    pub secondary_container: Argb,
    pub on_secondary_container: Argb,
    pub tertiary: Argb,
    pub tertiary_container: Argb,
    pub on_tertiary_container: Argb,
    pub error: Argb,
    pub error_container: Argb,
    pub on_error_container: Argb,
    /// Status "ok" (green) and "warning" (amber): same tones as error, fixed hues.
    pub ok: Argb,
    pub ok_container: Argb,
    pub on_ok_container: Argb,
    pub warn: Argb,
    pub warn_container: Argb,
    pub on_warn_container: Argb,
}

/// Fallback seed when the Windows accent is unavailable (Windows default blue).
pub const DEFAULT_SEED: Argb = 0xFF00_78D4;

/// Tertiary hue rotation of the 2025 phone spec (`getRotatedHue`).
fn tertiary_hue(source: f64) -> f64 {
    const HUES: [f64; 6] = [0.0, 20.0, 71.0, 161.0, 333.0, 360.0];
    const ROT: [f64; 5] = [-40.0, 48.0, -32.0, 40.0, -32.0];
    let s = sanitize_degrees(source);
    for i in 0..ROT.len() {
        if s >= HUES[i] && s < HUES[i + 1] {
            return sanitize_degrees(s + ROT[i]);
        }
    }
    s
}

fn is_yellow(hue: f64) -> bool {
    (105.0..125.0).contains(&hue)
}

impl Scheme {
    /// Light or dark scheme from a seed color (the Windows accent).
    pub fn new(seed: Argb, dark: bool) -> Scheme {
        let (h, c, _) = hct_of(seed);
        let h = if h.is_finite() { h } else { 0.0 };
        // A grey accent (Windows lets users pick one) keeps the scheme near grey instead of tinting it with the
        // meaningless hue of an almost colourless seed.
        let k = if c.is_finite() {
            (c / 16.0).clamp(0.15, 1.0)
        } else {
            1.0
        };
        let p = Palette {
            hue: h,
            chroma: k * if dark { 26.0 } else { 32.0 },
        };
        let s = Palette {
            hue: h,
            chroma: k * 16.0,
        };
        let t = Palette {
            hue: tertiary_hue(h),
            chroma: k * 28.0,
        };
        // Neutral surfaces carry a little of the seed hue; containers more (2025 chroma multipliers).
        let n = |mult: f64| Palette {
            hue: h,
            chroma: k * 5.0 * mult,
        };
        let nv = Palette {
            hue: h,
            chroma: k * 8.5,
        };
        let e = Palette {
            hue: 25.0,
            chroma: 84.0,
        };
        let ok = Palette {
            hue: 145.0,
            chroma: 40.0,
        };
        let warn = Palette {
            hue: 85.0,
            chroma: 60.0,
        };
        let pick = |d: f64, l: f64| if dark { d } else { l };
        let surface_light = if is_yellow(h) { 99.0 } else { 98.0 };
        Scheme {
            dark,
            surface: n(1.0).tone(pick(4.0, surface_light)),
            surface_container_lowest: n(1.0).tone(pick(0.0, 100.0)),
            surface_container_low: n(1.25).tone(pick(6.0, 96.0)),
            surface_container: n(1.4).tone(pick(9.0, 94.0)),
            surface_container_high: n(1.5).tone(pick(12.0, 92.0)),
            surface_container_highest: n(1.7).tone(pick(15.0, 90.0)),
            surface_bright: n(1.0).tone(pick(18.0, surface_light)),
            on_surface: n(1.7).tone(pick(90.0, 10.0)),
            on_surface_variant: nv.tone(pick(80.0, 30.0)),
            outline: nv.tone(pick(60.0, 50.0)),
            outline_variant: nv.tone(pick(30.0, 80.0)),
            inverse_surface: n(1.0).tone(pick(90.0, 20.0)),
            inverse_on_surface: n(1.0).tone(pick(20.0, 95.0)),
            primary: p.tone(pick(80.0, 40.0)),
            on_primary: p.tone(pick(20.0, 100.0)),
            primary_container: p.tone(pick(30.0, 90.0)),
            on_primary_container: p.tone(pick(90.0, 10.0)),
            secondary: s.tone(pick(80.0, 40.0)),
            on_secondary: s.tone(pick(20.0, 100.0)),
            secondary_container: s.tone(pick(25.0, 90.0)),
            on_secondary_container: s.tone(pick(90.0, 10.0)),
            tertiary: t.tone(pick(80.0, 40.0)),
            tertiary_container: t.tone(pick(30.0, 90.0)),
            on_tertiary_container: t.tone(pick(90.0, 10.0)),
            error: e.tone(pick(80.0, 40.0)),
            error_container: e.tone(pick(30.0, 90.0)),
            on_error_container: e.tone(pick(90.0, 10.0)),
            ok: ok.tone(pick(80.0, 40.0)),
            ok_container: ok.tone(pick(30.0, 90.0)),
            on_ok_container: ok.tone(pick(90.0, 10.0)),
            warn: warn.tone(pick(80.0, 40.0)),
            warn_container: warn.tone(pick(30.0, 90.0)),
            on_warn_container: warn.tone(pick(90.0, 10.0)),
        }
    }
}

/// GDI COLORREF (0x00BBGGRR) from ARGB.
pub const fn colorref(argb: Argb) -> u32 {
    (argb & 0xFF) << 16 | (argb & 0xFF00) | (argb >> 16) & 0xFF
}

/// ARGB from a GDI COLORREF.
pub const fn from_colorref(c: u32) -> Argb {
    0xFF00_0000 | (c & 0xFF) << 16 | (c & 0xFF00) | (c >> 16) & 0xFF
}

/// `top` laid over `bottom` at `alpha` (0..1); result opaque. Used for state layers and disabled text (GDI text has no
/// alpha).
pub fn blend(bottom: Argb, top: Argb, alpha: f32) -> Argb {
    let a = if alpha.is_finite() { alpha.clamp(0.0, 1.0) } else { 0.0 };
    let mix = |s: u32| {
        let (b, t) = (((bottom >> s) & 0xFF) as f32, ((top >> s) & 0xFF) as f32);
        ((b + (t - b) * a).round() as u32).min(255) << s
    };
    0xFF00_0000 | mix(16) | mix(8) | mix(0)
}

/// Same color with a new alpha (0..1), for GDI+ fills.
pub fn with_alpha(argb: Argb, alpha: f32) -> Argb {
    let a = if alpha.is_finite() { alpha.clamp(0.0, 1.0) } else { 0.0 };
    ((a * 255.0).round() as u32) << 24 | (argb & 0x00FF_FFFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    fn near(a: Argb, b: Argb, tol: i32) -> bool {
        [16, 8, 0]
            .iter()
            .all(|&s| ((a >> s & 0xFF) as i32 - (b >> s & 0xFF) as i32).abs() <= tol)
    }

    #[test]
    fn hct_reference_values() {
        // Reference values from material-color-utilities' CAM16/HCT tests.
        let (h, c, t) = hct_of(0xFFFF0000);
        assert!(
            close(h, 27.408, 0.01) && close(c, 113.358, 0.01) && close(t, 53.233, 0.01),
            "{h} {c} {t}"
        );
        let (h, c, t) = hct_of(0xFF00FF00);
        assert!(
            close(h, 142.139, 0.01) && close(c, 108.410, 0.01) && close(t, 87.737, 0.01),
            "{h} {c} {t}"
        );
        let (h, c, t) = hct_of(0xFF0000FF);
        assert!(
            close(h, 282.788, 0.01) && close(c, 87.230, 0.01) && close(t, 32.302, 0.01),
            "{h} {c} {t}"
        );
        let (_, c, t) = hct_of(0xFFFFFFFF);
        assert!(close(c, 2.869, 0.01) && close(t, 100.0, 0.01), "{c} {t}");
        let (_, c, t) = hct_of(0xFF000000);
        assert!(close(c, 0.0, 0.01) && close(t, 0.0, 0.01), "{c} {t}");
    }

    #[test]
    fn round_trip_keeps_color() {
        for argb in [
            0xFFFF0000, 0xFF00FF00, 0xFF0000FF, 0xFF0078D4, 0xFF006FC4, 0xFF7F7F7F, 0xFFE8C547,
        ] {
            let (h, c, t) = hct_of(argb);
            assert!(near(hct(h, c, t), argb, 1), "{argb:08X} -> {:08X}", hct(h, c, t));
        }
    }

    #[test]
    fn tonal_palette_of_blue() {
        // material-color-utilities TonalPalette test (blue 0xFF0000FF), within 3 per channel (2021 search vs solver).
        let (h, c, _) = hct_of(0xFF0000FF);
        let p = Palette { hue: h, chroma: c };
        let want = [
            (100.0, 0xFFFFFFFF),
            (95.0, 0xFFF1EFFF),
            (90.0, 0xFFE0E0FF),
            (80.0, 0xFFBEC2FF),
            (70.0, 0xFF9DA3FF),
            (60.0, 0xFF7C84FF),
            (50.0, 0xFF5A64FF),
            (40.0, 0xFF343DFF),
            (30.0, 0xFF0000EF),
            (20.0, 0xFF0001AC),
            (10.0, 0xFF00006E),
            (0.0, 0xFF000000),
        ];
        for (t, w) in want {
            assert!(near(p.tone(t), w, 3), "tone {t}: {:08X} vs {w:08X}", p.tone(t));
        }
    }

    #[test]
    fn tones_are_exact() {
        for hue in (0..360).step_by(30) {
            for t in [0.0, 10.0, 25.0, 50.0, 75.0, 90.0, 100.0] {
                let got = tone_of(hct(hue as f64, 40.0, t));
                assert!(close(got, t, 0.6), "hue {hue} tone {t}: {got}");
            }
        }
    }

    fn seeds() -> Vec<Argb> {
        let mut v: Vec<Argb> = (0..360).step_by(15).map(|h| hct(h as f64, 48.0, 50.0)).collect();
        v.extend([
            0xFF000000,
            0xFFFFFFFF,
            0xFF808080,
            0xFFFFFF00,
            0xFFE8C547,
            0xFFFF0000,
            DEFAULT_SEED,
        ]);
        v
    }

    #[test]
    fn scheme_pairs_meet_contrast() {
        for seed in seeds() {
            for dark in [false, true] {
                let s = Scheme::new(seed, dark);
                let text = [
                    (s.on_surface, s.surface),
                    (s.on_surface, s.surface_container),
                    (s.on_surface, s.surface_container_highest),
                    (s.on_surface_variant, s.surface_container_high),
                    (s.on_primary, s.primary),
                    (s.on_primary_container, s.primary_container),
                    (s.on_secondary_container, s.secondary_container),
                    (s.on_tertiary_container, s.tertiary_container),
                    (s.on_error_container, s.error_container),
                    (s.on_ok_container, s.ok_container),
                    (s.on_warn_container, s.warn_container),
                    (s.inverse_on_surface, s.inverse_surface),
                    (s.primary, s.surface),
                ];
                for (i, (fg, bg)) in text.iter().enumerate() {
                    let c = contrast(*fg, *bg);
                    assert!(c >= 4.5, "seed {seed:08X} dark {dark} pair {i}: {c:.2}");
                }
                let c = contrast(s.outline, s.surface);
                assert!(c >= 3.0, "seed {seed:08X} dark {dark} outline: {c:.2}");
            }
        }
    }

    #[test]
    fn extreme_inputs_do_not_break() {
        for (h, c, t) in [
            (f64::NAN, 10.0, 50.0),
            (10.0, f64::INFINITY, 50.0),
            (-720.0, -5.0, 150.0),
            (400.0, 500.0, -3.0),
        ] {
            let _ = hct(h, c, t);
        }
        assert_eq!(blend(0xFF000000, 0xFFFFFFFF, f32::NAN), 0xFF000000);
        assert_eq!(blend(0xFF000000, 0xFFFFFFFF, 1.0), 0xFFFFFFFF);
        assert_eq!(colorref(0xFF112233), 0x00332211);
        assert_eq!(from_colorref(0x00332211), 0xFF112233);
        assert_eq!(with_alpha(0xFF112233, 0.5), 0x80112233);
    }

    #[test]
    fn tertiary_rotation() {
        assert!(close(tertiary_hue(10.0), 330.0, 1e-9));
        assert!(close(tertiary_hue(30.0), 78.0, 1e-9));
        assert!(close(tertiary_hue(359.0), 327.0, 1e-9));
    }
}
