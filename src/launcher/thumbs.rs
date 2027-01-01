// live pictures of an app's windows, shown above its icon

use crate::feed::Win;
use crate::render::{inset, pad, rc, Backdrop, Rc};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;

const widest: f32 = 184.0;
const narrowest: f32 = 110.0;
const card_h: f32 = 138.0;
const title_h: f32 = 24.0;
const edge: f32 = 6.0;

// how many windows fit side by side, and how wide each one gets
pub fn fit(windows: usize, room: f32) -> (usize, f32) {
    let room = room - (pad + edge) * 2.0;
    let n = windows.min((room / narrowest) as usize).max(1);
    (n, (room / n as f32).min(widest))
}

pub fn size(n: usize, wide: f32) -> (f32, f32) {
    (n as f32 * wide + (pad + edge) * 2.0, card_h + (pad + edge) * 2.0)
}

pub fn card(i: usize, wide: f32) -> Rc {
    rc(pad + edge + i as f32 * wide, pad + edge, wide, card_h)
}

pub fn close(i: usize, wide: f32) -> Rc {
    let c = card(i, wide);
    rc(c.right - title_h - 2.0, c.top + 2.0, title_h, title_h)
}

pub fn title(i: usize, wide: f32) -> Rc {
    let c = card(i, wide);
    rc(c.left + 30.0, c.top + 2.0, wide - 34.0 - title_h, title_h)
}

// where the picture goes
pub fn picture(i: usize, wide: f32) -> Rc {
    let c = card(i, wide);
    Rc { top: c.top + title_h + 4.0, ..inset(c, 7.0) }
}

// the biggest w by h shape that fits in the middle of the area
fn contain(area: Rc, w: f32, h: f32) -> Rc {
    let (aw, ah) = (area.right - area.left, area.bottom - area.top);
    let k = (aw / w).min(ah / h).min(1.0);
    let (w, h) = (w * k, h * k);
    rc(area.left + (aw - w) / 2.0, area.top + (ah - h) / 2.0, w, h)
}

pub struct Thumbs {
    // the icon they belong to
    pub id: String,
    pub wins: Vec<Win>,
    pub wide: f32,
    // the screen behind, as wide as the monitor so it lasts while moving between icons
    pub strip: Option<Backdrop>,
    live: Vec<Option<isize>>,
}

impl Thumbs {
    pub fn new(id: String, mut wins: Vec<Win>, room: f32, strip: Option<Backdrop>) -> Self {
        let (n, wide) = fit(wins.len(), room);
        wins.truncate(n);
        Thumbs { id, wins, wide, strip, live: Vec::new() }
    }

    pub fn size(&self) -> (f32, f32) {
        size(self.wins.len(), self.wide)
    }

    pub fn start(&mut self, on: HWND) {
        for w in &self.wins {
            self.live.push(unsafe { DwmRegisterThumbnail(on, HWND(w.hwnd as *mut _)).ok() });
        }
    }

    // Windows usually remembers what a minimized window looked like, but not always
    pub fn has_picture(&self, i: usize) -> bool {
        let size = self.live.get(i).copied().flatten();
        size.and_then(|t| unsafe { DwmQueryThumbnailSourceSize(t).ok() })
            .is_some_and(|s| s.cx > 0 && s.cy > 0)
    }

    pub fn place(&self, scale: f32, alpha: u8) {
        for (i, t) in self.live.iter().enumerate() {
            let Some(t) = *t else { continue };
            unsafe {
                let Ok(s) = DwmQueryThumbnailSourceSize(t) else { continue };
                if s.cx < 1 || s.cy < 1 {
                    continue;
                }
                let r = contain(picture(i, self.wide), s.cx as f32 / scale, s.cy as f32 / scale);
                let px = |v: f32| (v * scale).round() as i32;
                let p = DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
                    rcDestination: RECT {
                        left: px(r.left),
                        top: px(r.top),
                        right: px(r.right),
                        bottom: px(r.bottom),
                    },
                    opacity: alpha,
                    fVisible: true.into(),
                    ..Default::default()
                };
                let _ = DwmUpdateThumbnailProperties(t, &p);
            }
        }
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        for t in self.live.iter().flatten() {
            unsafe {
                let _ = DwmUnregisterThumbnail(*t);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_fit_the_room() {
        for (windows, room) in [(1, 800.0), (4, 800.0), (40, 1920.0)] {
            let (n, wide) = fit(windows, room);
            assert!(n >= 1 && n <= windows);
            let (w, h) = size(n, wide);
            assert!(w <= room + 0.01);
            assert!(card(n - 1, wide).right <= w - pad && card(0, wide).bottom <= h - pad);
        }
    }

    #[test]
    fn card_parts_never_overlap() {
        for wide in [narrowest, widest] {
            let (c, t, x, p) = (card(1, wide), title(1, wide), close(1, wide), picture(1, wide));
            assert!(t.left >= c.left && t.right <= x.left && x.right <= c.right);
            assert!(t.bottom <= p.top && x.bottom <= p.top && p.bottom <= c.bottom);
        }
    }

    #[test]
    fn pictures_keep_their_shape() {
        let area = rc(10.0, 10.0, 160.0, 90.0);
        let r = contain(area, 1600.0, 450.0);
        assert!((r.right - r.left - 160.0).abs() < 0.01);
        assert!((r.bottom - r.top - 45.0).abs() < 0.01);
        // never blown up
        let r = contain(area, 20.0, 10.0);
        assert_eq!((r.right - r.left, r.bottom - r.top), (20.0, 10.0));
    }
}
