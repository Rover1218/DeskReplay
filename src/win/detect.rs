//! Finds the screens, which graphics chip drives each one, which chip games use, which chips
//! can encode video, and which program is in front.

use windows::Graphics::Capture::GraphicsCaptureSession;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HWND, LPARAM, LUID, RECT};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    IDXGIAdapter1, IDXGIFactory1, IDXGIFactory6,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MONITORINFOEXW, MonitorFromWindow,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::Performance::*;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, MONITORINFOF_PRIMARY,
};
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, Result};

use super::encoder::hardware_encoder_names;
use crate::plan::{Chip, Screen};

/// Below this much memory of its own, a chip shares the PC's RAM.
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
            integrated: desc.DedicatedVideoMemory < INTEGRATED_BELOW,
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
}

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
        if SHELL.contains(&stem.to_lowercase().as_str()) {
            return None;
        }
        let name = description(&path)
            .filter(|d| !d.trim().is_empty())
            .unwrap_or(stem);
        Some(App {
            name,
            process,
            fullscreen: covers_screen(window),
        })
    }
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

fn covers_screen(window: HWND) -> bool {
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
            for (name, percent) in counter_values(counter) {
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
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            if entry.th32ProcessID == process {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(entry.szExeFile.len());
                found = Some(String::from_utf16_lossy(&entry.szExeFile[..len]));
                break;
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
        found
    }
}

fn process_in_name(name: &str) -> Option<u32> {
    let rest = name.strip_prefix("pid_")?;
    rest[..rest.find('_')?].parse().ok()
}

unsafe fn counter_values(counter: PDH_HCOUNTER) -> Vec<(String, f64)> {
    let (mut bytes, mut count) = (0u32, 0u32);
    unsafe {
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None);
        if bytes == 0 {
            return Vec::new();
        }
        // Enough u64s for the items and the names that follow them.
        let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
        let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        if PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE,
            &mut bytes,
            &mut count,
            Some(items),
        ) != ERROR_SUCCESS.0
        {
            return Vec::new();
        }
        std::slice::from_raw_parts(items, count as usize)
            .iter()
            .map(|item| {
                (
                    item.szName.to_string().unwrap_or_default(),
                    item.FmtValue.Anonymous.doubleValue,
                )
            })
            .collect()
    }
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

    #[test]
    fn reads_the_chip_from_a_counter_name() {
        let name = "pid_1234_luid_0x00000000_0x0000D1C2_phys_0_eng_0_engtype_3D";
        assert_eq!(chip_in_name(name), Some(0xD1C2));
        assert_eq!(chip_in_name("pid_1_luid_0x"), None);
        assert_eq!(process_in_name(name), Some(1234));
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
