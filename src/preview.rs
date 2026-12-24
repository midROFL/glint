// Draws the interface to image files, so it can be checked without taking over
// the desktop. Debug builds only:
//   glint --preview <file.bmp> [search]
//   glint --preview-desk <folder>

use crate::render::*;
use crate::widgets::{self, Look};
use crate::{
    apps, calendar, color, desk, feed, links, media, mixer, pins, popup, settings, thumbs, zoom,
};
use crate::{downloads, guide, weather};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;

pub fn launcher(path: &str, query: &str) -> Result<()> {
    let mut a = crate::new_app(HWND::default())?;
    let picture = desk::load_wallpaper(&desk::primary().0);
    color::set_accent(desk::wallpaper_accent(picture.as_ref()));
    a.scale = 2.0;
    a.apps = apps::list();
    a.query = query.into();
    a.refilter();
    let (w, h) = (190u32, 61u32);
    let mut b = Backdrop { w, h, px: Vec::new() };
    for y in 0..h {
        for x in 0..w {
            let green = ((x as f32 / 22.0).sin() * 8.0 + 38.0) < y as f32;
            let sun = ((x as f32 - 150.0).powi(2) + (y as f32 - 20.0).powi(2)).sqrt() < 12.0;
            b.px.extend(match (sun, green) {
                (true, _) => [150u8, 235, 255, 255],
                (_, true) => [50, 170, 90, 255],
                _ => [240, 185 - (y / 3) as u8, 90, 255],
            });
        }
    }
    let sharp = b.px.clone();
    b.blur();
    a.backdrop = Some(b);
    let s = a.render()?;
    write_bmp(path, &s, &sharp, w, h)?;
    a.start = true;
    a.side = Some(crate::render::Side::Place(1));
    a.refilter();
    let s = a.render()?;
    write_bmp(&path.replace(".bmp", "-start.bmp"), &s, &sharp, w, h)
}

// composite over a sharp background so translucency is visible, then save
fn write_bmp(path: &str, s: &Surface, sharp: &[u8], w: u32, h: u32) -> Result<()> {
    let src = s.pixels();
    let mut out = Vec::with_capacity(src.len());
    for y in 0..s.h as usize {
        for x in 0..s.w as usize {
            let o = (y * s.w as usize + x) * 4;
            let bx = x * w as usize / s.w as usize;
            let by = y * h as usize / s.h as usize;
            let bo = (by * w as usize + bx) * 4;
            let ia = 255 - src[o + 3] as u32;
            for c in 0..3 {
                out.push((src[o + c] as u32 + sharp[bo + c] as u32 * ia / 255).min(255) as u8);
            }
            out.push(255);
        }
    }
    let mut f = Vec::new();
    f.extend(b"BM");
    f.extend((54 + out.len() as u32).to_le_bytes());
    f.extend(0u32.to_le_bytes());
    f.extend(54u32.to_le_bytes());
    f.extend(40u32.to_le_bytes());
    f.extend(s.w.to_le_bytes());
    f.extend((-s.h).to_le_bytes());
    f.extend(1u16.to_le_bytes());
    f.extend(32u16.to_le_bytes());
    f.extend([0u8; 24]);
    f.extend(out);
    std::fs::write(path, f).map_err(|_| Error::from(E_FAIL))
}

pub fn desktop(dir: &str) -> Result<()> {
    let mut r = Renderer::new()?;
    let (mon, _) = desk::primary();
    let picture = desk::load_wallpaper(&mon);
    color::set_accent(desk::wallpaper_accent(picture.as_ref()));
    let (w, h) = (200u32, 120u32);
    let px: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [150 + (x / 4) as u8, 90 + (y / 2) as u8, 225 - (x / 3) as u8, 255]
        })
        .collect();
    let mut b = Backdrop { w, h, px: px.clone() };
    b.blur();
    let note = |id, app: &str, title: &str, body: &str| feed::Note {
        id,
        app: app.into(),
        aumid: String::new(),
        title: title.into(),
        body: body.into(),
    };
    let notes = [
        note(1, "Discord", "New message", "are you getting on later? we need one more"),
        note(2, "Steam", "Download complete", "Your game is ready to play"),
    ];
    let refs: Vec<&feed::Note> = notes.iter().collect();
    let mut snap = feed::snapshot(&Default::default(), &mut Default::default());
    snap.active = snap.wins.first().map_or(0, |w| w.hwnd);
    for w in &mut snap.wins {
        w.title = "Sample window".into();
    }
    let k = 2.0;
    let size = |(a, b): (f32, f32)| Surface::new((a * k) as i32, (b * k) as i32);
    let tail = desk::Tail { drawer: true, desktops: Some(3), net: true, corner: true };
    let l = desk::BarLayout { w: 900.0, h: 30.0, tail };
    let shelf: Vec<_> = [r"C:\Windows\notepad.exe", r"C:\Windows\regedit.exe"]
        .map(|p| (p.to_string(), apps::icon_for(p)))
        .into();
    let clock = desk::clock_text();
    let slots = HashMap::new();
    let pinned = pins::read();
    let nth = |n: usize| snap.wins.get(n).map_or(0, |w| w.hwnd);
    let calls = HashMap::from([(nth(1), Instant::now() - Duration::from_secs(60))]);
    let progress = HashMap::from([(nth(2), (2, 0.6)), (nth(3), (4, 0.4))]);
    let sounds: Vec<mixer::Sound> = snap
        .wins
        .iter()
        .take(2)
        .enumerate()
        .map(|(i, w)| mixer::Sound {
            exe: w.exe.clone(),
            muted: i == 1,
            playing: true,
            ..Default::default()
        })
        .collect();
    let s = size((l.w, l.h))?;
    let v = BarView {
        snap: &snap,
        pins: &pinned,
        order: &[],
        held: None,
        hover: Some(desk::Hit::Win(1)),
        slots: &slots,
        calls: &calls,
        progress: &progress,
        sounds: &sounds,
        say: None,
        shelf: &shelf,
        drawer_open: true,
        desktop: 1,
        net: (1.4e6, 52e3),
    };
    r.draw_bar(&s, k, Some(&b), &l, &v)?;
    write_bmp(&format!("{dir}/bar.bmp"), &s, &px, w, h)?;
    let strip = RECT { top: mon.bottom - 34, ..mon };
    let real = picture.as_ref().map(|p| desk::slice(p, &mon, &strip));
    let l2 = desk::BarLayout { w: (mon.right - mon.left) as f32, h: 34.0, tail };
    let s = Surface::new(mon.right - mon.left, 34)?;
    r.draw_bar(&s, 1.0, real.as_ref(), &l2, &v)?;
    write_bmp(&format!("{dir}/bar2.bmp"), &s, &px, w, h)?;
    let s = size(desk::drawer_size(shelf.len()))?;
    r.draw_drawer(&s, k, Some(&b), &shelf, Some(desk::Hit::Shelf(1)))?;
    write_bmp(&format!("{dir}/drawer.bmp"), &s, &px, w, h)?;
    for (name, n) in [("thumbs", 3), ("thumbs_one", 1)] {
        let mut wins: Vec<feed::Win> = snap.wins.iter().take(n).cloned().collect();
        wins[n - 1].minimized = true;
        let t = thumbs::Thumbs::new(String::new(), wins, 900.0, None);
        let s = size(t.size())?;
        r.draw_thumbs(&s, k, Some(&b), &t, snap.active, Some(desk::Hit::ThumbClose(n / 2)))?;
        write_bmp(&format!("{dir}/{name}.bmp"), &s, &px, w, h)?;
    }
    let s = size((calendar::wide + pad * 2.0, calendar::tall + pad * 2.0))?;
    let mut alarms = calendar::usual;
    alarms[0].on = true;
    let mut v = calendar::view((2026, 12), "4:32".into(), true, alarms);
    v.hover = Some(calendar::Spot::Hour(1));
    r.draw_calendar(&s, k, Some(&b), &v)?;
    write_bmp(&format!("{dir}/calendar.bmp"), &s, &px, w, h)?;
    let s = size((calendar::ring_w + pad * 2.0, calendar::ring_h + pad * 2.0))?;
    r.draw_ring(&s, k, Some(&b), "Alarm 07:30")?;
    write_bmp(&format!("{dir}/ring.bmp"), &s, &px, w, h)?;
    let s = size((popup::wide + pad * 2.0, popup::tall + pad * 2.0))?;
    let level = popup::Level {
        glyph: "\u{E767}",
        name: "Some headphones".into(),
        value: Some(0.62),
        muted: false,
    };
    r.draw_popup(&s, k, Some(&b), &level)?;
    write_bmp(&format!("{dir}/popup.bmp"), &s, &px, w, h)?;
    let s = size(desk::toast_size())?;
    r.draw_toasts(&s, k, Some(&b), &refs, Some(desk::Hit::Toast(0)))?;
    write_bmp(&format!("{dir}/toast.bmp"), &s, &px, w, h)?;
    let s = size(desk::panel_size())?;
    r.draw_panel(&s, k, Some(&b), &notes, "", Some(desk::Hit::Row(0)))?;
    write_bmp(&format!("{dir}/panel.bmp"), &s, &px, w, h)?;
    let fetch = |id, name: &str, got, total, speed, state| downloads::Download {
        id,
        name: name.into(),
        path: String::new(),
        got,
        total,
        speed,
        state,
    };
    let list = [
        fetch(1, "some-game-installer.exe", 3.1e8, 8.4e8, 1.2e7, downloads::State::Going),
        fetch(2, "photos.zip", 4.2e7, 1.3e8, 0.0, downloads::State::Paused),
        fetch(3, "report.pdf", 2.4e6, 2.4e6, 0.0, downloads::State::Done),
        fetch(4, "video.mp4", 0.0, 0.0, 0.0, downloads::State::Failed),
    ];
    let s = size(desk::panel_size())?;
    r.draw_downloads(&s, k, Some(&b), &list, Some(desk::Hit::DownloadButton(0, 1)))?;
    write_bmp(&format!("{dir}/downloads.bmp"), &s, &px, w, h)?;
    let l3 = desk::TopLayout { w: 900.0, h: 26.0 };
    let mut song = media::Media {
        title: "Sample song".into(),
        artist: "Some artist".into(),
        playing: true,
        position: 74.0,
        length: 213.0,
        at: Instant::now(),
        art: Some(std::sync::Arc::new(apps::Icon { w, h, px: px.clone() })),
        key: "art-sample".into(),
    };
    for (name, playing) in [("card", true), ("card_paused", false)] {
        song.playing = playing;
        let s = size(desk::card_size())?;
        r.draw_card(&s, k, Some(&b), &song, 1.0, Some(desk::Hit::Play))?;
        write_bmp(&format!("{dir}/{name}.bmp"), &s, &px, w, h)?;
    }
    for page in 0..guide::screens.len() {
        let s = size((guide::wide + pad * 2.0, guide::tall + pad * 2.0))?;
        r.draw_guide(&s, k, Some(&b), page, Some(true))?;
        write_bmp(&format!("{dir}/guide{page}.bmp"), &s, &px, w, h)?;
    }
    let sunny = weather::Weather {
        emoji: "\u{26C5}",
        now: "18\u{B0}".into(),
        detail: "Partly cloudy, 21\u{B0} / 12\u{B0}".into(),
        place: "Some city".into(),
    };
    let ten = widgets::Time { hour: 10, minute: 9, second: 35, date: clock.1.clone() };
    let looks = [Look::Clock(&ten), Look::Weather(&sunny), Look::Music(&song)];
    for (i, look) in looks.iter().enumerate() {
        let (a, c) = widgets::sizes[i];
        let s = size((a + pad * 2.0, c + pad * 2.0))?;
        r.draw_widget(&s, k, Some(&b), (a, c), look)?;
        write_bmp(&format!("{dir}/widget{i}.bmp"), &s, &px, w, h)?;
    }
    song.playing = true;
    for (name, ticker, quiet) in [("top", Some(&notes[0]), false), ("top_quiet", None, true)] {
        let s = size((l3.w, l3.h))?;
        let top = TopView {
            ticker,
            media: Some(&song),
            card_open: false,
            beat: 1.3,
            grow: 1.0,
            waiting: 2,
            quiet,
            box_open: false,
            hover: None,
            clock: &clock,
            notes: 2,
            panel_open: false,
            downloads_open: false,
            downloading: Some(0.37),
            fresh: quiet,
            settings_open: false,
            meters: Some(links::Meters { cpu: 0.12, memory: 0.48, battery: Some((0.87, false)) }),
        };
        r.draw_top(&s, k, Some(&b), &l3, &top)?;
        write_bmp(&format!("{dir}/{name}.bmp"), &s, &px, w, h)?;
    }
    let s = size((l3.w, l3.h))?;
    r.draw_top_simple(&s, k, Some(&b), &l3, &clock)?;
    write_bmp(&format!("{dir}/top_second.bmp"), &s, &px, w, h)?;
    let sample = settings::State {
        sliders: [0.62, 0.8, 0.4, zoom::to_slider(1.0), 0.5, 0.5, 0.5, 1.0, 0.4, 0.5, 1.0]
            .map(Some),
        muted: false,
        toggles: [
            Some(true),
            Some(true),
            Some(true),
            Some(false),
            Some(true),
            Some(true),
            Some(false),
            Some(true),
            Some(true),
            Some(false),
            Some(true),
            Some(false),
            Some(false),
            Some(true),
            Some(true),
            Some(true),
            Some(true),
            Some(true),
            Some(true),
            Some(true),
            Some(true),
            Some(true),
            Some(false),
            Some(true),
            Some(true),
            Some(true),
            Some(true),
            Some(true),
            Some(true),
            Some(true),
            Some(true),
            Some(false),
        ],
    };
    use crate::ask::{ask_h, ask_w, Question};
    let s = size((ask_w + pad * 2.0, ask_h + pad * 2.0))?;
    let update = Question::Update { tag: "1.7".into(), link: String::new() };
    r.draw_ask(&s, k, Some(&b), &update, Some(true))?;
    write_bmp(&format!("{dir}/update.bmp"), &s, &px, w, h)?;
    let body = "Using 34% of the processor for 2 minutes".into();
    let hog = Question::Hog { pid: 0, name: "miner.exe".into(), glyph: "\u{E950}", body };
    r.draw_ask(&s, k, Some(&b), &hog, None)?;
    write_bmp(&format!("{dir}/hog.bmp"), &s, &px, w, h)?;
    let frozen = Question::Frozen { pid: 0, name: "Discord.exe".into() };
    r.draw_ask(&s, k, Some(&b), &frozen, Some(false))?;
    write_bmp(&format!("{dir}/frozen.bmp"), &s, &px, w, h)?;
    let told = Question::Told {
        title: "Glint is up to date".into(),
        body: "You have the newest version, 1.8.1.".into(),
    };
    r.draw_ask(&s, k, Some(&b), &told, Some(false))?;
    write_bmp(&format!("{dir}/told.bmp"), &s, &px, w, h)?;
    let (lw, lh) = (1280.0, 720.0);
    let s = Surface::new(lw as i32, lh as i32)?;
    let view = crate::leave::View { asked: 3, picked: 3, hover: Some(1), left: 27 };
    r.draw_leave(
        &s,
        1.0,
        picture.as_ref().map(|p| desk::slice(p, &mon, &mon)).as_ref(),
        (lw, lh),
        &view,
    )?;
    write_bmp(&format!("{dir}/leave.bmp"), &s, &px, w, h)?;
    for page in desk::forms {
        let s = size(desk::settings_size())?;
        r.draw_settings(&s, k, Some(&b), page, &sample, Some(desk::Hit::Flip(1)))?;
        write_bmp(&format!("{dir}/settings_{}.bmp", page.title()), &s, &px, w, h)?;
    }
    for (name, hover, height) in
        [("pearl", false, 34.0), ("pearl_hover", true, 34.0), ("pearl_tall", false, 48.0)]
    {
        let l = desk::BarLayout { w: 420.0, h: height, tail: Default::default() };
        let bar = size((l.w, l.h))?;
        r.draw_bar(
            &bar,
            k,
            Some(&b),
            &l,
            &BarView {
                snap: &snap,
                pins: &pinned,
                order: &[],
                held: None,
                hover: None,
                slots: &HashMap::new(),
                calls: &HashMap::new(),
                progress: &HashMap::new(),
                sounds: &[],
                say: None,
                shelf: &[],
                drawer_open: false,
                desktop: 0,
                net: (0.0, 0.0),
            },
        )?;
        let pearl = size(desk::pearl_window(&l).0)?;
        r.draw_pearl(&pearl, k, Some(&b), &l, hover as u8 as f32)?;
        let all = size((l.w, l.h + 24.0))?;
        unsafe {
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = AlphaBlend(
                all.dc,
                0,
                all.h - bar.h,
                bar.w,
                bar.h,
                bar.dc,
                0,
                0,
                bar.w,
                bar.h,
                blend,
            );
            let x = (desk::pearl_x * k) as i32;
            let _ = AlphaBlend(
                all.dc,
                x,
                all.h - pearl.h,
                pearl.w,
                pearl.h,
                pearl.dc,
                0,
                0,
                pearl.w,
                pearl.h,
                blend,
            );
        }
        write_bmp(&format!("{dir}/{name}.bmp"), &all, &px, w, h)?;
    }
    // pages, with made-up names and addresses
    let row = |glyph, title: &str, detail: &str, on, value, act| links::Item {
        glyph,
        title: title.into(),
        detail: detail.into(),
        verb: "Connect",
        on,
        value,
        act,
    };
    let join = || links::Do::JoinWifi(String::new());
    let pages = [
        (
            links::Page::Wifi,
            links::Info {
                items: vec![
                    row(
                        "\u{E701}",
                        "Home network",
                        "Connected, 92%",
                        true,
                        None,
                        links::Do::LeaveWifi,
                    ),
                    row("\u{E701}", "Home network 5G", "Saved, 80%", false, None, join()),
                    row("\u{E701}", "Coffee shop", "54%, open", false, None, join()),
                ],
                note: "3 networks".into(),
                ..Default::default()
            },
        ),
        (
            links::Page::Network,
            links::Info {
                items: (0..14)
                    .map(|i| {
                        row(
                            "",
                            ["firefox", "Discord", "steam"][i / 5],
                            &format!("203.0.113.{}:443", i + 10),
                            i < 12,
                            None,
                            links::Do::Nothing,
                        )
                    })
                    .collect(),
                note: "12 open, 2 other, 31 listening".into(),
                adapter: "Wi-Fi, 1.2 Gbps link".into(),
                history: (0..45)
                    .map(|i| {
                        let t = i as f32;
                        (4e7 * (1.0 + (t / 5.0).sin()) + 6e6, 9e6 * (1.0 + (t / 3.0).cos()))
                    })
                    .collect(),
            },
        ),
        (
            links::Page::System,
            links::Info {
                items: vec![
                    row("\u{E950}", "Processor", "23%", false, Some(0.23), links::Do::Nothing),
                    row(
                        "\u{E964}",
                        "Memory",
                        "14.2 GB of 31.9 GB",
                        false,
                        Some(0.45),
                        links::Do::Nothing,
                    ),
                    row(
                        "\u{EDA2}",
                        "Drive C",
                        "210.4 GB free",
                        false,
                        Some(0.77),
                        links::Do::Nothing,
                    ),
                    row("\u{E9D9}", "Task Manager", "", false, None, links::Do::Open("")),
                ],
                ..Default::default()
            },
        ),
    ];
    for (page, info) in &pages {
        let s = size(desk::settings_size())?;
        let hover = Some(desk::Hit::Item(1));
        let hover = hover.filter(|_| *page == links::Page::Wifi);
        r.draw_page(&s, k, Some(&b), &PageView { page: *page, info, first: 0, hover })?;
        write_bmp(&format!("{dir}/page_{}.bmp", page.title()), &s, &px, w, h)?;
    }
    Ok(())
}
