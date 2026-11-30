// the size of the whole interface, on top of the Windows display scale

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

pub const min: f32 = 0.70;
pub const max: f32 = 1.60;
const step: f32 = 0.05;
// as bits; NaN until first loaded
static ZOOM: AtomicU32 = AtomicU32::new(f32::NAN.to_bits());

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Glint").join("scale.txt"))
}

fn snap(v: f32) -> f32 {
    if !v.is_finite() {
        return 1.0;
    }
    ((v / step).round() * step).clamp(min, max)
}

pub fn get() -> f32 {
    let v = f32::from_bits(ZOOM.load(Ordering::Relaxed));
    if !v.is_nan() {
        return v;
    }
    let saved =
        file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| s.trim().parse().ok());
    let v = snap(saved.unwrap_or(1.0));
    ZOOM.store(v.to_bits(), Ordering::Relaxed);
    v
}

pub fn set(v: f32, most: f32) {
    let v = snap(v).min(most.max(min));
    ZOOM.store(v.to_bits(), Ordering::Relaxed);
    if let Some(f) = file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, v.to_string());
    }
}

// slider position for a size, and back (in steps of 5%)
pub fn to_slider(zoom: f32) -> f32 {
    ((zoom - min) / (max - min)).clamp(0.0, 1.0)
}

pub fn from_slider(v: f32) -> f32 {
    snap(min + v * (max - min))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_round_trips_in_steps() {
        for pct in (70..=160).step_by(5) {
            let z = pct as f32 / 100.0;
            assert!((from_slider(to_slider(z)) - z).abs() < 0.001, "{pct}");
        }
        assert_eq!((from_slider(-1.0), from_slider(9.0)), (min, max));
    }

    #[test]
    fn nonsense_is_normal_size() {
        assert_eq!(snap(f32::NAN), 1.0);
        assert_eq!(snap(40.0), max);
    }
}
