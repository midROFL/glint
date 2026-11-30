// follows the "Animation effects" setting in Windows

use std::time::Instant;
use windows::core::BOOL;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const open: f32 = 0.16;
pub const close: f32 = 0.11;
pub const hover: f32 = 0.13;
pub const recolor: f32 = 0.60;
// milliseconds between frames
pub const frame: u32 = 15;

pub fn enabled() -> bool {
    let mut on = BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut on as *mut _ as *mut _),
            Default::default(),
        );
    }
    on.as_bool()
}

// 0 to 1, fast at first and then settling.
pub fn curve(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

pub fn ease(since: Instant, seconds: f32) -> f32 {
    if enabled() {
        curve(since.elapsed().as_secs_f32() / seconds)
    } else {
        1.0
    }
}

pub fn approach(v: &mut f32, target: f32, rate: f32, near: f32) -> bool {
    *v += (target - *v) * rate;
    if (target - *v).abs() <= near || !enabled() {
        *v = target;
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_stays_in_range_and_rises() {
        assert_eq!((curve(-1.0), curve(0.0), curve(1.0), curve(9.0)), (0.0, 0.0, 1.0, 1.0));
        assert!((0..10).all(|i| curve(i as f32 / 10.0) < curve((i + 1) as f32 / 10.0)));
    }

    #[test]
    fn approach_always_arrives() {
        let mut v = 500.0;
        let frames = (0..200).take_while(|_| approach(&mut v, 20.0, 0.28, 0.3)).count();
        assert_eq!(v, 20.0);
        assert!(frames < 40);
    }
}
