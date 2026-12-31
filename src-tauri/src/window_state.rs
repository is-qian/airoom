use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{LogicalSize, PhysicalPosition, WebviewWindow, WindowEvent};

const MIN_WIDTH: f64 = 960.0;
const MIN_HEIGHT: f64 = 640.0;
const DEFAULT_WIDTH: f64 = 1360.0;
const DEFAULT_HEIGHT: f64 = 860.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowState {
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub x: Option<i32>,
    #[serde(default)]
    pub y: Option<i32>,
    #[serde(default)]
    pub maximized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            x: None,
            y: None,
            maximized: false,
        }
    }
}

fn load_window_state(path: &Path) -> Option<WindowState> {
    let raw = std::fs::read_to_string(path).ok()?;
    let st: WindowState = serde_json::from_str(&raw).ok()?;
    if !st.width.is_finite() || !st.height.is_finite() {
        return None;
    }
    Some(st)
}

fn save_window_state(path: &Path, state: &WindowState) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(state) {
        let _ = std::fs::write(path, json);
    }
}

fn position_visible_on_monitors(win: &WebviewWindow, x: i32, y: i32) -> bool {
    let Ok(monitors) = win.available_monitors() else {
        return false;
    };
    if monitors.is_empty() {
        return false;
    }
    monitors.iter().any(|m| {
        let pos = m.position();
        let size = m.size();
        let max_x = pos.x.saturating_add(size.width as i32);
        let max_y = pos.y.saturating_add(size.height as i32);
        x >= pos.x.saturating_sub(100)
            && x <= max_x.saturating_sub(120)
            && y >= pos.y.saturating_sub(40)
            && y <= max_y.saturating_sub(80)
    })
}

fn clamp_size_to_monitor(win: &WebviewWindow, width: f64, height: f64) -> (f64, f64) {
    let mut w = width.max(MIN_WIDTH);
    let mut h = height.max(MIN_HEIGHT);
    if let Ok(Some(mon)) = win.current_monitor() {
        let scale = mon.scale_factor().max(1.0);
        let mon_w = (mon.size().width as f64) / scale;
        let mon_h = (mon.size().height as f64) / scale;
        if mon_w >= MIN_WIDTH {
            w = w.min(mon_w);
        }
        if mon_h >= MIN_HEIGHT {
            h = h.min(mon_h);
        }
    }
    (w, h)
}

fn capture_window_state(win: &WebviewWindow, state: &mut WindowState) -> bool {
    if !win.is_visible().unwrap_or(true) || win.is_minimized().unwrap_or(false) {
        return false;
    }
    let is_max = win.is_maximized().unwrap_or(false);
    state.maximized = is_max;
    if !is_max {
        let scale = win.scale_factor().unwrap_or(1.0).max(0.5);
        if let Ok(size) = win.inner_size() {
            let logical_w = (size.width as f64) / scale;
            let logical_h = (size.height as f64) / scale;
            if logical_w >= MIN_WIDTH && logical_h >= MIN_HEIGHT {
                state.width = logical_w.round();
                state.height = logical_h.round();
            }
        }
        if let Ok(pos) = win.outer_position() {
            state.x = Some(pos.x);
            state.y = Some(pos.y);
        }
    }
    true
}

/// Restore persisted window geometry/maximized state and track future changes.
///
/// When `start_hidden` is true (`--tray`), the window stays hidden and the
/// returned flag indicates whether it should be maximized the first time it is
/// shown.
pub fn init_window_persistence(
    win: &WebviewWindow,
    path: PathBuf,
    start_hidden: bool,
) -> Arc<AtomicBool> {
    let initial = load_window_state(&path).unwrap_or_default();

    let (w, h) = clamp_size_to_monitor(win, initial.width, initial.height);
    let _ = win.set_size(LogicalSize::new(w, h));
    if let (Some(x), Some(y)) = (initial.x, initial.y) {
        if position_visible_on_monitors(win, x, y) {
            let _ = win.set_position(PhysicalPosition::new(x, y));
        }
    }
    let pending_maximize = if start_hidden {
        Arc::new(AtomicBool::new(initial.maximized))
    } else {
        if initial.maximized {
            let _ = win.maximize();
        }
        let _ = win.show();
        let _ = win.set_focus();
        Arc::new(AtomicBool::new(false))
    };

    let state = Arc::new(Mutex::new(WindowState {
        width: w,
        height: h,
        ..initial
    }));
    let seq = Arc::new(AtomicU64::new(0));
    let win_for_events = win.clone();

    win.on_window_event(move |event| match event {
        WindowEvent::Resized(_) | WindowEvent::Moved(_) => {
            let changed = if let Ok(mut guard) = state.lock() {
                capture_window_state(&win_for_events, &mut guard)
            } else {
                false
            };
            if !changed {
                return;
            }
            let ticket = seq.fetch_add(1, Ordering::SeqCst) + 1;
            let seq_clone = Arc::clone(&seq);
            let state_clone = Arc::clone(&state);
            let path_clone = path.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                if seq_clone.load(Ordering::SeqCst) == ticket {
                    if let Ok(guard) = state_clone.lock() {
                        save_window_state(&path_clone, &guard);
                    }
                }
            });
        }
        WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed => {
            if let Ok(mut guard) = state.lock() {
                if capture_window_state(&win_for_events, &mut guard) {
                    save_window_state(&path, &guard);
                }
            }
        }
        _ => {}
    });

    pending_maximize
}
