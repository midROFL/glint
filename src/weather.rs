// the weather for a place typed into the launcher, from open-meteo.com

use crate::{flags, web};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;
use windows::core::*;
use windows::Data::Json::JsonObject;

use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const often: Duration = Duration::from_secs(30 * 60);
const soon: Duration = Duration::from_secs(2 * 60);

#[derive(Clone)]
pub struct Weather {
    pub emoji: &'static str,
    pub now: String,
    pub detail: String,
    pub place: String,
}

pub enum Ask {
    Refresh,
    Place(String),
}

struct Place {
    lat: f64,
    lon: f64,
    name: String,
}

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Glint").join("weather.txt"))
}

fn parse(text: &str) -> Option<Place> {
    let mut parts = text.trim().splitn(3, ' ');
    let lat = parts.next()?.parse().ok()?;
    let lon = parts.next()?.parse().ok()?;
    Some(Place { lat, lon, name: parts.next()?.into() })
}

fn saved() -> Option<Place> {
    parse(&std::fs::read_to_string(file()?).ok()?)
}

fn save(p: &Place) {
    if let Some(f) = file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, format!("{} {} {}", p.lat, p.lon, p.name));
    }
}

struct Net(*mut std::ffi::c_void);

impl Net {
    fn new(h: *mut std::ffi::c_void) -> Result<Net> {
        if h.is_null() {
            return Err(Error::from_thread());
        }
        Ok(Net(h))
    }
}

impl Drop for Net {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

// also how updates are fetched
pub fn download(host: &str, path: &str) -> Result<Vec<u8>> {
    let (host, path) = (HSTRING::from(host), HSTRING::from(path));
    let none = PCWSTR::null();
    let mut body = Vec::new();
    unsafe {
        let access = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
        let session = Net::new(WinHttpOpen(w!("Glint"), access, none, none, 0))?;
        let site = Net::new(WinHttpConnect(session.0, &host, INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let request = Net::new(WinHttpOpenRequest(
            site.0,
            w!("GET"),
            &path,
            none,
            none,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let mut part = [0u8; 4096];
        loop {
            let mut n = 0;
            let p = part.as_mut_ptr() as *mut _;
            WinHttpReadData(request.0, p, part.len() as u32, &mut n)?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&part[..n as usize]);
        }
    }
    Ok(body)
}

fn get(host: &str, path: &str) -> Result<JsonObject> {
    let body = download(host, path)?;
    // an error page isn't JSON, so it fails here
    JsonObject::Parse(&HSTRING::from(String::from_utf8_lossy(&body).as_ref()))
}

// None when there's no such place
fn find(name: &str) -> Result<Option<Place>> {
    let name = web::encoded(name);
    let found = get("geocoding-api.open-meteo.com", &format!("/v1/search?count=1&name={name}"))?;
    if !found.HasKey(&"results".into())? {
        return Ok(None);
    }
    let p = found.GetNamedArray(&"results".into())?.GetObjectAt(0)?;
    Ok(Some(Place {
        lat: p.GetNamedNumber(&"latitude".into())?,
        lon: p.GetNamedNumber(&"longitude".into())?,
        name: p.GetNamedString(&"name".into())?.to_string(),
    }))
}

fn is_us() -> bool {
    let mut b = [0u16; 8];
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IMEASURE, Some(&mut b)) };
    n > 0 && b[0] == b'1' as u16
}

fn describe(code: u32) -> (&'static str, &'static str) {
    match code {
        0 => ("\u{2600}\u{FE0F}", "Clear"),
        1 | 2 => ("\u{26C5}", "Partly cloudy"),
        3 => ("\u{2601}\u{FE0F}", "Cloudy"),
        45 | 48 => ("\u{1F32B}\u{FE0F}", "Fog"),
        71..=77 | 85 | 86 => ("\u{2744}\u{FE0F}", "Snow"),
        95.. => ("\u{26C8}\u{FE0F}", "Storm"),
        _ => ("\u{1F327}\u{FE0F}", "Rain"),
    }
}

fn fetch(p: &Place) -> Result<Weather> {
    let unit = if is_us() { "&temperature_unit=fahrenheit" } else { "" };
    let path = format!(
        "/v1/forecast?latitude={}&longitude={}\
         &current=temperature_2m,weather_code&daily=temperature_2m_max,temperature_2m_min\
         &timezone=auto&forecast_days=1{unit}",
        p.lat, p.lon
    );
    let all = get("api.open-meteo.com", &path)?;
    let now = all.GetNamedObject(&"current".into())?;
    let day = all.GetNamedObject(&"daily".into())?;
    let first = |name: &str| day.GetNamedArray(&name.into())?.GetNumberAt(0);
    let (high, low) = (first("temperature_2m_max")?, first("temperature_2m_min")?);
    let (emoji, word) = describe(now.GetNamedNumber(&"weather_code".into())? as u32);
    Ok(Weather {
        emoji,
        now: format!("{:.0}\u{B0}", now.GetNamedNumber(&"temperature_2m".into())?),
        detail: format!("{word}, {high:.0}\u{B0} / {low:.0}\u{B0}"),
        place: p.name.clone(),
    })
}

fn look_up(name: &str) -> Option<Weather> {
    let detail = match find(name) {
        Ok(Some(p)) => {
            save(&p);
            return None;
        }
        Ok(None) => "No such place",
        Err(_) => "No connection",
    };
    Some(Weather {
        emoji: "\u{2753}",
        now: String::new(),
        detail: detail.into(),
        place: name.into(),
    })
}

fn hint() -> Weather {
    Weather {
        emoji: "\u{26C5}",
        now: String::new(),
        detail: "Search \"weather Paris\"".into(),
        place: "No place yet".into(),
    }
}

fn work(rx: Receiver<Ask>, tx: Sender<Weather>, target: isize, msg: u32) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut wait = Duration::ZERO;
    loop {
        let problem = match rx.recv_timeout(wait) {
            Ok(Ask::Place(name)) => look_up(&name),
            Ok(Ask::Refresh) | Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        wait = often;
        if !flags::WEATHER.get() {
            continue;
        }
        let now = problem.or_else(|| {
            let Some(place) = saved() else { return Some(hint()) };
            let w = fetch(&place).ok();
            if w.is_none() {
                wait = soon;
            }
            w
        });
        if let Some(w) = now {
            if tx.send(w).is_err() {
                return;
            }
            unsafe {
                let _ = PostMessageW(Some(HWND(target as *mut _)), msg, WPARAM(0), LPARAM(0));
            }
        }
    }
}

pub fn watch(target: isize, msg: u32) -> (Sender<Ask>, Receiver<Weather>) {
    let (ask, asks) = channel();
    let (tx, rx) = channel();
    std::thread::spawn(move || work(asks, tx, target, msg));
    (ask, rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_saved_places() {
        let p = parse("48.85 -2.35 New York City\n").unwrap();
        assert_eq!((p.lat, p.lon, p.name.as_str()), (48.85, -2.35, "New York City"));
        assert!(parse("here").is_none());
    }

    #[test]
    fn rain_and_snow_look_different() {
        assert_eq!((describe(61).1, describe(75).1, describe(96).1), ("Rain", "Snow", "Storm"));
    }
}
