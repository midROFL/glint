// the interface color, taken from the wallpaper

use crate::config;
use crate::feed;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::Controls::Dialogs::{ChooseColorW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW};
use windows::Win32::UI::WindowsAndMessaging::*;

const unset: u32 = u32::MAX;
static ACCENT: AtomicU32 = AtomicU32::new(unset);

pub fn set_accent(rgb: Option<u32>) {
    ACCENT.store(rgb.unwrap_or(unset), Ordering::Relaxed);
}

// the color picker in Look for when it doesn't come from the wallpaper
pub fn own() -> u32 {
    config::get("color").and_then(|t| u32::from_str_radix(&t, 16).ok()).unwrap_or(0x3070C0)
}

pub fn pick() -> u32 {
    let old = own();
    let mut custom = [COLORREF(0); 16];
    let mut c: CHOOSECOLORW = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as u32,
        rgbResult: COLORREF(old.swap_bytes() >> 8),
        lpCustColors: custom.as_mut_ptr(),
        Flags: CC_FULLOPEN | CC_RGBINIT,
        ..Default::default()
    };

    if !unsafe { ChooseColorW(&mut c) }.as_bool() {
        return old;
    };

    let rgb = c.rgbResult.0.swap_bytes() >> 8;
    config::set("color", &format!("{rgb:06X}"));
    rgb
}

// None means keep the ui gray
pub fn accent(lightness: f32) -> Option<u32> {
    // a style with its own color wins over the wallpaper's
    let rgb = crate::theme::style().lit.unwrap_or(ACCENT.load(Ordering::Relaxed));
    (rgb != unset).then(|| {
        let (h, s, _) = to_hsl(rgb);
        from_hsl(h, s, lightness)
    })
}

pub fn accent_or(lightness: f32, gray: u32) -> u32 {
    accent(lightness).unwrap_or(gray)
}

pub fn tinted(gray: u32, amount: f32) -> u32 {
    let light = (gray & 255) as f32 / 255.0;
    accent(light).map_or(gray, |a| mix(gray, a, amount))
}

// turns a picture into shades of one color. Each icon's darkest and lightest parts
// are stretched apart so its details still show
pub fn tint_icon(px: &mut [u8], amount: f32) {
    // not much darker than this, or icons turn black on the dark glass
    let dark = parts(accent(0.5).unwrap_or(0x707070));
    let light = parts(accent(0.96).unwrap_or(0xFFFFFF));
    // how light each pixel is on its own, before its see-through part
    let shade = |p: &[u8; 4]| {
        let [b, g, r, a] = p.map(|c| c as f32);
        (0.114 * b + 0.587 * g + 0.299 * r) / a.max(1.0)
    };
    let solid = px.as_chunks::<4>().0.iter().filter(|p| p[3] > 128);
    let (low, high) = solid.map(shade).fold((1.0f32, 0.0f32), |(l, h), s| (l.min(s), h.max(s)));
    // one-color icons have nothing to stretch, so they keep their own lightness
    let (low, spread) = if high - low < 0.2 { (0.0, 1.0) } else { (low, high - low) };
    for p in px.as_chunks_mut::<4>().0 {
        let t = ((shade(p) - low) / spread).clamp(0.0, 1.0);
        let a = p[3] as f32;
        for (i, c) in p[..3].iter_mut().enumerate() {
            // pixels are blue, green, red
            let want = (dark[2 - i] + (light[2 - i] - dark[2 - i]) * t) * a;
            let now = *c as f32;
            *c = (now + (want - now) * amount).round() as u8;
        }
    }
}

fn parts(rgb: u32) -> [f32; 3] {
    [16, 8, 0].map(|s| ((rgb >> s) & 255) as f32 / 255.0)
}

fn pack(c: [f32; 3]) -> u32 {
    c.iter().fold(0, |v, x| (v << 8) | (x.clamp(0.0, 1.0) * 255.0).round() as u32)
}

pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let (a, b) = (parts(a), parts(b));
    pack([0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t))
}

// hue 0 to 6, saturation and lightness 0 to 1
fn to_hsl(rgb: u32) -> (f32, f32, f32) {
    let [r, g, b] = parts(rgb);
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let (l, c) = ((hi + lo) / 2.0, hi - lo);
    if c < 1e-5 {
        return (0.0, 0.0, l);
    }
    let h = if hi == r {
        ((g - b) / c).rem_euclid(6.0)
    } else if hi == g {
        (b - r) / c + 2.0
    } else {
        (r - g) / c + 4.0
    };
    (h, (c / (1.0 - (2.0 * l - 1.0).abs())).min(1.0), l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> u32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    pack([r + m, g + m, b + m])
}

// the main color of a BGRA picture, or `None` when it is essentially gray
pub fn dominant(bgra: &[u8]) -> Option<u32> {
    const BINS: usize = 24;
    let mut bins = [[0f32; 4]; BINS]; // r, g, b sums and weight
    let (mut total, mut count) = (0f32, 0f32);
    for p in bgra.as_chunks::<4>().0.iter().step_by(7) {
        let rgb = (p[2] as u32) << 16 | (p[1] as u32) << 8 | p[0] as u32;
        let c = parts(rgb);
        let chroma = c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        count += 1.0;
        total += chroma;
        if chroma < 0.06 {
            continue;
        }
        let bin = &mut bins[(to_hsl(rgb).0 / 6.0 * BINS as f32) as usize % BINS];
        for i in 0..3 {
            bin[i] += c[i] * chroma;
        }
        bin[3] += chroma;
    }
    if count == 0.0 || total / count < 0.03 {
        return None;
    }
    // count neighbors too, so a color on the border of two bins still wins
    let group = |i: usize| [(i + BINS - 1) % BINS, i, (i + 1) % BINS];
    let weight = |i: usize| group(i).iter().map(|&b| bins[b][3]).sum::<f32>();
    let best = (0..BINS).max_by(|&a, &b| weight(a).total_cmp(&weight(b)))?;
    let w = weight(best);
    if w <= 0.0 {
        return None;
    }
    let avg = [0, 1, 2].map(|i| group(best).iter().map(|&b| bins[b][i]).sum::<f32>() / w);
    let (h, s, _) = to_hsl(pack(avg));
    Some(from_hsl(h, s.clamp(0.35, 0.72), 0.5))
}

// the interface color on other windows' title bars. Windows 11 only, older ones ignore it

const white: u32 = 0xFFFFFF;

// dark enough for white text
pub fn bar_shade() -> u32 {
    tinted(0x585858, 0.6)
}

fn has_title_bar(h: HWND) -> bool {
    let style = unsafe { GetWindowLongPtrW(h, GWL_STYLE) } as u32;
    style & WS_CAPTION.0 == WS_CAPTION.0
}

fn paint(h: HWND, bar: u32, text: u32) {
    for (what, v) in
        [(DWMWA_CAPTION_COLOR, bar), (DWMWA_BORDER_COLOR, bar), (DWMWA_TEXT_COLOR, text)]
    {
        unsafe {
            let _ = DwmSetWindowAttribute(h, what, &v as *const _ as *const _, 4);
        }
    }
}

pub fn tint_bar(h: isize, rgb: u32) {
    let h = HWND(h as *mut _);
    if has_title_bar(h) {
        // these colors are stored blue first
        paint(h, rgb.swap_bytes() >> 8, white);
    }
}

pub fn clear_bar(h: isize) {
    let h = HWND(h as *mut _);
    if has_title_bar(h) {
        paint(h, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_DEFAULT);
    }
}

// for when Glint is gone and nobody knows which windows it painted
pub fn clear_bars() {
    for h in feed::all_windows() {
        if unsafe { IsWindowVisible(h).as_bool() } {
            clear_bar(h.0 as isize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(parts: &[(u32, usize)]) -> Vec<u8> {
        parts
            .iter()
            .flat_map(|&(rgb, n)| {
                std::iter::repeat_n([rgb as u8, (rgb >> 8) as u8, (rgb >> 16) as u8, 255], n)
            })
            .flatten()
            .collect()
    }

    #[test]
    fn tint_keeps_dark_and_light_apart() {
        // navy and light blue, then a see-through pixel
        let mut px = vec![90, 30, 20, 255, 250, 200, 160, 255, 0, 0, 0, 0];
        tint_icon(&mut px, 1.0);
        assert!(px[4] as i32 - px[0] as i32 > 100);
        assert_eq!(&px[8..], &[0, 0, 0, 0]);
    }

    #[test]
    fn hsl_round_trips() {
        for rgb in [0xE0559Bu32, 0x2080C0, 0x40B040, 0xFFCC00, 0x7F7F7F, 0x000000, 0xFFFFFF] {
            let (h, s, l) = to_hsl(rgb);
            let back = from_hsl(h, s, l);
            for shift in [0, 8, 16] {
                assert!(
                    ((rgb >> shift & 255) as i32 - (back >> shift & 255) as i32).abs() <= 1,
                    "{rgb:06x} {back:06x}"
                );
            }
        }
    }

    #[test]
    fn finds_the_main_hue_past_black_and_gray() {
        let pink = dominant(&picture(&[
            (0x000000, 4000),
            (0x808080, 2000),
            (0xE070A8, 1500),
            (0x3060FF, 200),
        ]))
        .unwrap();
        let hue = to_hsl(pink).0;
        assert!((5.0..6.0).contains(&hue), "{pink:06x} {hue}");
    }

    #[test]
    fn gray_wallpaper_stays_neutral() {
        assert_eq!(dominant(&picture(&[(0x101010, 900), (0xC8C8C8, 900)])), None);
        assert_eq!(dominant(&[]), None);
    }
}
