//! Terminal colours: the ANSI palette derived from the theme's roles, and resolution of a cell's colour
//! (named, indexed 0–255 or true colour) against the program's own overrides.

use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};

use crate::ui::Palette;

pub(super) fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xff) as f32, ((b >> s) & 0xff) as f32);
        ((x + (y - x) * t).round() as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

fn is_dark(p: &Palette) -> bool {
    let l = |s: u32| ((p.bg >> s) & 0xff) as f32;
    0.2126 * l(16) + 0.7152 * l(8) + 0.0722 * l(0) < 128.
}

/// Hue (degrees), saturation and lightness of a colour (HSL).
fn hsl(c: u32) -> (f32, f32, f32) {
    let [r, g, b] = [16, 8, 0].map(|s| ((c >> s) & 0xff) as f32 / 255.);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.;
    let d = max - min;
    if d == 0. {
        return (0., 0., l);
    }
    let s = d / (1. - (2. * l - 1.).abs());
    let h = if max == r {
        60. * ((g - b) / d).rem_euclid(6.)
    } else if max == g {
        60. * ((b - r) / d + 2.)
    } else {
        60. * ((r - g) / d + 4.)
    };
    (h, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> u32 {
    let c = (1. - (2. * l - 1.).abs()) * s;
    let x = c * (1. - ((h / 60.).rem_euclid(2.) - 1.).abs());
    let (r, g, b) = match (h / 60.) as u32 % 6 {
        0 => (c, x, 0.),
        1 => (x, c, 0.),
        2 => (0., c, x),
        3 => (0., x, c),
        4 => (x, 0., c),
        _ => (c, 0., x),
    };
    let m = l - c / 2.;
    let ch = |v: f32| ((v + m) * 255.).round().clamp(0., 255.) as u32;
    ch(r) << 16 | ch(g) << 8 | ch(b)
}

fn hue_distance(a: f32, b: f32) -> f32 {
    let d = (a - b).abs() % 360.;
    d.min(360. - d)
}

/// Two colours a reader would not tell apart in a terminal: no channel differs by 24 or more.
pub(super) fn alike(a: u32, b: u32) -> bool {
    [16, 8, 0].iter().all(|s| (((a >> s) & 0xff) as i32 - ((b >> s) & 0xff) as i32).abs() < 24)
}

/// ANSI blue, magenta and cyan. Red, green and yellow are the status roles, whose hues are fixed by meaning; these three come
/// from syntax roles whose hues a palette chooses freely (Dracula's functions are green, GitHub's keywords red, Solarized's
/// keywords green), so taking them as they are gave two identical ANSI colours in several themes. Each slot takes its usual
/// role when that has the slot's hue and is unlike the colours already taken, else the closest-hued free role, else its usual
/// role turned to the slot's hue.
fn chromatic(p: &Palette) -> [u32; 3] {
    thread_local! {
        static CACHE: std::cell::Cell<Option<(Palette, [u32; 3])>> = const { std::cell::Cell::new(None) };
    }
    if let Some((cached, out)) = CACHE.get()
        && cached == *p
    {
        return out;
    }
    // (usual role, target hue, tolerance) in the order they are picked; the result is in ANSI order (blue, magenta, cyan).
    let slots = [(p.syntax_type, 185., 35.), (p.syntax_function, 220., 46.), (p.syntax_keyword, 295., 50.)];
    let candidates = [p.syntax_function, p.syntax_keyword, p.syntax_type, p.syntax_number, p.syntax_tag, p.syntax_string, p.info, p.accent, p.focus_ring];
    let suits = |c: u32, hue: f32, tol: f32| {
        let (h, s, _) = hsl(c);
        s >= 0.15 && hue_distance(h, hue) <= tol
    };
    let unlike = |c: u32, others: &[u32]| others.iter().all(|o| !alike(c, *o));
    let mut taken = vec![p.danger, p.success, p.warning];
    let mut picked = [0u32; 3];
    for (k, &(usual, hue, tol)) in slots.iter().enumerate() {
        let choice = if suits(usual, hue, tol) && unlike(usual, &taken) {
            usual
        } else {
            // A colour that is another slot's own fitting role stays reserved for that slot.
            let reserved: Vec<u32> = slots.iter().filter(|(u, h, t)| *u != usual && suits(*u, *h, *t)).map(|s| s.0).collect();
            candidates
                .iter()
                .copied()
                .filter(|c| suits(*c, hue, tol) && unlike(*c, &taken) && unlike(*c, &reserved))
                .min_by(|a, b| hue_distance(hsl(*a).0, hue).total_cmp(&hue_distance(hsl(*b).0, hue)))
                .unwrap_or_else(|| {
                    let (_, s, l) = hsl(usual);
                    from_hsl(hue, s.clamp(0.4, 0.6), l)
                })
        };
        taken.push(choice);
        picked[k] = choice;
    }
    let out = [picked[1], picked[2], picked[0]];
    CACHE.set(Some((*p, out)));
    out
}

fn named(p: &Palette, n: NamedColor) -> u32 {
    let dark = is_dark(p);
    let bright = |c: u32| if dark { mix(c, 0xffffff, 0.25) } else { mix(c, 0x000000, 0.15) };
    let base = |i: usize| match i {
        0 => {
            if dark {
                mix(p.bg, 0x000000, 0.4)
            } else {
                mix(p.text, 0xffffff, 0.15)
            }
        }
        1 => p.danger,
        2 => p.success,
        3 => p.warning,
        4..=6 => chromatic(p)[i - 4],
        _ => {
            if dark {
                mix(p.text, p.bg, 0.15)
            } else {
                mix(p.text, p.bg, 0.3)
            }
        }
    };
    use NamedColor::*;
    match n {
        Black => base(0),
        Red => base(1),
        Green => base(2),
        Yellow => base(3),
        Blue => base(4),
        Magenta => base(5),
        Cyan => base(6),
        White => base(7),
        BrightBlack => p.text_muted,
        BrightRed => bright(base(1)),
        BrightGreen => bright(base(2)),
        BrightYellow => bright(base(3)),
        BrightBlue => bright(base(4)),
        BrightMagenta => bright(base(5)),
        BrightCyan => bright(base(6)),
        BrightWhite => p.text,
        Foreground | BrightForeground => p.text,
        Background => p.bg,
        Cursor => p.accent,
        DimForeground => mix(p.text, p.bg, 0.4),
        DimBlack | DimRed | DimGreen | DimYellow | DimBlue | DimMagenta | DimCyan | DimWhite => {
            let i = n as usize - DimBlack as usize;
            mix(base(i), p.bg, 0.4)
        }
    }
}

fn rgb(r: Rgb) -> u32 {
    (r.r as u32) << 16 | (r.g as u32) << 8 | r.b as u32
}

/// OSC 4/10/11/12 queries use the same palette (and program overrides) as the renderer.
/// Without these replies a TUI cannot discover a light terminal and may choose pale text.
pub(super) fn queried(p: &Palette, index: usize, overrides: &alacritty_terminal::term::color::Colors) -> Option<Rgb> {
    let color = match index {
        0..=255 => Color::Indexed(index as u8),
        256 => Color::Named(NamedColor::Foreground),
        257 => Color::Named(NamedColor::Background),
        258 => Color::Named(NamedColor::Cursor),
        _ => return None,
    };
    let c = resolve(p, color, overrides);
    Some(Rgb { r: (c >> 16) as u8, g: (c >> 8) as u8, b: c as u8 })
}

/// Keep ANSI, indexed and true-colour text readable on its final cell background,
/// including selection, search matches, inverse video and SGR 2 (faint).
/// Background colours and deliberately identical foreground/background pairs are preserved.
pub(super) fn readable(fg: u32, bg: u32, dim: bool) -> u32 {
    if fg == bg {
        return fg;
    }
    let candidate = if dim { mix(fg, bg, 0.30) } else { fg };
    let toward = crate::ui::readable_on(bg);
    crate::ui::ensure_contrast(candidate, toward, &[bg], 4.5)
}

pub(super) fn resolve(p: &Palette, color: Color, overrides: &alacritty_terminal::term::color::Colors) -> u32 {
    match color {
        Color::Spec(r) => rgb(r),
        Color::Named(n) => overrides[n].map(rgb).unwrap_or_else(|| named(p, n)),
        Color::Indexed(i) => {
            if let Some(r) = overrides[i as usize] {
                return rgb(r);
            }
            match i {
                0..=15 => {
                    let names = [
                        NamedColor::Black,
                        NamedColor::Red,
                        NamedColor::Green,
                        NamedColor::Yellow,
                        NamedColor::Blue,
                        NamedColor::Magenta,
                        NamedColor::Cyan,
                        NamedColor::White,
                        NamedColor::BrightBlack,
                        NamedColor::BrightRed,
                        NamedColor::BrightGreen,
                        NamedColor::BrightYellow,
                        NamedColor::BrightBlue,
                        NamedColor::BrightMagenta,
                        NamedColor::BrightCyan,
                        NamedColor::BrightWhite,
                    ];
                    named(p, names[i as usize])
                }
                16..=231 => {
                    // 6×6×6 color cube
                    let i = i as u32 - 16;
                    let v = |x: u32| if x == 0 { 0 } else { 55 + x * 40 };
                    v(i / 36) << 16 | v((i / 6) % 6) << 8 | v(i % 6)
                }
                _ => {
                    let g = 8 + (i as u32 - 232) * 10;
                    g << 16 | g << 8 | g
                }
            }
        }
    }
}
