//! Recover off-screen X11 windows during startup. eframe handles Windows and
//! macOS, while on Wayland the compositor owns window placement.

use eframe::egui::{Rect, pos2, vec2};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use x11rb::protocol::{randr, xproto};

pub(super) fn recover_x11_position(cc: &eframe::CreationContext<'_>) {
    let Ok(handle) = cc.window_handle() else {
        return;
    };
    let window = match handle.as_raw() {
        RawWindowHandle::Xlib(handle) => handle.window as u32,
        RawWindowHandle::Xcb(handle) => handle.window.get(),
        _ => return,
    };
    let _ = recover(window);
}

fn recover(window: u32) -> Result<(), Box<dyn std::error::Error>> {
    let (connection, _) = x11rb::connect(None)?;
    let geometry = xproto::get_geometry(&connection, window)?.reply()?;
    let position =
        xproto::translate_coordinates(&connection, window, geometry.root, 0, 0)?.reply()?;
    let bounds = Rect::from_min_size(
        pos2(position.dst_x.into(), position.dst_y.into()),
        vec2(geometry.width.into(), geometry.height.into()),
    );
    let monitors = randr::get_monitors(&connection, geometry.root, true)?
        .reply()?
        .monitors;
    if let Some((x, y)) = recovery_position(bounds, &monitors) {
        xproto::configure_window(
            &connection,
            window,
            &xproto::ConfigureWindowAux::new().x(x).y(y),
        )?
        .check()?;
    }
    Ok(())
}

fn recovery_position(bounds: Rect, monitors: &[randr::MonitorInfo]) -> Option<(i32, i32)> {
    if monitors.iter().any(|monitor| {
        let screen = Rect::from_min_size(
            pos2(monitor.x.into(), monitor.y.into()),
            vec2(monitor.width.into(), monitor.height.into()),
        );
        screen.intersect(bounds).is_positive()
    }) {
        return None;
    }
    let monitor = monitors
        .iter()
        .find(|monitor| monitor.primary)
        .or(monitors.first())?;
    Some((monitor.x.into(), monitor.y.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_monitor_uses_the_primary_monitor() {
        let left = randr::MonitorInfo {
            x: -1280,
            width: 1280,
            height: 800,
            ..Default::default()
        };
        let primary = randr::MonitorInfo {
            primary: true,
            width: 1920,
            height: 1080,
            ..Default::default()
        };
        let bounds = Rect::from_min_size(pos2(-1080.0, 100.0), vec2(800.0, 500.0));
        assert_eq!(recovery_position(bounds, &[left, primary.clone()]), None);
        assert_eq!(recovery_position(bounds, &[primary]), Some((0, 0)));
        assert_eq!(recovery_position(bounds, &[]), None);
    }
}
