//! The mini player docked along the top of the screen, the way the taskbar docks along the
//! bottom. Entering it closes the main window into the tray, and anything that shows the main
//! window again, the bar's own button or the tray, closes the bar. Its close button closes it the
//! way the main window's close button closes that: Sonora stays in the tray, or quits when close to
//! tray is off.
//!
//! Windows calls such a window an app bar: the shell takes its strip out of the work area, so a
//! maximised window of any app stops below it instead of under it. The window is a GPUI pop-up,
//! which Windows already keeps above other windows and out of Alt+Tab. This module registers it
//! with the shell, keeps it where the shell says, and gives the strip back when it closes or
//! Sonora quits, since a strip left registered stays empty until Explorer restarts. The bar is too
//! short to hold a tooltip, so each one opens below it in a window of its own.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Global, Pixels, SharedString, Size,
    Subscription, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind,
    WindowOptions, size,
};
use state::Sonora;
use ui::ActiveTheme as _;
use views::{BarTip, MiniBar};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{
    ABE_TOP, ABM_ACTIVATE, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, ABM_WINDOWPOSCHANGED,
    ABN_FULLSCREENAPP, ABN_POSCHANGED, APPBARDATA, DefSubclassProc, RemoveWindowSubclass,
    SHAppBarMessage, SetWindowSubclass,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetCursorPos, GetWindowLongPtrW, HWND_BOTTOM, HWND_TOPMOST, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos,
    WINDOW_STYLE, WM_ACTIVATE, WM_APP, WM_DPICHANGED, WM_NCDESTROY, WM_WINDOWPOSCHANGED,
    WS_CAPTION, WS_POPUP,
};

/// The message the shell sends the bar when the work area or a full-screen app changes. GPUI
/// keeps to the `WM_USER` range, so the first of the app range is free.
const CALLBACK: u32 = WM_APP + 1;
const SUBCLASS: usize = 1;
/// The DPI of a screen at 100% scale, which a window's DPI is measured against.
const BASE_DPI: u32 = 96;
/// The bar's height in lines of its text: one line, with a little room for the progress line
/// along its foot, so the strip takes as little of the screen as it can.
const LINES: f32 = 1.7;
/// How often a tooltip looks whether the pointer has left its button.
const WATCH: Duration = Duration::from_millis(100);

/// The open mini player, kept so the toggle can close it.
struct Open {
    window: AnyWindowHandle,
    _closed: Subscription,
    _quit: Subscription,
}

impl Global for Open {}

/// Swaps the main window for the mini player, or the mini player back for the main window.
/// Showing the main window closes the bar, so leaving is only showing it.
pub fn toggle(cx: &mut App) {
    match cx.has_global::<Open>() {
        true => crate::show_window(cx),
        false => enter(cx),
    }
}

/// Closes the mini player when it is open, which gives its strip back.
pub fn close(cx: &mut App) {
    if let Some(window) = cx.try_global::<Open>().map(|open| open.window) {
        window
            .update(cx, |_, window, _| window.remove_window())
            .ok();
    }
}

/// Opens the mini player along the top of the main window's screen and closes the main window
/// into the tray, the way close to tray does, so the bar is all that shows.
fn enter(cx: &mut App) {
    let Some(main) = crate::main_window(cx) else {
        return;
    };
    let display = main
        .update(cx, |_, window, cx| window.display(cx))
        .ok()
        .flatten();
    let height = (cx.theme().font_size * LINES).round();
    let bounds = display.as_ref().map(|display| {
        let screen = display.bounds();
        WindowBounds::Windowed(Bounds::new(screen.origin, size(screen.size.width, height)))
    });
    let playback = Sonora::global(cx).playback.clone();

    let opened = cx.open_window(
        WindowOptions {
            window_bounds: bounds,
            display_id: display.map(|display| display.id()),
            titlebar: None,
            focus: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            app_id: Some(crate::assets::app_id().into()),
            ..Default::default()
        },
        |window, cx| {
            window.set_rem_size(cx.theme().font_size);
            // Windows 11 rounds every window, which would leave the screen showing at the ends.
            crate::set_corner_preference(window, ui::Rounding::Square);
            cx.new(|cx| MiniBar::new(playback, cx))
        },
    );
    let window: AnyWindowHandle = match opened {
        Ok(window) => window.into(),
        Err(error) => return log::error!("mini player: cannot open the window: {error:#}"),
    };
    let Some(hwnd) = window
        .update(cx, |_, window, _| crate::raw_handle(window))
        .ok()
        .flatten()
        .map(HWND)
    else {
        return log::error!("mini player: the window has no handle to dock");
    };
    // Docking resizes the window, and GPUI drops a resize that arrives while the app is busy, as
    // it is while this click is handled. The bar would keep its first size and draw blank until
    // clicked, so it docks once the click is done.
    cx.spawn(async move |_| dock(hwnd, height)).detach();

    let id = window.window_id();
    ui::float_tooltips(id, open_tip, cx);
    let closed = cx.on_window_closed(move |cx, closed| {
        if closed == id {
            cx.remove_global::<Open>();
        }
    });
    // GPUI quits without destroying its windows, so the strip is given back here too.
    let quit = cx.on_app_quit(move |_| {
        undock(hwnd);
        async {}
    });
    cx.set_global(Open {
        window,
        _closed: closed,
        _quit: quit,
    });
    main.update(cx, |_, window, _| window.remove_window()).ok();
}

/// Registers the window as an app bar `height` logical pixels tall and places it.
fn dock(hwnd: HWND, height: Pixels) {
    let mut data = appbar(hwnd);
    data.uCallbackMessage = CALLBACK;
    if unsafe { SHAppBarMessage(ABM_NEW, &mut data) } == 0 {
        return log::warn!("mini player: the shell refused the app bar");
    }
    let tall = height.as_f32().round() as usize;
    if !unsafe { SetWindowSubclass(hwnd, Some(subclass), SUBCLASS, tall) }.as_bool() {
        log::warn!("mini player: cannot follow the shell's notifications");
    }
    uncaption(hwnd);
    place(hwnd, tall);
}

/// Opens one of the bar's tooltips below the button it belongs to, in a window of its own, since
/// the bar is too short to hold it. `host` is the button's bounds on screen. The window opens
/// hidden and shows once it is fitted to the tooltip, which it is laid out for as it opens. It
/// returns how to fade the tooltip out and close it.
fn open_tip(
    text: SharedString,
    host: Bounds<Pixels>,
    bar: &mut Window,
    cx: &mut App,
) -> Option<ui::CloseTip> {
    let display = bar.display(cx)?;
    let measured = Rc::new(Cell::new(Size::default()));
    let tip: WindowHandle<BarTip> = cx
        .open_window(
            WindowOptions {
                show: false,
                focus: false,
                kind: WindowKind::PopUp,
                titlebar: None,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                display_id: Some(display.id()),
                app_id: Some(crate::assets::app_id().into()),
                ..Default::default()
            },
            |window, cx| {
                // The bubble rounds its own corners over the clear window.
                crate::set_corner_preference(window, ui::Rounding::Square);
                cx.new(|_| BarTip::new(text, measured.clone()))
            },
        )
        .inspect_err(|error| log::warn!("mini player: cannot open a tooltip: {error:#}"))
        .ok()?;
    let hwnd = tip
        .update(cx, |_, window, _| crate::raw_handle(window))
        .ok()
        .flatten()
        .map(HWND)?;

    // Centred under the button, and moved in from the screen's edge rather than past it.
    let Size { width, height } = measured.get();
    let screen = display.bounds();
    let left = (host.center().x - width / 2.)
        .min(screen.right() - width)
        .max(screen.left());
    let top = host.bottom() + ui::TOOLTIP_OFFSET;
    let scale = bar.scale_factor();
    let at = |value: Pixels| (value * scale).as_f32().round() as i32;
    let span = |value: Pixels| (value * scale).as_f32().ceil() as i32;
    let rect = RECT {
        left: at(left),
        top: at(top),
        right: at(left) + span(width),
        bottom: at(top) + span(height),
    };
    let button = RECT {
        left: at(host.left()),
        top: at(host.top()),
        right: at(host.right()),
        bottom: at(host.bottom()),
    };
    // Showing resizes the window, and GPUI drops a resize that arrives while the app is busy, as
    // it is while the tooltip is built. It shows once that is done, unless it has hidden by then.
    // The bar sees the pointer only while it is over the bar, so the screen's own pointer is
    // watched to fade the tooltip as soon as it leaves the button, wherever it goes.
    cx.spawn(async move |cx| {
        if tip.update(cx, |_, _, _| ()).is_err() {
            return;
        }
        show_tip(hwnd, rect);
        loop {
            cx.background_executor().timer(WATCH).await;
            if !pointer_over(button) {
                tip.update(cx, |tip, window, cx| tip.leave(window, cx)).ok();
                return;
            }
            if tip.update(cx, |_, _, _| ()).is_err() {
                return;
            }
        }
    })
    .detach();
    Some(Box::new(move |cx| {
        tip.update(cx, |tip, window, cx| tip.leave(window, cx)).ok();
    }))
}

/// Whether the pointer is inside `rect`, in physical pixels on the screen. A pointer Windows
/// cannot place, as behind the lock screen, counts as elsewhere.
fn pointer_over(rect: RECT) -> bool {
    let mut at = POINT::default();
    let placed = unsafe { GetCursorPos(&mut at) }.is_ok();
    placed && (rect.left..rect.right).contains(&at.x) && (rect.top..rect.bottom).contains(&at.y)
}

/// Shows a tooltip's window at `rect`, above every other window, without taking the focus.
fn show_tip(hwnd: HWND, rect: RECT) {
    uncaption(hwnd);
    let RECT {
        left,
        top,
        right,
        bottom,
    } = rect;
    // The window opens on the main screen, and moving it onto a screen of another scale has GPUI
    // size it the way Windows suggests. It moves while still hidden, so that happens out of
    // sight, then shows at its own size, set once more in case the scale only changes as it shows.
    let hidden = SWP_NOACTIVATE | SWP_FRAMECHANGED;
    let shown = SWP_NOACTIVATE | SWP_SHOWWINDOW;
    for flags in [hidden, shown, shown] {
        unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                left,
                top,
                right - left,
                bottom - top,
                flags,
            )
        }
        .ok();
    }
}

/// Gives the window the plain pop-up style of app bars and tooltips. Windows gives the overlapped
/// window GPUI opens a caption and a frame, and keeps a captioned window at least a title bar tall
/// whatever it is asked, which would draw the bar taller than its strip and over the windows
/// below it. A pop-up has no frame and takes any height. The change applies at the window's next
/// move with `SWP_FRAMECHANGED`.
fn uncaption(hwnd: HWND) {
    unsafe {
        let style = WINDOW_STYLE(GetWindowLongPtrW(hwnd, GWL_STYLE) as u32);
        SetWindowLongPtrW(
            hwnd,
            GWL_STYLE,
            ((style & !WS_CAPTION) | WS_POPUP).0 as isize,
        );
    }
}

/// Gives the bar's strip back to the work area. Doing it twice is harmless.
fn undock(hwnd: HWND) {
    unsafe { SHAppBarMessage(ABM_REMOVE, &mut appbar(hwnd)) };
}

/// Asks the shell for a strip `tall` logical pixels high along the top of the bar's screen and
/// moves the bar into it. The shell may hand back a lower strip when another app bar holds the
/// top.
fn place(hwnd: HWND, tall: usize) {
    let dpi = match unsafe { GetDpiForWindow(hwnd) } {
        0 => BASE_DPI,
        dpi => dpi,
    };
    let height = (tall * dpi as usize).div_ceil(BASE_DPI as usize) as i32;
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return;
    }
    let screen = info.rcMonitor;
    let mut data = appbar(hwnd);
    data.uEdge = ABE_TOP;
    data.rc = RECT {
        bottom: screen.top + height,
        ..screen
    };
    unsafe { SHAppBarMessage(ABM_QUERYPOS, &mut data) };
    data.rc.bottom = data.rc.top + height;
    unsafe { SHAppBarMessage(ABM_SETPOS, &mut data) };
    let RECT {
        left,
        top,
        right,
        bottom,
    } = data.rc;
    unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            left,
            top,
            right - left,
            bottom - top,
            // Applies the pop-up style `dock` gave the window, which drops the caption's frame.
            SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )
    }
    .ok();
}

/// The app bar record the shell knows the window by.
fn appbar(hwnd: HWND) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        ..Default::default()
    }
}

/// Answers the shell ahead of GPUI's window procedure. `tall` is the bar's logical height.
unsafe extern "system" fn subclass(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    tall: usize,
) -> LRESULT {
    unsafe {
        match message {
            CALLBACK => {
                match wparam.0 as u32 {
                    ABN_POSCHANGED => place(hwnd, tall),
                    // A full-screen app such as a game or a video goes over the bar, which comes
                    // back on top once the app leaves.
                    ABN_FULLSCREENAPP => {
                        let after = match lparam.0 != 0 {
                            true => HWND_BOTTOM,
                            false => HWND_TOPMOST,
                        };
                        SetWindowPos(
                            hwnd,
                            Some(after),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        )
                        .ok();
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_ACTIVATE => {
                SHAppBarMessage(ABM_ACTIVATE, &mut appbar(hwnd));
            }
            WM_WINDOWPOSCHANGED => {
                SHAppBarMessage(ABM_WINDOWPOSCHANGED, &mut appbar(hwnd));
            }
            // GPUI moves the window to the size Windows suggests for the new scale, then the bar
            // takes its own height back.
            WM_DPICHANGED => {
                let result = DefSubclassProc(hwnd, message, wparam, lparam);
                place(hwnd, tall);
                return result;
            }
            WM_NCDESTROY => {
                undock(hwnd);
                let _ = RemoveWindowSubclass(hwnd, Some(subclass), SUBCLASS);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}
