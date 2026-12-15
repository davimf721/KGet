//! System tray icon of the egui app on Linux and Windows.
//!
//! The icon lives on its own thread, so it keeps answering while the window
//! is closed (the main thread then only waits for a [`TrayAction`]). Its menu
//! shows how many downloads are active and offers Open, Pause All and Quit.
//!
//! On Linux the KSNI backend (StatusNotifierItem over D-Bus) needs no GTK
//! loop. It only shows an icon when the desktop runs a tray host, so
//! [`Tray::can_hold_app`] asks the session bus before the app hides there.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use eframe::egui;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

/// What the user picked in the tray.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    Open,
    PauseAll,
    Quit,
}

/// Running tray icon. Dropping it removes the icon.
pub struct Tray {
    pub actions: mpsc::Receiver<TrayAction>,
    shutdown: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Tray {
    /// Starts the tray thread. `active` is the number of active downloads to
    /// show; `repaint` wakes the window, when one is open, after each action.
    /// `None` if the icon could not be created.
    pub fn spawn(
        active: Arc<AtomicUsize>,
        repaint: Arc<Mutex<Option<egui::Context>>>,
    ) -> Option<Tray> {
        let (action_tx, actions) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread = {
            let shutdown = shutdown.clone();
            std::thread::Builder::new()
                .name("kget-tray".into())
                .spawn(move || run(action_tx, ready_tx, active, repaint, shutdown))
                .ok()?
        };
        match ready_rx.recv() {
            Ok(Ok(())) => Some(Tray {
                actions,
                shutdown,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                eprintln!("KGet: no tray icon: {e}");
                let _ = thread.join();
                None
            }
            Err(_) => None,
        }
    }

    /// Whether closing the window may leave the app in the tray, where the
    /// user can still see and reopen it.
    pub fn can_hold_app(&self) -> bool {
        tray_host_running()
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Text of the menu's first line and of the tooltip.
pub fn active_label(active: usize) -> String {
    match active {
        0 => "No active downloads".into(),
        1 => "1 active download".into(),
        n => format!("{n} active downloads"),
    }
}

fn run(
    action_tx: mpsc::Sender<TrayAction>,
    ready_tx: mpsc::Sender<Result<(), String>>,
    active: Arc<AtomicUsize>,
    repaint: Arc<Mutex<Option<egui::Context>>>,
    shutdown: Arc<AtomicBool>,
) {
    let status = MenuItem::new(active_label(0), false, None);
    let open = MenuItem::new("Open KGet", true, None);
    let pause_all = MenuItem::new("Pause All", true, None);
    let quit = MenuItem::new("Quit KGet", true, None);
    let menu = Menu::new();
    let built = menu
        .append_items(&[
            &status,
            &PredefinedMenuItem::separator(),
            &open,
            &pause_all,
            &PredefinedMenuItem::separator(),
            &quit,
        ])
        .map_err(|e| e.to_string())
        .and_then(|()| icon())
        .and_then(|icon| {
            TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip(format!("KGet - {}", active_label(0)))
                .with_icon(icon)
                // Left click opens the window; the menu is on the right button.
                .with_menu_on_left_click(false)
                .build()
                .map_err(|e| e.to_string())
        });
    let tray = match built {
        Ok(tray) => {
            let _ = ready_tx.send(Ok(()));
            tray
        }
        Err(e) => {
            let _ = ready_tx.send(Err(e));
            return;
        }
    };

    let send = |action| {
        let _ = action_tx.send(action);
        if let Ok(ctx) = repaint.lock()
            && let Some(ctx) = ctx.as_ref()
        {
            ctx.request_repaint();
        }
    };
    let mut shown = 0;
    while !shutdown.load(Ordering::Relaxed) {
        #[cfg(windows)]
        pump_messages();

        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == *open.id() {
                send(TrayAction::Open);
            } else if event.id == *pause_all.id() {
                send(TrayAction::PauseAll);
            } else if event.id == *quit.id() {
                send(TrayAction::Quit);
            }
        }
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            let left_click = matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
            );
            if left_click {
                send(TrayAction::Open);
            }
        }

        let now = active.load(Ordering::Relaxed);
        if now != shown {
            shown = now;
            status.set_text(active_label(now));
            let _ = tray.set_tooltip(Some(format!("KGet - {}", active_label(now))));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The app logo at tray size.
fn icon() -> Result<Icon, String> {
    let logo = image::load_from_memory(include_bytes!("../logo.png")).map_err(|e| e.to_string())?;
    let small = logo
        .resize(64, 64, image::imageops::FilterType::Lanczos3)
        .into_rgba8();
    let (width, height) = small.dimensions();
    Icon::from_rgba(small.into_raw(), width, height).map_err(|e| e.to_string())
}

/// A Windows tray icon talks to its thread through window messages: dispatch
/// the ones waiting, without blocking, so the loop can also poll the counts.
#[cfg(windows)]
fn pump_messages() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
    };
    // SAFETY: MSG is plain data; PeekMessageW fills it before it is read.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// The notification area always exists on Windows.
#[cfg(windows)]
fn tray_host_running() -> bool {
    true
}

/// A StatusNotifierItem is only drawn when a host has registered the
/// org.kde.StatusNotifierWatcher name: KDE, Xfce, Cinnamon, MATE and Ubuntu's
/// GNOME have one, stock GNOME needs the AppIndicator extension.
#[cfg(target_os = "linux")]
fn tray_host_running() -> bool {
    let check = || -> zbus::Result<bool> {
        let conn = zbus::blocking::Connection::session()?;
        let dbus = zbus::blocking::fdo::DBusProxy::new(&conn)?;
        let name = zbus::names::BusName::try_from("org.kde.StatusNotifierWatcher")?;
        Ok(dbus.name_has_owner(name)?)
    };
    check().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_label_counts() {
        assert_eq!(active_label(0), "No active downloads");
        assert_eq!(active_label(1), "1 active download");
        assert_eq!(active_label(3), "3 active downloads");
    }
}
