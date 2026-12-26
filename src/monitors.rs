//! The monitors that are connected right now.

use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows::core::BOOL;

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    /// Stays the same when the PC restarts or other monitors are unplugged.
    pub id: String,
    pub name: String,
    pub primary: bool,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f32,
}

/// The chosen monitor if it's connected, otherwise the primary one.
pub fn pick<'a>(monitors: &'a [Monitor], chosen: Option<&str>) -> Option<&'a Monitor> {
    monitors
        .iter()
        .find(|m| Some(m.id.as_str()) == chosen)
        .or_else(|| monitors.iter().find(|m| m.primary))
        .or_else(|| monitors.first())
}

pub fn list() -> Vec<Monitor> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut handles as isize));
    }
    let names = names();
    let mut monitors: Vec<Monitor> = handles
        .into_iter()
        .filter_map(|handle| describe(handle, &names))
        .collect();
    monitors.sort_by_key(|m| (!m.primary, m.x, m.y));
    monitors
}

extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
    unsafe { (*(list.0 as *mut Vec<HMONITOR>)).push(monitor) };
    true.into()
}

fn describe(handle: HMONITOR, names: &[Name]) -> Option<Monitor> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let (mut dpi, mut dpi_y) = (96, 96);
    unsafe {
        GetMonitorInfoW(handle, (&raw mut info).cast::<MONITORINFO>())
            .ok()
            .ok()?;
        let _ = GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
    }
    let area = info.monitorInfo.rcMonitor;
    let adapter = text(&info.szDevice);
    let known = names.iter().find(|n| n.adapter == adapter);
    Some(Monitor {
        id: known.map_or_else(|| adapter.clone(), |n| n.id.clone()),
        name: known
            .map(|n| n.friendly.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Monitor".into()),
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        x: area.left,
        y: area.top,
        width: area.right - area.left,
        height: area.bottom - area.top,
        scale: dpi as f32 / 96.0,
    })
}

struct Name {
    adapter: String,
    friendly: String,
    id: String,
}

/// The names people know their monitors by, such as "LG ULTRAGEAR".
fn names() -> Vec<Name> {
    let (mut path_count, mut mode_count) = (0, 0);
    let mut paths;
    unsafe {
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
            != ERROR_SUCCESS
        {
            return Vec::new();
        }
        paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        ) != ERROR_SUCCESS
        {
            return Vec::new();
        }
        paths.truncate(path_count as usize);
    }
    paths
        .iter()
        .filter_map(|path| {
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                ..Default::default()
            };
            let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: path.targetInfo.adapterId,
                    id: path.targetInfo.id,
                },
                ..Default::default()
            };
            let found = unsafe {
                DisplayConfigGetDeviceInfo(&mut source.header) == 0
                    && DisplayConfigGetDeviceInfo(&mut target.header) == 0
            };
            found.then(|| Name {
                adapter: text(&source.viewGdiDeviceName),
                friendly: text(&target.monitorFriendlyDeviceName),
                id: text(&target.monitorDevicePath),
            })
        })
        .collect()
}

fn text(utf16: &[u16]) -> String {
    let end = utf16.iter().position(|&c| c == 0).unwrap_or(utf16.len());
    String::from_utf16_lossy(&utf16[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(id: &str, primary: bool) -> Monitor {
        Monitor {
            id: id.into(),
            name: id.into(),
            primary,
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale: 1.0,
        }
    }

    #[test]
    fn uses_the_primary_monitor_unless_another_is_chosen_and_connected() {
        let monitors = [monitor("left", false), monitor("main", true)];
        assert_eq!(pick(&monitors, None).unwrap().id, "main");
        assert_eq!(pick(&monitors, Some("left")).unwrap().id, "left");
        assert_eq!(pick(&monitors, Some("unplugged")).unwrap().id, "main");
        assert_eq!(pick(&[], None), None);
    }

    #[test]
    fn finds_the_real_monitors() {
        let monitors = list();
        println!("{monitors:#?}");
        assert_eq!(monitors.iter().filter(|m| m.primary).count(), 1);
        assert!(monitors.iter().all(|m| m.width > 0 && !m.id.is_empty()));
    }
}
