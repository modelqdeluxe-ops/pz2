//! The whole screen at another resolution than the one the system has, or with
//! more hertz: the monitor itself is put in it while the game is in front.

use winit::monitor::{MonitorHandle, VideoModeHandle};
use winit::window::{Fullscreen, Window};

use super::Display;

fn hertz(mode: &VideoModeHandle) -> u32 {
    (mode.refresh_rate_millihertz() + 500) / 1000
}

/// All that `monitor` can be put in, and what it is in now.
pub(super) fn of(monitor: &MonitorHandle) -> (Vec<[u32; 3]>, [u32; 3]) {
    let modes = monitor.video_modes().map(|m| [m.size().width, m.size().height, hertz(&m)]).collect();
    let now = [monitor.size().width, monitor.size().height, monitor.refresh_rate_millihertz().map_or(0, |r| (r + 500) / 1000)];
    (modes, now)
}

/// The one of `monitor` that was chosen, if it still has it and the system
/// lets it be used.
fn find(monitor: &MonitorHandle, [w, h, rate]: [u32; 3]) -> Option<VideoModeHandle> {
    let of_size = monitor.video_modes().filter(|m| (m.size().width, m.size().height) == (w, h));
    let mode = of_size.min_by_key(|m| (if rate == 0 { 1000 - hertz(m).min(1000) } else { hertz(m).abs_diff(rate) }, u16::MAX - m.bit_depth()))?;
    works(monitor, &mode).then_some(mode)
}

/// Asks the system, without doing it: winit ends the program if the change
/// fails.
#[cfg(windows)]
fn works(monitor: &MonitorHandle, mode: &VideoModeHandle) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{ChangeDisplaySettingsExW, CDS_FULLSCREEN, CDS_TEST, DEVMODEW, DISP_CHANGE_SUCCESSFUL, DM_BITSPERPEL, DM_DISPLAYFREQUENCY, DM_PELSHEIGHT, DM_PELSWIDTH};
    use winit::platform::windows::MonitorHandleExtWindows;

    let name: Vec<u16> = monitor.native_id().encode_utf16().chain([0]).collect();
    // Safety: all of it can be zero, and it lives until the call returns.
    unsafe {
        let mut asked: DEVMODEW = std::mem::zeroed();
        asked.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        asked.dmFields = DM_BITSPERPEL | DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;
        asked.dmBitsPerPel = u32::from(mode.bit_depth());
        asked.dmPelsWidth = mode.size().width;
        asked.dmPelsHeight = mode.size().height;
        asked.dmDisplayFrequency = mode.refresh_rate_millihertz() / 1000;
        ChangeDisplaySettingsExW(name.as_ptr(), &asked, std::ptr::null_mut(), CDS_TEST | CDS_FULLSCREEN, std::ptr::null()) == DISP_CHANGE_SUCCESSFUL
    }
}

#[cfg(not(windows))]
fn works(_: &MonitorHandle, _: &VideoModeHandle) -> bool {
    true
}

/// The window as it was chosen: with borders, over the whole screen as it is,
/// or with the screen changed.
pub(super) fn put(window: &Window, display: &Display) {
    let whole = display.fullscreen.then(|| {
        let mode = display.resolution.and_then(|size| {
            let mode = window.current_monitor().or_else(|| window.primary_monitor()).and_then(|m| find(&m, size));
            match &mode {
                Some(m) => println!("screen: {}x{} at {} Hz", m.size().width, m.size().height, hertz(m)),
                None => eprintln!("screen: it cannot be put at {}x{} and {} Hz; left as it was", size[0], size[1], size[2]),
            }
            mode
        });
        mode.map_or(Fullscreen::Borderless(None), Fullscreen::Exclusive)
    });
    window.set_fullscreen(whole);
}

/// The rest of the programs have the screen as it was while they are in front.
pub(super) fn follow_focus(window: &Window, display: &Display, focused: bool) {
    let changed = matches!(window.fullscreen(), Some(Fullscreen::Exclusive(_)));
    if focused && !changed {
        put(window, display);
    } else if !focused && changed {
        window.set_fullscreen(Some(Fullscreen::Borderless(None)));
        window.set_minimized(true);
    }
}
