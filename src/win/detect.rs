//! Finds the screens, which graphics chip drives each one, which chip games use, which chips
//! can encode video, and which program is in front.

use windows::Graphics::Capture::GraphicsCaptureSession;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_SUCCESS, HWND, LPARAM, LUID, RECT,
};
use windows::Win32::Graphics::DXCore::{
    DXCoreCreateAdapterFactory, IDXCoreAdapter, IDXCoreAdapterFactory, IsIntegrated,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    IDXGIAdapter1, IDXGIFactory1, IDXGIFactory6,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTONULL, MONITORINFO, MONITORINFOEXW, MonitorFromWindow,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::Performance::*;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetExitCodeProcess, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect,
    GetWindowThreadProcessId, IsWindowVisible, IsZoomed, MONITORINFOF_PRIMARY, WS_THICKFRAME,
};
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, Result};

use super::encoder::hardware_encoder_names;
use crate::plan::{Chip, Screen};

/// Below this much memory of its own, a chip probably shares the PC's RAM. Only used when
/// Windows does not say, because AMD's built-in chips may set aside this much or more.
const INTEGRATED_BELOW: usize = 512 * 1024 * 1024;

pub fn luid_id(luid: LUID) -> i64 {
    (i64::from(luid.HighPart) << 32) | i64::from(luid.LowPart)
}

fn id_luid(id: i64) -> LUID {
    LUID {
        LowPart: id as u32,
        HighPart: (id >> 32) as i32,
    }
}

fn text(wide: &[u16]) -> String {
    let end = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

/// The chip with Windows' adapter id `id`.
pub fn adapter(id: i64) -> Result<IDXGIAdapter1> {
    use windows::Win32::Graphics::Dxgi::IDXGIFactory4;
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1()? };
    unsafe { factory.EnumAdapterByLuid(id_luid(id)) }
}

/// Whether the chip is built into the processor, as its driver tells Windows.
fn built_in(luid: LUID) -> Option<bool> {
    let mut built_in = 0u8;
    // SAFETY: `IsIntegrated` is one C++ `bool`, a byte, which is what `built_in` holds.
    unsafe {
        let factory: IDXCoreAdapterFactory = DXCoreCreateAdapterFactory().ok()?;
        let chip: IDXCoreAdapter = factory.GetAdapterByLuid(&luid).ok()?;
        if !chip.IsPropertySupported(IsIntegrated) {
            return None;
        }
        chip.GetProperty(
            IsIntegrated,
            size_of_val(&built_in),
            (&raw mut built_in).cast(),
        )
        .ok()?;
    }
    Some(built_in != 0)
}

/// Every hardware graphics chip. Media Foundation must be started first.
pub fn chips() -> Result<Vec<Chip>> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
    let game = factory
        .cast::<IDXGIFactory6>()
        .and_then(|f| unsafe {
            f.EnumAdapterByGpuPreference::<IDXGIAdapter1>(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
        })
        .and_then(|a| unsafe { a.GetDesc1() })
        .map(|d| luid_id(d.AdapterLuid))
        .ok();
    let mut chips: Vec<Chip> = Vec::new();
    for adapter in (0..).map_while(|i| unsafe { factory.EnumAdapters1(i) }.ok()) {
        let desc = unsafe { adapter.GetDesc1()? };
        let id = luid_id(desc.AdapterLuid);
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 || chips.iter().any(|c| c.id == id)
        {
            continue;
        }
        chips.push(Chip {
            id,
            name: text(&desc.Description),
            integrated: built_in(desc.AdapterLuid)
                .unwrap_or(desc.DedicatedVideoMemory < INTEGRATED_BELOW),
            game: game == Some(id),
            encoder: hardware_encoder_names(desc.AdapterLuid).into_iter().next(),
        });
    }
    // On a PC with one chip, that chip is also the one for games.
    if let [only] = chips.as_mut_slice() {
        only.game = true;
    }
    Ok(chips)
}

struct Path {
    device: String,
    name: String,
    refresh: u32,
    chip: i64,
}

fn paths() -> Result<Vec<Path>> {
    let (mut path_count, mut mode_count) = (0, 0);
    unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
            .ok()?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
        .ok()?;
        paths.truncate(path_count as usize);
        Ok(paths.iter().map(describe_path).collect())
    }
}

fn describe_path(path: &DISPLAYCONFIG_PATH_INFO) -> Path {
    let source = path.sourceInfo;
    let target = path.targetInfo;
    let mut source_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
            adapterId: source.adapterId,
            id: source.id,
        },
        ..Default::default()
    };
    let mut target_name = DISPLAYCONFIG_TARGET_DEVICE_NAME {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
            adapterId: target.adapterId,
            id: target.id,
        },
        ..Default::default()
    };
    unsafe {
        DisplayConfigGetDeviceInfo(&mut source_name.header);
        DisplayConfigGetDeviceInfo(&mut target_name.header);
    }
    let built_in = matches!(
        target_name.outputTechnology,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
    );
    let monitor = text(&target_name.monitorFriendlyDeviceName);
    let name = if built_in || monitor.is_empty() {
        "Built-in screen".to_string()
    } else {
        monitor
    };
    let rate = target.refreshRate;
    Path {
        device: text(&source_name.viewGdiDeviceName),
        name,
        refresh: (rate.Numerator as f64 / f64::from(rate.Denominator.max(1))).round() as u32,
        chip: luid_id(source.adapterId),
    }
}

unsafe extern "system" fn add_monitor(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    list: LPARAM,
) -> BOOL {
    unsafe { (*(list.0 as *mut Vec<HMONITOR>)).push(monitor) };
    true.into()
}

fn monitors() -> Vec<(HMONITOR, MONITORINFOEXW)> {
    let mut list: Vec<HMONITOR> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(add_monitor),
            LPARAM(&raw mut list as isize),
        );
    }
    list.into_iter()
        .filter_map(|monitor| {
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            let ok = unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) };
            ok.as_bool().then_some((monitor, info))
        })
        .collect()
}

/// Every screen that is switched on, with the chip that shows its desktop.
pub fn screens() -> Result<Vec<Screen>> {
    let paths = paths()?;
    Ok(monitors()
        .into_iter()
        .filter_map(|(_, info)| {
            let device = text(&info.szDevice);
            let path = paths.iter().find(|p| p.device == device)?;
            let r = info.monitorInfo.rcMonitor;
            Some(Screen {
                size: ((r.right - r.left) as u32, (r.bottom - r.top) as u32),
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                refresh: path.refresh,
                chip: path.chip,
                name: path.name.clone(),
                device,
            })
        })
        .collect())
}

pub fn monitor(device: &str) -> Option<HMONITOR> {
    monitors()
        .into_iter()
        .find(|(_, info)| text(&info.szDevice) == device)
        .map(|(m, _)| m)
}

/// Windows 10 1903 and later can record with Windows Graphics Capture.
pub fn wgc_supported() -> bool {
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub name: String,
    pub process: u32,
    /// Covers its whole screen, as games usually do.
    pub fullscreen: bool,
    /// Windows' Game Bar knows it as a game.
    pub listed_game: bool,
    /// Windows' handle of its window in front.
    pub window: isize,
    /// It shows web pages. A video in full screen can pass for a game for a while.
    pub browser: bool,
}

const BROWSERS: [&str; 9] = [
    "chrome",
    "msedge",
    "firefox",
    "opera",
    "brave",
    "vivaldi",
    "arc",
    "zen",
    "librewolf",
];

/// Programs that are the desktop itself rather than something to name a clip after.
const SHELL: [&str; 6] = [
    "explorer",
    "searchhost",
    "startmenuexperiencehost",
    "shellexperiencehost",
    "applicationframehost",
    "lockapp",
];

/// The program in front, unless that is the desktop or this app.
pub fn foreground_app() -> Option<App> {
    unsafe {
        let window = GetForegroundWindow();
        if window.is_invalid() {
            return None;
        }
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        if process == 0 || process == GetCurrentProcessId() {
            return None;
        }
        let path = program_path(process)?;
        let stem = std::path::Path::new(&path)
            .file_stem()?
            .to_string_lossy()
            .into_owned();
        let lower = stem.to_lowercase();
        if SHELL.contains(&lower.as_str()) {
            return None;
        }
        let name = description(&path)
            .filter(|d| !d.trim().is_empty())
            .unwrap_or(stem);
        Some(App {
            name,
            process,
            fullscreen: covers_screen(window),
            listed_game: is_listed(&windows_games(), &path),
            window: window.0 as isize,
            browser: BROWSERS.contains(&lower.as_str()),
        })
    }
}

/// Whether a window is still there for the person, also if it is minimised. A program can
/// hide its window and live on next to the clock.
pub fn window_exists(window: isize) -> bool {
    // SAFETY: only asks, and says no for a window that is gone.
    unsafe { IsWindowVisible(HWND(window as *mut _)) }.as_bool()
}

/// Whether the program has not ended yet.
pub fn is_running(process: u32) -> bool {
    /// What Windows gives as the exit code of a program that has none yet.
    const STILL_ACTIVE: u32 = 259;
    let mut code = 0;
    // SAFETY: the handle is closed again right away.
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process) {
            Ok(handle) => {
                let known = GetExitCodeProcess(handle, &mut code);
                let _ = CloseHandle(handle);
                known.is_err() || code == STILL_ACTIVE
            }
            // One that keeps others from looking at it is there.
            Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
        }
    }
}

/// Whether most of the window is on the screen Windows calls `device`.
pub fn is_on_screen(window: isize, device: &str) -> bool {
    // SAFETY: only asks; a window that is gone is on no screen.
    let on = unsafe { MonitorFromWindow(HWND(window as *mut _), MONITOR_DEFAULTTONULL) };
    monitor(device).is_some_and(|screen| screen == on)
}

fn program_path(process: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let named = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(handle);
        named.ok()?;
        Some(String::from_utf16_lossy(&buffer[..len as usize]))
    }
}

/// The name a program gives itself, such as "Google Chrome" for chrome.exe.
fn description(path: &str) -> Option<String> {
    let path = HSTRING::from(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr().cast()).ok()?;
        let (mut value, mut len) = (std::ptr::null_mut(), 0);
        let languages = HSTRING::from(r"\VarFileInfo\Translation");
        if !VerQueryValueW(data.as_ptr().cast(), &languages, &mut value, &mut len).as_bool()
            || len < 4
        {
            return None;
        }
        let pair = std::slice::from_raw_parts(value.cast::<u16>(), 2);
        let key = HSTRING::from(format!(
            r"\StringFileInfo\{:04x}{:04x}\FileDescription",
            pair[0], pair[1]
        ));
        if !VerQueryValueW(data.as_ptr().cast(), &key, &mut value, &mut len).as_bool() || len == 0 {
            return None;
        }
        let wide = std::slice::from_raw_parts(value.cast::<u16>(), len as usize);
        Some(text(wide).trim().to_string())
    }
}

/// Whether the window covers its whole screen, as games usually do. A maximised window does
/// not count: when the taskbar hides itself, it is just as big.
pub fn covers_screen(window: HWND) -> bool {
    if is_maximised(window) {
        return false;
    }
    unsafe {
        let mut rect = RECT::default();
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        if GetWindowRect(window, &mut rect).is_err()
            || !GetMonitorInfoW(monitor, &mut info).as_bool()
        {
            return false;
        }
        let m = info.rcMonitor;
        rect.left <= m.left && rect.top <= m.top && rect.right >= m.right && rect.bottom >= m.bottom
    }
}

/// Whether the window is maximised the usual way. It keeps the edges it is resized by then,
/// which a window in full screen does not have.
fn is_maximised(window: HWND) -> bool {
    // SAFETY: both only read about a window, and say no for one that is gone.
    let (zoomed, style) = unsafe { (IsZoomed(window), GetWindowLongW(window, GWL_STYLE)) };
    zoomed.as_bool() && style as u32 & WS_THICKFRAME.0 != 0
}

/// Whether the window is a program in full screen, such as a game or a film.
pub fn is_full_screen(window: HWND) -> bool {
    covers_screen(window) && !is_desktop(window)
}

/// Whether the window is the desktop itself, which also covers its screen.
fn is_desktop(window: HWND) -> bool {
    let mut class = [0u16; 16];
    let length = unsafe { GetClassNameW(window, &mut class) };
    let class = String::from_utf16_lossy(&class[..length.max(0) as usize]);
    matches!(class.as_str(), "Progman" | "WorkerW")
}

/// How busy a graphics chip is for one program, in percent.
#[derive(Clone, Debug, PartialEq)]
pub struct ChipUse {
    pub process: u32,
    pub chip: i64,
    pub percent: f64,
}

/// What every program is doing on each graphics chip, measured over `wait`.
/// Uses Windows' performance counters; nothing is injected into any program.
pub fn chip_users(wait: std::time::Duration) -> Vec<ChipUse> {
    let path = HSTRING::from(r"\GPU Engine(*)\Utilization Percentage");
    let mut uses: Vec<ChipUse> = Vec::new();
    unsafe {
        let mut query = PDH_HQUERY::default();
        if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != ERROR_SUCCESS.0 {
            return uses;
        }
        let mut counter = PDH_HCOUNTER::default();
        if PdhAddEnglishCounterW(query, &path, 0, &mut counter) == ERROR_SUCCESS.0 {
            PdhCollectQueryData(query);
            std::thread::sleep(wait);
            PdhCollectQueryData(query);
            for (name, percent) in counter_values(counter).unwrap_or_default() {
                let (Some(process), Some(chip)) = (process_in_name(&name), chip_in_name(&name))
                else {
                    continue;
                };
                match uses
                    .iter_mut()
                    .find(|u| u.process == process && u.chip == chip)
                {
                    Some(found) => found.percent += percent,
                    None => uses.push(ChipUse {
                        process,
                        chip,
                        percent,
                    }),
                }
            }
        }
        PdhCloseQuery(query);
    }
    uses.sort_by(|a, b| b.percent.total_cmp(&a.percent));
    uses
}

/// Windows' own programs that draw the desktop. They work on the game chip for others, this
/// app included, so their use says nothing about a game.
const DISPLAY_PROGRAMS: [&str; 2] = ["dwm.exe", "csrss.exe"];
/// How often the list of programs to leave out is looked up again (Windows restarts its
/// display programs after a driver update, under new numbers).
const IGNORE_REFRESH: std::time::Duration = std::time::Duration::from_secs(30);

/// Measures again and again how busy other programs keep a graphics chip, from the same
/// counters Task Manager reads. Reading them does not wake a sleeping chip.
pub struct ChipMeter {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
    ignore: Vec<u32>,
    ignore_found: std::time::Instant,
}

impl ChipMeter {
    /// Starts measuring; `None` if Windows' counters cannot be read.
    pub fn new() -> Option<Self> {
        let path = HSTRING::from(r"\GPU Engine(*)\Utilization Percentage");
        let (mut query, mut counter) = (PDH_HQUERY::default(), PDH_HCOUNTER::default());
        // SAFETY: the handles are written by Windows; the query is closed on every way out,
        // here or in `drop`.
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != ERROR_SUCCESS.0 {
                return None;
            }
            if PdhAddEnglishCounterW(query, &path, 0, &mut counter) != ERROR_SUCCESS.0 {
                PdhCloseQuery(query);
                return None;
            }
            PdhCollectQueryData(query);
        }
        Some(Self {
            query,
            counter,
            ignore: ignored_processes(),
            ignore_found: std::time::Instant::now(),
        })
    }

    /// How busy programs other than this app and Windows' display programs kept `chip`
    /// since the last call; `None` if Windows could not say this time.
    pub fn others_use(&mut self, chip: i64) -> Option<ChipReading> {
        if self.ignore_found.elapsed() > IGNORE_REFRESH {
            self.ignore = ignored_processes();
            self.ignore_found = std::time::Instant::now();
        }
        // SAFETY: the query and counter stay open until `drop`.
        let values = unsafe {
            if PdhCollectQueryData(self.query) != ERROR_SUCCESS.0 {
                return None;
            }
            counter_values(self.counter)?
        };
        // Windows' own display programs always use some chip, so no values at all is a
        // failed reading, not an idle chip.
        if values.is_empty() {
            return None;
        }
        Some(others_use(&values, chip, &self.ignore))
    }
}

impl Drop for ChipMeter {
    fn drop(&mut self) {
        // SAFETY: the query was opened in `new` and is closed only here.
        unsafe { PdhCloseQuery(self.query) };
    }
}

fn ignored_processes() -> Vec<u32> {
    // SAFETY: takes nothing and cannot fail.
    let own = unsafe { GetCurrentProcessId() };
    let display = processes()
        .into_iter()
        .filter(|(_, exe)| DISPLAY_PROGRAMS.iter().any(|d| exe.eq_ignore_ascii_case(d)))
        .map(|(process, _)| process);
    [own, SYSTEM_PROCESS].into_iter().chain(display).collect()
}

/// How busy other programs keep a graphics chip.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChipReading {
    /// Percent of the time its busiest engine works for them.
    pub percent: f64,
    /// The program that draws most (as games do), with how busy it keeps the 3D engine.
    pub busiest: Option<(u32, f64)>,
}

/// How busy programs other than `ignore` keep `chip`, from counter values named like
/// `pid_1234_luid_0x00000000_0x0000D1C2_phys_0_eng_0_engtype_3D`. Use of each engine (3D,
/// copy, video…) is added up over the programs; the busiest engine counts, as in Task
/// Manager. Only drawing counts toward the busiest program, so a video player is not
/// taken for a game.
pub fn others_use(values: &[(String, f64)], chip: i64, ignore: &[u32]) -> ChipReading {
    let mut engines: Vec<(&str, f64)> = Vec::new();
    let mut drawers: Vec<(u32, f64)> = Vec::new();
    for (name, percent) in values {
        let (Some(process), Some(on)) = (process_in_name(name), chip_in_name(name)) else {
            continue;
        };
        let Some(engine) = name.find("_phys_").map(|at| &name[at..]) else {
            continue;
        };
        if on != chip || ignore.contains(&process) {
            continue;
        }
        match engines.iter_mut().find(|(e, _)| *e == engine) {
            Some((_, total)) => *total += percent,
            None => engines.push((engine, *percent)),
        }
        if !engine.ends_with("_engtype_3D") {
            continue;
        }
        match drawers.iter_mut().find(|(p, _)| *p == process) {
            Some((_, total)) => *total += percent,
            None => drawers.push((process, *percent)),
        }
    }
    let busiest = drawers
        .into_iter()
        .filter(|(_, total)| *total > 0.0)
        .max_by(|a, b| a.1.total_cmp(&b.1));
    ChipReading {
        percent: engines.iter().map(|(_, total)| *total).fold(0.0, f64::max),
        busiest,
    }
}

/// The program files Windows' Game Bar has recognised as games on this PC.
pub fn windows_games() -> Vec<String> {
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW,
        RegOpenKeyExW,
    };
    let mut found = Vec::new();
    let mut key = HKEY::default();
    // SAFETY: every buffer handed to Windows is a local array with its true size, Windows
    // writes at most that much (a value that does not fit is an error, and skipped), and the
    // key opened here is closed before leaving.
    unsafe {
        let children = windows::core::w!(r"System\GameConfigStore\Children");
        if RegOpenKeyExW(HKEY_CURRENT_USER, children, Some(0), KEY_READ, &mut key).is_err() {
            return found;
        }
        for index in 0.. {
            let mut name = [0u16; 256];
            let mut name_len = name.len() as u32;
            let listed = RegEnumKeyExW(
                key,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                None,
            );
            if listed.is_err() {
                break;
            }
            let mut path = [0u16; 1024];
            let mut size = (path.len() * 2) as u32;
            let read = RegGetValueW(
                key,
                PCWSTR(name.as_ptr()),
                windows::core::w!("MatchedExeFullPath"),
                RRF_RT_REG_SZ,
                None,
                Some(path.as_mut_ptr().cast()),
                Some(&mut size),
            );
            if read.is_ok() {
                let chars = (size as usize / 2).saturating_sub(1);
                found.push(String::from_utf16_lossy(&path[..chars]));
            }
        }
        let _ = RegCloseKey(key);
    }
    found
}

/// Whether `path`, a program file, is on a list from [`windows_games`].
pub fn is_listed(listed: &[String], path: &str) -> bool {
    listed.iter().any(|game| game.eq_ignore_ascii_case(path))
}

/// How busy each graphics chip is for `process`, in percent.
pub fn chip_use(process: u32, wait: std::time::Duration) -> Vec<(i64, f64)> {
    chip_users(wait)
        .into_iter()
        .filter(|u| u.process == process)
        .map(|u| (u.chip, u.percent))
        .collect()
}

/// Windows' own kernel process, which cannot be opened.
const SYSTEM_PROCESS: u32 = 4;

/// The name a running program gives itself, such as "Google Chrome".
/// Protected Windows programs, which cannot be opened, are named from the process list.
pub fn program_name(process: u32) -> Option<String> {
    if process == SYSTEM_PROCESS {
        return Some("Windows (System)".into());
    }
    let path = program_path(process).or_else(|| system_program_path(process))?;
    let stem = std::path::Path::new(&path)
        .file_stem()?
        .to_string_lossy()
        .into_owned();
    Some(
        description(&path)
            .filter(|d| !d.trim().is_empty())
            .unwrap_or(stem),
    )
}

/// Where a protected program lives, assuming it is one of Windows' own in System32.
fn system_program_path(process: u32) -> Option<String> {
    let exe = exe_name(process)?;
    let root = std::env::var_os("SystemRoot")?;
    let path = std::path::Path::new(&root).join("System32").join(&exe);
    Some(if path.exists() {
        path.to_string_lossy().into_owned()
    } else {
        exe
    })
}

/// The file name of a running program, from Windows' list of processes.
fn exe_name(process: u32) -> Option<String> {
    processes()
        .into_iter()
        .find(|(id, _)| *id == process)
        .map(|(_, exe)| exe)
}

/// Every running program's process id and file name, such as "dwm.exe".
fn processes() -> Vec<(u32, String)> {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    let mut found = Vec::new();
    // SAFETY: `entry` carries its own size as Windows requires, its name is read only up to
    // the end of its array, and the snapshot is closed before leaving.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return found;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let len = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            let exe = String::from_utf16_lossy(&entry.szExeFile[..len]);
            found.push((entry.th32ProcessID, exe));
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    found
}

fn process_in_name(name: &str) -> Option<u32> {
    let rest = name.strip_prefix("pid_")?;
    rest[..rest.find('_')?].parse().ok()
}

/// The counter's values by name, or `None` if Windows could not give them. Values Windows
/// marks as not valid (a program that just ended, say) are left out.
///
/// # Safety
/// `counter` must belong to a query that is still open.
unsafe fn counter_values(counter: PDH_HCOUNTER) -> Option<Vec<(String, f64)>> {
    // Programs can start between asking for the size and reading, so try a few times.
    for _ in 0..3 {
        let (mut bytes, mut count) = (0u32, 0u32);
        // SAFETY: with no buffer, Windows only writes the sizes it needs.
        unsafe {
            PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None)
        };
        if bytes == 0 {
            return None;
        }
        // Enough u64s, so 8-byte aligned, for the items and the names that follow them.
        let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
        let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        // SAFETY: `buffer` holds at least `bytes` bytes, as Windows asked for.
        let status = unsafe {
            PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                Some(items),
            )
        };
        if status == PDH_MORE_DATA {
            continue;
        }
        if status != ERROR_SUCCESS.0 {
            return None;
        }
        // SAFETY: Windows filled `count` items at the start of `buffer`, which lives until
        // the names they point to have been copied out below.
        let filled = unsafe { std::slice::from_raw_parts(items, count as usize) };
        let values = filled
            .iter()
            .filter(|item| {
                matches!(
                    item.FmtValue.CStatus,
                    PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
                )
            })
            .map(|item| {
                // SAFETY: the name is a text Windows wrote into `buffer`; with
                // PDH_FMT_DOUBLE the value is the double.
                unsafe {
                    (
                        item.szName.to_string().unwrap_or_default(),
                        item.FmtValue.Anonymous.doubleValue,
                    )
                }
            })
            .collect();
        return Some(values);
    }
    None
}

/// Reads the chip out of a counter name such as
/// `pid_1234_luid_0x00000000_0x0000D1C2_phys_0_eng_0_engtype_3D`.
pub fn chip_in_name(name: &str) -> Option<i64> {
    let rest = &name[name.find("luid_0x")? + 7..];
    let high = i64::from_str_radix(rest.get(..8)?, 16).ok()?;
    let low = i64::from_str_radix(rest.get(11..19)?, 16).ok()?;
    Some((high << 32) | low)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN,
        WINDOW_EX_STYLE, WINDOW_STYLE, WS_MAXIMIZE, WS_OVERLAPPEDWINDOW, WS_POPUP,
    };
    use windows::core::w;

    /// A window as big as the main screen and `edge` more on each side, which is never shown.
    fn covers(style: WINDOW_STYLE, edge: i32) -> bool {
        unsafe {
            let (width, height) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!(""),
                style,
                -edge,
                -edge,
                width + 2 * edge,
                height + 2 * edge,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let covers = covers_screen(window);
            DestroyWindow(window).unwrap();
            covers
        }
    }

    #[test]
    fn a_maximised_window_is_not_in_full_screen_also_without_a_taskbar() {
        assert!(covers(WS_POPUP, 0), "a game without a border");
        assert!(
            covers(WS_POPUP | WS_MAXIMIZE, 0),
            "a browser in full screen"
        );
        assert!(covers(WS_OVERLAPPEDWINDOW, 9), "as big as a maximised one");
        assert!(!covers(WS_OVERLAPPEDWINDOW | WS_MAXIMIZE, 9));
    }

    #[test]
    fn reads_the_chip_from_a_counter_name() {
        let name = "pid_1234_luid_0x00000000_0x0000D1C2_phys_0_eng_0_engtype_3D";
        assert_eq!(chip_in_name(name), Some(0xD1C2));
        assert_eq!(chip_in_name("pid_1_luid_0x"), None);
        assert_eq!(process_in_name(name), Some(1234));
    }

    #[test]
    fn the_busiest_engine_counts_without_this_app_or_windows_display_programs() {
        let name = |pid: u32, chip: u32, engine: u32, kind: &str| {
            format!("pid_{pid}_luid_0x00000000_0x{chip:08X}_phys_0_eng_{engine}_engtype_{kind}")
        };
        let values = vec![
            (name(100, 0xD1C2, 0, "3D"), 30.0),
            (name(200, 0xD1C2, 0, "3D"), 15.0),
            (name(100, 0xD1C2, 5, "Copy"), 40.0),
            // This app, recording on the chip.
            (name(7, 0xD1C2, 0, "3D"), 90.0),
            // Another chip.
            (name(100, 0x0001, 0, "3D"), 99.0),
            ("not a counter".to_string(), 50.0),
        ];
        let reading = others_use(&values, 0xD1C2, &[7]);
        assert_eq!(
            (reading.percent, reading.busiest),
            (45.0, Some((100, 30.0)))
        );
        let none = others_use(&values, 0xD1C2, &[7, 100, 200]);
        assert_eq!((none.percent, none.busiest), (0.0, None));
    }

    #[test]
    fn the_program_that_draws_most_is_named_not_one_that_plays_a_video() {
        let name = |pid: u32, engine: u32, kind: &str| {
            format!("pid_{pid}_luid_0x00000000_0x0000D1C2_phys_0_eng_{engine}_engtype_{kind}")
        };
        let values = vec![
            (name(100, 0, "3D"), 25.0),
            (name(300, 0, "3D"), 2.0),
            (name(300, 3, "VideoDecode"), 60.0),
        ];
        let reading = others_use(&values, 0xD1C2, &[]);
        assert_eq!(
            (reading.percent, reading.busiest),
            (60.0, Some((100, 25.0)))
        );
    }

    #[test]
    fn windows_game_list_matches_the_program_whatever_the_case() {
        let listed = vec![r"D:\Riot Games\VALORANT\live\VALORANT-Win64-Shipping.exe".to_string()];
        assert!(is_listed(
            &listed,
            r"d:\riot games\valorant\live\valorant-win64-shipping.exe"
        ));
        assert!(!is_listed(&listed, r"C:\Program Files\Opera GX\opera.exe"));
        assert!(!is_listed(&[], r"C:\game.exe"));
    }

    #[test]
    fn adapter_ids_survive_the_round_trip() {
        let luid = LUID {
            LowPart: 0xFFFF_0001,
            HighPart: 3,
        };
        let back = id_luid(luid_id(luid));
        assert_eq!((back.LowPart, back.HighPart), (luid.LowPart, luid.HighPart));
    }
}
