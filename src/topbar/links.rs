// runs on its own thread, and only while a page is open

use crate::feed::{exe_path, Feed, WM_FEED};
use crate::theme;
use std::collections::HashMap;
use std::ffi::c_void;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Win32::Devices::Bluetooth::*;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Devices::Properties::DEVPROPTYPE;
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::WiFi::*;
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const max_points: usize = 60;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Main,
    Options,
    Look,
    // the switches that used to crowd Look, one page each
    Effects,
    Bar,
    Desktop,
    Themes,
    Fonts,
    Wifi,
    Bluetooth,
    Sound,
    Network,
    System,
}

impl Page {
    // the ones with sliders and switches instead of a list
    pub fn is_form(self) -> bool {
        matches!(
            self,
            Page::Main | Page::Options | Page::Look | Page::Effects | Page::Bar | Page::Desktop
        )
    }

    pub fn title(self) -> &'static str {
        match self {
            Page::Main => "Settings",
            Page::Options => "Options",
            Page::Look => "Look",
            Page::Effects => "Effects",
            Page::Bar => "Taskbar",
            Page::Desktop => "Desktop",
            Page::Themes => "Themes",
            Page::Fonts => "Font",
            Page::Wifi => "Wi-Fi",
            Page::Bluetooth => "Bluetooth",
            Page::Sound => "Play sound on",
            Page::Network => "Network",
            Page::System => "System",
        }
    }

    pub fn uri(self) -> &'static str {
        match self {
            Page::Main | Page::Options => "ms-settings:",
            Page::Look | Page::Themes => "ms-settings:personalization",
            Page::Effects => "ms-settings:colors",
            Page::Bar => "ms-settings:taskbar",
            Page::Desktop => "ms-settings:personalization-background",
            Page::Fonts => "ms-settings:fonts",
            Page::Wifi => "ms-settings:network-wifi",
            Page::Bluetooth => "ms-settings:bluetooth",
            Page::Sound => "ms-settings:sound",
            Page::Network => "ms-settings:network-status",
            Page::System => "ms-settings:about",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Do {
    Nothing,
    JoinWifi(String),
    LeaveWifi,
    ConnectBt(u64),
    DisconnectBt(u64),
    PlayOn(String),
    Theme(String),
    KeepTheme,
    ThemeFolder,
    Font(String),
    Open(&'static str),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub glyph: &'static str,
    pub title: String,
    pub detail: String,
    // shown instead of `detail` while hovered
    pub verb: &'static str,
    pub on: bool,
    pub value: Option<f32>,
    pub act: Do,
}

impl Item {
    fn new(glyph: &'static str, title: impl Into<String>, detail: impl Into<String>) -> Self {
        Item {
            glyph,
            title: title.into(),
            detail: detail.into(),
            verb: "",
            on: false,
            value: None,
            act: Do::Nothing,
        }
    }

    fn act(mut self, verb: &'static str, act: Do) -> Self {
        self.verb = verb;
        self.act = act;
        self
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Info {
    pub items: Vec<Item>,
    pub note: String,
    pub adapter: String,
    // (download, upload) in bits per second, oldest first.
    pub history: Vec<(f32, f32)>,
}

pub enum Ask {
    Open(Page),
    Act(Do),
}

// ---- Wi-Fi ----

struct Wlan(HANDLE);

impl Drop for Wlan {
    fn drop(&mut self) {
        unsafe { WlanCloseHandle(self.0, None) };
    }
}

fn wlan() -> Option<(Wlan, GUID)> {
    unsafe {
        let (mut version, mut h) = (0, HANDLE::default());
        if WlanOpenHandle(2, None, &mut version, &mut h) != 0 {
            return None;
        }
        let w = Wlan(h);
        let mut list = std::ptr::null_mut();
        if WlanEnumInterfaces(h, None, &mut list) != 0 || list.is_null() {
            return None;
        }
        let first = ((*list).dwNumberOfItems > 0).then(|| (*list).InterfaceInfo[0].InterfaceGuid);
        WlanFreeMemory(list as *const _);
        first.map(|g| (w, g))
    }
}

fn wide(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
}

fn scan_wifi() {
    if let Some((w, g)) = wlan() {
        unsafe { WlanScan(w.0, &g, None, None, None) };
    }
}

fn wifi() -> Info {
    let Some((w, g)) = wlan() else {
        return Info { note: "No Wi-Fi adapter".into(), ..Default::default() };
    };
    let mut items: Vec<(u32, Item)> = Vec::new();
    unsafe {
        let mut list = std::ptr::null_mut();
        let r = WlanGetAvailableNetworkList(w.0, &g, 0, None, &mut list);
        if r == ERROR_ACCESS_DENIED.0 {
            let row =
                Item::new("\u{E819}", "Allow location access", "Windows needs it to list Wi-Fi")
                    .act("Open settings", Do::Open("ms-settings:privacy-location"));
            return Info { items: vec![row], ..Default::default() };
        }
        if r != 0 || list.is_null() {
            return Info { note: "Wi-Fi is off or not ready".into(), ..Default::default() };
        }
        let n = (*list).dwNumberOfItems as usize;
        let all = std::slice::from_raw_parts((*list).Network.as_ptr(), n);
        for net in all {
            let len = (net.dot11Ssid.uSSIDLength as usize).min(32);
            let name = String::from_utf8_lossy(&net.dot11Ssid.ucSSID[..len]).to_string();
            if name.is_empty() {
                continue;
            }
            let on = net.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0;
            let profile = wide(&net.strProfileName);
            let saved = !profile.is_empty();
            let signal = net.wlanSignalQuality;
            let lock = if net.bSecurityEnabled.as_bool() { "" } else { ", open" };
            let mut item = Item::new("\u{E701}", name.clone(), "");
            item.on = on;
            item.detail = match (on, saved) {
                (true, _) => format!("Connected, {signal}%"),
                (_, true) => format!("Saved, {signal}%"),
                _ => format!("{signal}%{lock}"),
            };
            item = match (on, saved) {
                (true, _) => item.act("Disconnect", Do::LeaveWifi),
                (_, true) => item.act("Connect", Do::JoinWifi(profile)),
                // Windows asks for the password itself.
                _ => item.act("Join in Windows", Do::Open("ms-availablenetworks:")),
            };
            let order = signal
                + if on {
                    1000
                } else if saved {
                    500
                } else {
                    0
                };
            match items.iter_mut().find(|(_, i)| i.title == name) {
                Some(old) if old.0 < order => *old = (order, item),
                Some(_) => {}
                None => items.push((order, item)),
            }
        }
        WlanFreeMemory(list as *const _);
    }
    items.sort_by_key(|i| std::cmp::Reverse(i.0));
    let items: Vec<Item> = items.into_iter().map(|i| i.1).collect();
    Info { note: format!("{} networks", items.len()), items, ..Default::default() }
}

fn join_wifi(profile: &str) -> bool {
    let Some((w, g)) = wlan() else { return false };
    let name = HSTRING::from(profile);
    let p = WLAN_CONNECTION_PARAMETERS {
        wlanConnectionMode: wlan_connection_mode_profile,
        strProfile: PCWSTR(name.as_ptr()),
        pDot11Ssid: std::ptr::null_mut(),
        pDesiredBssidList: std::ptr::null_mut(),
        dot11BssType: dot11_BSS_type_any,
        dwFlags: 0,
    };
    unsafe { WlanConnect(w.0, &g, &p, None) == 0 }
}

fn leave_wifi() -> bool {
    wlan().is_some_and(|(w, g)| unsafe { WlanDisconnect(w.0, &g, None) == 0 })
}

// ---- sound outputs ----

fn outputs() -> Info {
    let list = || -> Result<Vec<Item>> {
        unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let now = all.GetDefaultAudioEndpoint(eRender, eConsole).and_then(|d| d.GetId());
            let now = now.map(take).unwrap_or_default();
            let found = all.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            let mut items = Vec::new();
            for i in 0..found.GetCount()? {
                let d = found.Item(i)?;
                let id = take(d.GetId()?);
                let name = friendly_name(&d)?;
                let on = id == now;
                let mut item = Item::new("\u{E7F5}", name, if on { "In use" } else { "" });
                item.on = on;
                items.push(if on { item } else { item.act("Use this", Do::PlayOn(id)) });
            }
            Ok(items)
        }
    };
    let items = list().unwrap_or_default();
    let note = if items.is_empty() { "No sound outputs".into() } else { String::new() };
    Info { items, note, ..Default::default() }
}

fn friendly_name(d: &IMMDevice) -> Result<String> {
    unsafe {
        let name = d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?;
        PropVariantToStringAlloc(&name).map(take)
    }
}

// what sound plays on now
pub fn output_name() -> Result<String> {
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        friendly_name(&all.GetDefaultAudioEndpoint(eRender, eConsole)?)
    }
}

fn take(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

// Windows has no public way to do this, so it goes through the one its own
// settings use. It could change in some future version.
fn play_on(id: &str) -> bool {
    const policy: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const face: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
    type Set = unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT;
    let id = HSTRING::from(id);
    let set = || -> Result<()> {
        unsafe {
            let base: IUnknown = CoCreateInstance(&policy, None, CLSCTX_ALL)?;
            let mut p = std::ptr::null_mut();
            base.query(&face, &mut p).ok()?;
            let config = IUnknown::from_raw(p);
            let table = *(p as *const *const usize);
            let set_default: Set = std::mem::transmute(*table.add(13));
            for role in [eConsole, eMultimedia, eCommunications] {
                set_default(config.as_raw(), PCWSTR(id.as_ptr()), role).ok()?;
            }
            Ok(())
        }
    };
    set().is_ok()
}

// ---- Bluetooth ----

const BATTERY: DEVPROPKEY =
    DEVPROPKEY { fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5), pid: 2 };

// (the device's id, which has its address in it, and its battery)
fn batteries() -> Vec<(String, u8)> {
    let mut out = Vec::new();
    for family in [w!("BTHENUM"), w!("BTHLE"), w!("BTHLEDEVICE")] {
        let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
        let mut n = 0;
        unsafe {
            if CM_Get_Device_ID_List_SizeW(&mut n, family, flags) != CR_SUCCESS {
                continue;
            }
            let mut list = vec![0u16; n as usize];
            if CM_Get_Device_ID_ListW(family, &mut list, flags) != CR_SUCCESS {
                continue;
            }
            for id in list.split(|&c| c == 0).filter(|id| !id.is_empty()) {
                let name: Vec<u16> = id.iter().copied().chain([0]).collect();
                let (mut node, mut kind, mut level, mut len) = (0, DEVPROPTYPE(0), 0u8, 1);
                let found =
                    CM_Locate_DevNodeW(&mut node, PCWSTR(name.as_ptr()), CM_LOCATE_DEVNODE_NORMAL)
                        == CR_SUCCESS
                        && CM_Get_DevNode_PropertyW(
                            node,
                            &BATTERY,
                            &mut kind,
                            Some(&mut level),
                            &mut len,
                            0,
                        ) == CR_SUCCESS;
                if found && len == 1 && level <= 100 {
                    out.push((String::from_utf16_lossy(id).to_lowercase(), level));
                }
            }
        }
    }
    out
}

fn bluetooth() -> Info {
    let mut items: Vec<Item> = Vec::new();
    let levels = batteries();
    let battery = |address: u64| {
        let address = format!("{address:012x}");
        levels.iter().find(|l| l.0.contains(&address)).map(|l| l.1)
    };
    let found = |q: Result<HSTRING>| -> Result<Vec<HSTRING>> {
        let all = DeviceInformation::FindAllAsyncAqsFilter(&q?)?.join()?;
        (&all).into_iter().map(|d| d.Id()).collect()
    };
    let mut push = |name: String, on: bool, address: u64, classic: bool| {
        if name.is_empty() || items.iter().any(|i| i.title == name) {
            return;
        }
        let detail = match (on, battery(address)) {
            (true, Some(level)) => format!("Connected, battery {level}%"),
            (true, None) => "Connected".to_string(),
            (false, _) => "Paired".to_string(),
        };
        let mut i = Item::new("\u{E702}", name, detail);
        i.on = on;
        items.push(match (classic, on) {
            (true, true) => i.act("Disconnect", Do::DisconnectBt(address)),
            (true, false) => i.act("Connect", Do::ConnectBt(address)),
            _ => i.act("Open in Windows", Do::Open("ms-settings:bluetooth")),
        });
    };
    for id in found(BluetoothDevice::GetDeviceSelectorFromPairingState(true)).unwrap_or_default() {
        if let Ok(d) = BluetoothDevice::FromIdAsync(&id).and_then(|a| a.join()) {
            let on = d.ConnectionStatus() == Ok(BluetoothConnectionStatus::Connected);
            push(
                d.Name().unwrap_or_default().to_string(),
                on,
                d.BluetoothAddress().unwrap_or(0),
                true,
            );
        }
    }
    for id in found(BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)).unwrap_or_default()
    {
        if let Ok(d) = BluetoothLEDevice::FromIdAsync(&id).and_then(|a| a.join()) {
            let on = d.ConnectionStatus() == Ok(BluetoothConnectionStatus::Connected);
            let address = d.BluetoothAddress().unwrap_or(0);
            push(d.Name().unwrap_or_default().to_string(), on, address, false);
        }
    }
    items.sort_by(|a, b| {
        b.on.cmp(&a.on).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    let note = match items.len() {
        0 => "No paired devices".to_string(),
        n => format!("{n} paired, {} connected", items.iter().filter(|i| i.on).count()),
    };
    items.push(
        Item::new("\u{E710}", "Add a device", "")
            .act("Open in Windows", Do::Open("ms-settings:bluetooth")),
    );
    Info { items, note, ..Default::default() }
}

const BT_AUDIO: GUID = GUID::from_u128(0x7fa06c40_b8f6_4c7e_8556_e8c33a12e54d);

// Asks the Bluetooth audio driver to connect or disconnect this device.
// Returns false when the device has no Bluetooth audio endpoint.
fn bt_audio(address: u64, connect: bool) -> bool {
    let wanted = format!("{address:012x}");
    let mut done = false;
    unsafe {
        let Ok(all) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return false;
        };
        let states = DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0);
        let Ok(list) = all.EnumAudioEndpoints(eAll, states) else {
            return false;
        };
        for i in 0..list.GetCount().unwrap_or(0) {
            let one = || -> Result<bool> {
                let topology: IDeviceTopology = list.Item(i)?.Activate(CLSCTX_ALL, None)?;
                let part: IPart = topology.GetConnector(0)?.GetConnectedTo()?.cast()?;
                let id = part.GetTopologyObject()?.GetDeviceId()?;
                let text = id.to_string().unwrap_or_default().to_lowercase();
                let device = all.GetDevice(id);
                CoTaskMemFree(Some(id.0 as *const _));
                if !text.contains("bth") || !text.contains(&wanted) {
                    return Ok(false);
                }
                let ks: IKsControl = device?.Activate(CLSCTX_ALL, None)?;
                let mut p = KSIDENTIFIER::default();
                p.Anonymous.Anonymous =
                    KSIDENTIFIER_0_0 { Set: BT_AUDIO, Id: if connect { 0 } else { 1 }, Flags: 1 };
                let mut got = 0;
                ks.KsProperty(
                    &p,
                    size_of::<KSIDENTIFIER>() as u32,
                    std::ptr::null_mut(),
                    0,
                    &mut got,
                )?;
                Ok(true)
            };
            done |= one().unwrap_or(false);
        }
    }
    done
}

fn bt_drop(address: u64) -> bool {
    const IOCTL_BTH_DISCONNECT_DEVICE: u32 = 0x41000C;
    unsafe {
        let params =
            BLUETOOTH_FIND_RADIO_PARAMS { dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32 };
        let mut radio = HANDLE::default();
        let Ok(find) = BluetoothFindFirstRadio(&params, &mut radio) else {
            return false;
        };
        let mut n = 0;
        let ok = DeviceIoControl(
            radio,
            IOCTL_BTH_DISCONNECT_DEVICE,
            Some(&address as *const _ as *const _),
            8,
            None,
            0,
            Some(&mut n),
            None,
        )
        .is_ok();
        let _ = CloseHandle(radio);
        let _ = BluetoothFindRadioClose(find);
        ok
    }
}

// ---- network ----

// the adapter traffic currently goes through: name, link speed, bytes in, bytes out
fn adapter() -> Option<(String, u64, u64, u64)> {
    unsafe {
        let mut index = 0;
        // only looks up the local routing table; nothing is sent
        if GetBestInterface(u32::from_ne_bytes([1, 1, 1, 1]), &mut index) != 0 {
            return None;
        }
        let mut row = MIB_IF_ROW2 { InterfaceIndex: index, ..Default::default() };
        if GetIfEntry2(&mut row).0 != 0 {
            return None;
        }
        Some((wide(&row.Alias), row.ReceiveLinkSpeed, row.InOctets, row.OutOctets))
    }
}

// bytes in and out so far
pub fn traffic() -> Option<(u64, u64)> {
    adapter().map(|a| (a.2, a.3))
}

pub fn rate(bits: f32) -> String {
    match bits {
        b if b >= 1e9 => format!("{:.1} Gbps", b / 1e9),
        b if b >= 1e6 => format!("{:.1} Mbps", b / 1e6),
        b => format!("{:.0} Kbps", b / 1e3),
    }
}

#[derive(Debug, PartialEq)]
struct Tcp {
    remote: SocketAddr,
    state: u32,
    pid: u32,
}

const LISTEN: u32 = 2;
const ESTABLISHED: u32 = 5;

fn state_name(s: u32) -> &'static str {
    match s {
        3 | 4 => "Connecting",
        ESTABLISHED => "Open",
        6..=10 => "Closing",
        11 => "Waiting",
        _ => "Closed",
    }
}

fn tcp_table(family: u32) -> Vec<u8> {
    unsafe {
        let mut size = 0;
        for _ in 0..4 {
            let mut buf = vec![0u8; size as usize + 4096];
            size = buf.len() as u32;
            let r = GetExtendedTcpTable(
                Some(buf.as_mut_ptr() as *mut _),
                &mut size,
                false,
                family,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            );
            match r {
                0 => return buf,
                r if r == ERROR_INSUFFICIENT_BUFFER.0 => continue,
                _ => break,
            }
        }
    }
    Vec::new()
}

fn parse_tcp(buf: &[u8], v6: bool) -> Vec<Tcp> {
    let size = if v6 { 56 } else { 24 };
    let Some(head) = buf.get(..4) else {
        return Vec::new();
    };
    let n = u32::from_le_bytes(head.try_into().unwrap()) as usize;
    buf[4..]
        .chunks_exact(size)
        .take(n)
        .map(|r| {
            let at = |o: usize| u32::from_le_bytes(r[o..o + 4].try_into().unwrap());
            let port = |o: usize| u16::from_be_bytes([r[o], r[o + 1]]);
            if v6 {
                let ip: [u8; 16] = r[24..40].try_into().unwrap();
                let ip = Ipv6Addr::from(ip);
                Tcp { remote: SocketAddr::from((ip, port(44))), state: at(48), pid: at(52) }
            } else {
                let ip = Ipv4Addr::new(r[12], r[13], r[14], r[15]);
                Tcp { remote: SocketAddr::from((ip, port(16))), state: at(0), pid: at(20) }
            }
        })
        .collect()
}

fn process(pid: u32, names: &mut HashMap<u32, String>) -> String {
    names
        .entry(pid)
        .or_insert_with(|| match pid {
            0 => "Finished".into(),
            4 => "System".into(),
            _ => exe_path(pid)
                .and_then(|p| {
                    Some(std::path::Path::new(&p).file_stem()?.to_string_lossy().to_string())
                })
                .unwrap_or_else(|| format!("Process {pid}")),
        })
        .clone()
}

fn connections(names: &mut HashMap<u32, String>) -> (Vec<Item>, String) {
    let mut all = parse_tcp(&tcp_table(AF_INET.0 as u32), false);
    all.extend(parse_tcp(&tcp_table(AF_INET6.0 as u32), true));
    let listening = all.iter().filter(|t| t.state == LISTEN).count();
    all.retain(|t| t.state != LISTEN);
    let mut rows: Vec<(bool, bool, String, Tcp)> = all
        .into_iter()
        .map(|t| (t.state != ESTABLISHED, t.remote.ip().is_loopback(), process(t.pid, names), t))
        .collect();
    rows.sort_by(|a, b| {
        (a.0, a.1, a.2.to_lowercase(), a.3.remote).cmp(&(b.0, b.1, b.2.to_lowercase(), b.3.remote))
    });
    let open = rows.iter().filter(|r| !r.0).count();
    let note = format!("{open} open, {} other, {listening} listening", rows.len() - open);
    let items = rows
        .into_iter()
        .map(|(_, _, name, t)| {
            let mut i = Item::new("", name, t.remote.to_string());
            i.on = t.state == ESTABLISHED;
            if !i.on {
                i.detail = format!("{}  {}", state_name(t.state), t.remote);
            }
            i
        })
        .collect();
    (items, note)
}

// ---- system ----

fn times() -> (u64, u64) {
    let (mut idle, mut kernel, mut user) = Default::default();
    unsafe {
        let _ = GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user));
    }
    let n = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    (n(idle), n(kernel) + n(user)) // kernel time includes idle time
}

fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
}

// how busy the processor was since `last`
fn cpu(last: &mut (u64, u64)) -> f32 {
    let now = times();
    let (idle, total) = (now.0.saturating_sub(last.0), now.1.saturating_sub(last.1));
    *last = now;
    if total > 0 {
        1.0 - idle as f32 / total as f32
    } else {
        0.0
    }
}

// what the top bar shows, from 0 to 1. The battery is only there on laptops, with
// whether it's charging
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Meters {
    pub cpu: f32,
    pub memory: f32,
    pub battery: Option<(f32, bool)>,
}

pub fn meters(last: &mut (u64, u64)) -> Meters {
    // whole percents, so it only redraws when what it shows changes
    let round = |v: f32| (v.clamp(0.0, 1.0) * 100.0).round() / 100.0;
    let mut m =
        MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let memory = match unsafe { GlobalMemoryStatusEx(&mut m) } {
        Ok(()) if m.ullTotalPhys > 0 => 1.0 - m.ullAvailPhys as f32 / m.ullTotalPhys as f32,
        _ => 0.0,
    };
    let mut p = SYSTEM_POWER_STATUS::default();
    let known = unsafe { GetSystemPowerStatus(&mut p).is_ok() };
    // 128 means there's no battery, and 255 that it isn't known
    let battery = (known && p.BatteryFlag & 128 == 0 && p.BatteryLifePercent <= 100)
        .then(|| (p.BatteryLifePercent as f32 / 100.0, p.ACLineStatus == 1));
    Meters { cpu: round(cpu(last)), memory: round(memory), battery }
}

fn system(last: &mut (u64, u64)) -> Info {
    let cpu = cpu(last);
    let bar = |glyph, title: &str, detail: String, v: f32| {
        let mut i = Item::new(glyph, title, detail);
        i.value = Some(v.clamp(0.0, 1.0));
        i
    };
    let mut items = vec![bar("\u{E950}", "Processor", format!("{:.0}%", cpu * 100.0), cpu)];
    unsafe {
        let mut m =
            MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if GlobalMemoryStatusEx(&mut m).is_ok() && m.ullTotalPhys > 0 {
            let used = m.ullTotalPhys - m.ullAvailPhys;
            let text = format!("{} of {}", gb(used), gb(m.ullTotalPhys));
            items.push(bar("\u{E964}", "Memory", text, used as f32 / m.ullTotalPhys as f32));
        }
        let (mut free, mut size) = (0u64, 0u64);
        if GetDiskFreeSpaceExW(w!("C:\\"), Some(&mut free), Some(&mut size), None).is_ok()
            && size > 0
        {
            items.push(bar(
                "\u{EDA2}",
                "Drive C",
                format!("{} free", gb(free)),
                1.0 - free as f32 / size as f32,
            ));
        }
        let up = GetTickCount64() / 60_000;
        let text = format!("{}d {}h {}m", up / 1440, up / 60 % 24, up % 60);
        items.push(Item::new("\u{E823}", "Time since start", text));
    }
    items.push(Item::new("\u{E9D9}", "Task Manager", "").act("Open", Do::Open("taskmgr.exe")));
    Info { items, ..Default::default() }
}

fn themes() -> Info {
    let mut items: Vec<Item> = Vec::new();
    for (name, text) in theme::list() {
        let on = theme::in_use(&text);
        let mut i = Item::new("\u{E790}", name, if on { "In use" } else { "" });
        i.on = on;
        items.push(i.act("Use this", Do::Theme(text)));
    }
    items.push(Item::new("\u{E74E}", "Save this look", "").act("Save", Do::KeepTheme));
    items.push(Item::new("\u{E8B7}", "Themes folder", "").act("Open", Do::ThemeFolder));
    Info { items, ..Default::default() }
}

// every font there is, with the usual one first so it's easy to go back to
fn fonts() -> Info {
    let now = theme::font();
    let usual = Item::new("\u{E8D2}", "Segoe UI", if now.is_empty() { "In use" } else { "Usual" });
    let mut items =
        vec![Item { on: now.is_empty(), ..usual }.act("Use this", Do::Font(String::new()))];
    for name in crate::render::families().into_iter().filter(|n| n != "Segoe UI") {
        let on = name == now;
        let mut i = Item::new("\u{E8D2}", name.clone(), if on { "In use" } else { "" });
        i.on = on;
        items.push(i.act("Use this", Do::Font(name)));
    }
    items.push(Item::new("\u{E8B7}", "Add a font file", "").act("Open", Do::ThemeFolder));
    Info { items, ..Default::default() }
}

pub fn watch(tx: Sender<Feed>, target: isize) -> Sender<Ask> {
    let (send, rx) = channel::<Ask>();
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mut page = Page::Main;
        let mut names = HashMap::new();
        let mut cpu = times();
        let mut history: Vec<(f32, f32)> = Vec::new();
        let mut counted: Option<(Instant, String, u64, u64)> = None;
        let mut status: Option<(String, Instant)> = None;
        loop {
            // sleep until asked while no page needs info
            let wait = match page {
                p if p.is_form() || p == Page::Fonts => Duration::from_secs(3600),
                Page::Network | Page::System => Duration::from_millis(1000),
                _ => Duration::from_millis(2500),
            };
            match rx.recv_timeout(wait) {
                Ok(Ask::Open(p)) => {
                    page = p;
                    status = None;
                    match p {
                        Page::Wifi => scan_wifi(),
                        Page::System => cpu = times(),
                        Page::Network => {
                            names.clear();
                            history.clear();
                            counted = None;
                        }
                        _ => {}
                    }
                }
                Ok(Ask::Act(a)) => {
                    let text = match a {
                        Do::JoinWifi(p) if join_wifi(&p) => "Connecting...",
                        Do::LeaveWifi if leave_wifi() => "Disconnecting...",
                        Do::ConnectBt(x) if bt_audio(x, true) => "Connecting...",
                        Do::DisconnectBt(x) if bt_audio(x, false) || bt_drop(x) => {
                            "Disconnecting..."
                        }
                        Do::PlayOn(id) if play_on(&id) => "Switched",
                        Do::ConnectBt(_) => "Turn the device on; it connects by itself",
                        _ => "That didn't work",
                    };
                    status = Some((text.into(), Instant::now()));
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let mut info = match page {
                Page::Main
                | Page::Options
                | Page::Look
                | Page::Effects
                | Page::Bar
                | Page::Desktop => continue,
                Page::Themes => themes(),
                Page::Fonts => fonts(),
                Page::Sound => outputs(),
                Page::Wifi => wifi(),
                Page::Bluetooth => bluetooth(),
                Page::System => system(&mut cpu),
                Page::Network => {
                    let now = Instant::now();
                    let mut name = "No connection".to_string();
                    if let Some((alias, link, down, up)) = adapter() {
                        if let Some((then, old, d0, u0)) = &counted {
                            let s = now.duration_since(*then).as_secs_f32();
                            // skip the first reading after switching adapters
                            if *old == alias && s > 0.2 {
                                let bits = |a: u64, b: u64| a.saturating_sub(b) as f32 * 8.0 / s;
                                history.push((bits(down, *d0), bits(up, *u0)));
                                if history.len() > max_points {
                                    history.remove(0);
                                }
                            }
                        }
                        name = format!("{alias}, {} link", rate(link as f32));
                        counted = Some((now, alias, down, up));
                    }
                    let (items, note) = connections(&mut names);
                    Info { items, note, adapter: name, history: history.clone() }
                }
            };
            if let Some((text, at)) = &status {
                if at.elapsed() < Duration::from_secs(5) {
                    info.note = text.clone();
                }
            }
            if tx.send(Feed::Page(page, info)).is_err() {
                return;
            }
            unsafe {
                let _ = PostMessageW(Some(HWND(target as *mut _)), WM_FEED, WPARAM(0), LPARAM(0));
            }
        }
    });
    send
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meters_read_this_pc() {
        let mut last = times();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let m = meters(&mut last);
        assert!((0.0..=1.0).contains(&m.cpu));
        assert!(m.memory > 0.0 && m.memory < 1.0);
        assert!(m.battery.is_none_or(|b| (0.0..=1.0).contains(&b.0)));
    }

    #[test]
    fn reads_tcp_rows() {
        let mut b = 1u32.to_le_bytes().to_vec();
        b.extend(5u32.to_le_bytes()); // state
        b.extend([127, 0, 0, 1, 0, 80, 0, 0]);
        b.extend([93, 184, 216, 34, 0x01, 0xBB, 0, 0]); // port 443, network order
        b.extend(77u32.to_le_bytes());
        b.extend([0; 40]); // spare buffer space must be ignored
        let rows = parse_tcp(&b, false);
        assert_eq!(
            rows,
            vec![Tcp { remote: "93.184.216.34:443".parse().unwrap(), state: 5, pid: 77 }]
        );
        assert!(parse_tcp(&[], false).is_empty());
    }

    #[test]
    fn reads_tcp6_rows() {
        let mut b = 1u32.to_le_bytes().to_vec();
        let mut row = [0u8; 56];
        row[39] = 1; // ::1
        row[44..46].copy_from_slice(&[0x1F, 0x90]);
        row[48] = 2;
        row[52] = 9;
        b.extend(row);
        assert_eq!(
            parse_tcp(&b, true),
            vec![Tcp { remote: "[::1]:8080".parse().unwrap(), state: 2, pid: 9 }]
        );
    }

    #[test]
    fn rates_read_well() {
        assert_eq!(rate(12_340_000.0), "12.3 Mbps");
        assert_eq!(rate(800.0), "1 Kbps");
        assert_eq!(rate(1.2e9), "1.2 Gbps");
    }
}
