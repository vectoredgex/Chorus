#![expect(clippy::needless_pass_by_value, reason = "Tauri command extractors require pass-by-value")]

use std::collections::HashMap;
use std::sync::Mutex;

use base64::Engine;
use serde::{Deserialize, Serialize};
use tauri::State;
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use rhema_broadcast::ndi::{NdiRuntime, NdiSessionInfo, NdiStartRequest};

/// Map `output_id` to its Tauri window label (`broadcast-{id}`).
///
/// Output ids are caller-supplied and end up in the window label and URL, so
/// they are restricted to a safe charset. The capability files grant
/// permissions to `broadcast-*`, which covers every label produced here.
fn window_label(output_id: &str) -> Result<String, String> {
    let valid = !output_id.is_empty()
        && output_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid {
        return Err(format!("invalid broadcast output id: {output_id:?}"));
    }
    Ok(format!("broadcast-{output_id}"))
}

/// Map `output_id` to broadcast-output.html URL with query param.
fn window_url(output_id: &str) -> String {
    format!("broadcast-output.html?output={output_id}")
}

/// Display outputs that are switched on, with the monitor area each one covers.
///
/// Such an output's window is hidden while no verse is showing, so whether it
/// is visible does not say whether it is on. A window hidden for NDI is never
/// in here, so it can't pop up on a screen.
#[derive(Default)]
pub struct DisplayOutputs(HashMap<String, DisplayOutput>);

struct DisplayOutput {
    /// The monitor picked for it, as Windows names it.
    monitor: Option<String>,
    area: MonitorArea,
    /// Its monitor was not found the last time; said only once.
    missing: bool,
}

/// Sent to the main window when a verse can't be shown because the screen it
/// belongs on is not connected. Carries the output id.
const EVENT_SCREEN_MISSING: &str = "broadcast:screen-missing";

/// Which of `monitors` (name, is the main one) an output belongs on. A TV that
/// was unplugged can come back under another name: the only other screen is then
/// taken to be it. Never the main one, which would cover the controls.
fn find_monitor(monitors: &[(Option<String>, bool)], wanted: Option<&String>) -> Option<usize> {
    if let Some(i) = monitors.iter().position(|(name, _)| name.as_ref() == wanted) {
        return Some(i);
    }
    let mut others = monitors.iter().enumerate().filter(|(_, (_, main))| !main);
    match (others.next(), others.next()) {
        (Some((i, _)), None) => Some(i),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct MonitorArea {
    pos: tauri::PhysicalPosition<i32>,
    size: tauri::PhysicalSize<u32>,
}

impl MonitorArea {
    fn of(monitor: &tauri::Monitor) -> Self {
        Self { pos: *monitor.position(), size: *monitor.size() }
    }

    fn is_covered_by(self, window: &tauri::WebviewWindow) -> bool {
        window.outer_position().is_ok_and(|p| p == self.pos) && window.outer_size().is_ok_and(|s| s == self.size)
    }

    fn apply(self, window: &tauri::WebviewWindow) -> Result<(), String> {
        window
            .set_position(tauri::Position::Physical(self.pos))
            .and_then(|()| window.set_size(tauri::Size::Physical(self.size)))
            .map_err(|e| {
                log::error!("could not place '{}' on its monitor: {e}", window.label());
                e.to_string()
            })
    }
}

#[derive(Serialize)]
pub struct MonitorInfo {
    pub name: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NdiFrameRequest {
    pub output_id: String,
    pub width: u32,
    pub height: u32,
    pub rgba_base64: String,
}

#[tauri::command]
pub fn list_monitors(app: tauri::AppHandle) -> Result<Vec<MonitorInfo>, String> {
    let monitors = app.available_monitors().map_err(|e| {
        log::error!("list_monitors: available_monitors failed: {e}");
        e.to_string()
    })?;
    log::info!("list_monitors: {} monitor(s) detected", monitors.len());
    Ok(monitors
        .iter()
        .map(|m| {
            let size = m.size();
            MonitorInfo {
                name: m.name().cloned().unwrap_or_else(|| "Unknown".to_string()),
                width: size.width,
                height: size.height,
            }
        })
        .collect())
}

/// A screen the verses could go on.
#[derive(Serialize, PartialEq, Eq, Debug, Clone)]
pub struct OtherScreen {
    /// Its place in the list `open_broadcast_window` counts in.
    pub index: usize,
    pub name: Option<String>,
}

/// The screens besides the main one and the one Chorus is on: a TV or
/// projector that was plugged in. Asked every few seconds, so nothing is
/// logged.
#[tauri::command]
pub fn other_screens(app: tauri::AppHandle) -> Result<Vec<OtherScreen>, String> {
    let monitors = app.available_monitors().map_err(|e| e.to_string())?;
    let main = app.primary_monitor().ok().flatten().map(|m| *m.position());
    let controls = app
        .get_webview_window("main")
        .and_then(|w| w.current_monitor().ok().flatten())
        .map(|m| *m.position());
    let all: Vec<_> = monitors.iter().map(|m| (m.name().cloned(), *m.position())).collect();
    Ok(screens_for_verses(&all, main, controls))
}

fn screens_for_verses(
    all: &[(Option<String>, tauri::PhysicalPosition<i32>)],
    main: Option<tauri::PhysicalPosition<i32>>,
    controls: Option<tauri::PhysicalPosition<i32>>,
) -> Vec<OtherScreen> {
    // Windows counts from the main screen's corner.
    let main = main.unwrap_or_else(|| tauri::PhysicalPosition::new(0, 0));
    all.iter()
        .enumerate()
        .filter(|(_, (_, at))| *at != main && Some(*at) != controls)
        .map(|(index, (name, _))| OtherScreen { index, name: name.clone() })
        .collect()
}

/// Ensure the broadcast window for a given output exists (creates hidden if not).
///
/// Async on purpose: on Windows, building a webview window from a synchronous
/// command deadlocks — the command blocks the thread the window creation
/// needs to dispatch to, and `build()` never returns.
#[tauri::command]
pub async fn ensure_broadcast_window(
    app: tauri::AppHandle,
    output_id: String,
    title: Option<String>,
) -> Result<(), String> {
    let label = window_label(&output_id)?;
    if app.get_webview_window(&label).is_some() {
        return Ok(());
    }
    WebviewWindowBuilder::new(
        &app,
        &label,
        WebviewUrl::App(window_url(&output_id).into()),
    )
    .title(title.unwrap_or_else(|| "Chorus Output".to_string()))
    .inner_size(1920.0, 1080.0)
    .visible(false)
    .skip_taskbar(true)
    .focused(false)
    .build()
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Switch a display output on: put its window, still hidden, on the monitor.
/// [`set_broadcast_visible`] shows it whenever there is a verse, on top of
/// whatever else is on that screen (a Zoom meeting, for example).
///
/// Async on purpose — see [`ensure_broadcast_window`]: sync window creation
/// deadlocks on Windows.
#[tauri::command]
pub async fn open_broadcast_window(
    app: tauri::AppHandle,
    displays: State<'_, Mutex<DisplayOutputs>>,
    output_id: String,
    monitor_index: usize,
    title: Option<String>,
) -> Result<(), String> {
    log::info!("open_broadcast_window: output={output_id}, monitor_index={monitor_index}");
    let label = window_label(&output_id)?;
    let monitors = app.available_monitors().map_err(|e| {
        log::error!("open_broadcast_window: available_monitors failed: {e}");
        e.to_string()
    })?;
    let monitor = monitors.get(monitor_index).ok_or_else(|| {
        let msg = format!(
            "Monitor index {monitor_index} out of range ({} available)",
            monitors.len()
        );
        log::error!("open_broadcast_window: {msg}");
        msg
    })?;

    let pos = monitor.position();
    let size = monitor.size();
    log::info!(
        "open_broadcast_window: target monitor pos=({},{}) size={}x{} scale={}",
        pos.x,
        pos.y,
        size.width,
        size.height,
        monitor.scale_factor()
    );

    // Reuse the window if it already exists (e.g. hidden for NDI), otherwise
    // create it hidden and without geometry: the builder's position/inner_size
    // take logical pixels, so passing the monitor's physical values gets
    // re-multiplied by the scale factor on scaled displays (Windows commonly
    // runs 125-150%), pushing the window off the target monitor. Physical
    // setters after the fact are unambiguous on both paths.
    let window = if let Some(window) = app.get_webview_window(&label) {
        log::info!("open_broadcast_window: reusing existing window '{label}'");
        window
    } else {
        log::info!("open_broadcast_window: creating window '{label}'");
        WebviewWindowBuilder::new(
            &app,
            &label,
            WebviewUrl::App(window_url(&output_id).into()),
        )
        .title(title.unwrap_or_else(|| "Chorus Output".to_string()))
        .visible(false)
        .decorations(false)
        // The shadow would add a border around a window that fills the screen.
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        // The verse must never take the keyboard from Zoom or from Chorus.
        // Not `fullscreen`: Windows activates full-screen windows on show.
        .focused(false)
        .focusable(false)
        .minimizable(false)
        .build()
        .map_err(|e| {
            log::error!("open_broadcast_window: window build failed: {e}");
            e.to_string()
        })?
    };

    let area = MonitorArea::of(monitor);
    area.apply(&window)?;
    displays
        .lock()
        .map_err(|e| e.to_string())?
        .0
        .insert(output_id, DisplayOutput { monitor: monitor.name().cloned(), area, missing: false });
    log::info!("open_broadcast_window: '{label}' ready at ({},{}) {}x{}", pos.x, pos.y, size.width, size.height);

    Ok(())
}

/// Whether a display output is switched on. Its window may be hidden.
#[tauri::command]
pub fn is_broadcast_open(
    app: tauri::AppHandle,
    displays: State<'_, Mutex<DisplayOutputs>>,
    output_id: String,
) -> Result<bool, String> {
    let label = window_label(&output_id)?;
    let on = displays
        .lock()
        .map_err(|e| e.to_string())?
        .0
        .contains_key(&output_id);
    Ok(on && app.get_webview_window(&label).is_some())
}

/// Bring a display output's window up for a verse, or take it away again so
/// the screen behind it is back. Does nothing for outputs that aren't on.
///
/// The monitor is looked up again each time: during a service a TV can be
/// unplugged, plugged into another port, or change its resolution.
///
/// Async on purpose — see [`close_broadcast_window`].
#[tauri::command]
pub async fn set_broadcast_visible(
    app: tauri::AppHandle,
    displays: State<'_, Mutex<DisplayOutputs>>,
    output_id: String,
    visible: bool,
) -> Result<(), String> {
    let label = window_label(&output_id)?;
    let Some(window) = app.get_webview_window(&label) else {
        return Ok(());
    };
    // Asked for before taking the lock, which the window thread may need.
    let monitors = if visible { app.available_monitors().unwrap_or_default() } else { Vec::new() };
    // Windows counts from the main screen's corner.
    let main = app.primary_monitor().ok().flatten().map_or(tauri::PhysicalPosition::new(0, 0), |m| *m.position());
    let area = {
        let mut displays = displays.lock().map_err(|e| e.to_string())?;
        let Some(output) = displays.0.get_mut(&output_id) else {
            return Ok(());
        };
        if !monitors.is_empty() && output.monitor.is_some() {
            let known: Vec<_> =
                monitors.iter().map(|m| (m.name().cloned(), *m.position() == main)).collect();
            if let Some(i) = find_monitor(&known, output.monitor.as_ref()) {
                let area = MonitorArea::of(&monitors[i]);
                if area != output.area {
                    log::info!("set_broadcast_visible: the screen of '{label}' changed, following it");
                }
                output.area = area;
                output.missing = false;
            } else {
                let first_time = !std::mem::replace(&mut output.missing, true);
                drop(displays);
                if first_time {
                    log::warn!("set_broadcast_visible: the screen of '{label}' is not connected");
                    let _ = app.emit_to("main", EVENT_SCREEN_MISSING, &output_id);
                }
                // Left up, Windows would move it onto the laptop's own screen.
                return window.hide().map_err(|e| e.to_string());
            }
        }
        output.area
    };
    if window.is_visible().map_err(|e| e.to_string())? == visible {
        if visible && !area.is_covered_by(&window) {
            area.apply(&window)?;
        }
        return Ok(());
    }

    let result = if visible {
        area.apply(&window)?;
        // Off and on again puts it above other always-on-top windows, such as
        // the taskbar or Zoom's own floating ones.
        window
            .set_always_on_top(false)
            .and_then(|()| window.set_always_on_top(true))
            .and_then(|()| window.show())
    } else {
        window.hide()
    };
    result.map_err(|e| {
        log::error!("set_broadcast_visible: '{label}' visible={visible} failed: {e}");
        e.to_string()
    })?;
    log::info!("set_broadcast_visible: '{label}' visible={visible}");
    Ok(())
}

/// Async on purpose — `Window::hide`/`close` also round-trip through the
/// main thread and can deadlock in a sync command on Windows.
#[tauri::command]
pub async fn close_broadcast_window(
    app: tauri::AppHandle,
    output_id: String,
    runtime: State<'_, Mutex<NdiRuntime>>,
    displays: State<'_, Mutex<DisplayOutputs>>,
) -> Result<(), String> {
    let label = window_label(&output_id)?;
    displays
        .lock()
        .map_err(|e| e.to_string())?
        .0
        .remove(&output_id);
    if let Some(window) = app.get_webview_window(&label) {
        let ndi_active = runtime
            .lock()
            .map_err(|e| e.to_string())?
            .is_active(&output_id);
        if ndi_active {
            log::info!("close_broadcast_window: NDI active for '{output_id}', hiding window instead of closing");
            window.hide().map_err(|e| {
                log::error!("close_broadcast_window: hide failed: {e}");
                e.to_string()
            })?;
        } else {
            log::info!("close_broadcast_window: closing '{output_id}' window");
            window.close().map_err(|e| {
                log::error!("close_broadcast_window: close failed: {e}");
                e.to_string()
            })?;
        }
    } else {
        log::info!("close_broadcast_window: no '{output_id}' window to close");
    }
    Ok(())
}

#[tauri::command]
pub fn start_ndi(
    output_id: String,
    runtime: State<'_, Mutex<NdiRuntime>>,
    request: NdiStartRequest,
) -> Result<NdiSessionInfo, String> {
    let mut runtime = runtime.lock().map_err(|e| e.to_string())?;
    runtime.start(output_id, request).map_err(|e| {
        log::error!("start_ndi failed: {e}");
        e.to_string()
    })
}

#[tauri::command]
pub fn stop_ndi(output_id: String, runtime: State<'_, Mutex<NdiRuntime>>) -> Result<(), String> {
    let mut runtime = runtime.lock().map_err(|e| e.to_string())?;
    runtime.stop(&output_id);
    Ok(())
}

#[derive(Serialize)]
pub struct NdiStatusResponse {
    pub active: bool,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

#[tauri::command]
pub fn get_ndi_status(
    output_id: String,
    runtime: State<'_, Mutex<NdiRuntime>>,
) -> Result<Option<NdiStatusResponse>, String> {
    let runtime = runtime.lock().map_err(|e| e.to_string())?;
    match runtime.current_info(&output_id) {
        Some(info) => Ok(Some(NdiStatusResponse {
            active: true,
            width: info.width,
            height: info.height,
            fps: info.fps,
        })),
        None => Ok(None),
    }
}

// Decoding a full picture takes a while: not on the window's own thread.
#[tauri::command(async)]
pub fn push_ndi_frame(
    runtime: State<'_, Mutex<NdiRuntime>>,
    request: NdiFrameRequest,
) -> Result<(), String> {
    let rgba_data = base64::engine::general_purpose::STANDARD
        .decode(&request.rgba_base64)
        .map_err(|e| format!("base64 decode error: {e}"))?;
    let mut runtime = runtime.lock().map_err(|e| e.to_string())?;
    runtime
        .send_frame_rgba(&request.output_id, request.width, request.height, &rgba_data)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::{find_monitor, screens_for_verses, window_label};

    fn screens(list: &[(&str, bool)]) -> Vec<(Option<String>, bool)> {
        list.iter().map(|(n, main)| (Some((*n).to_string()), *main)).collect()
    }

    #[test]
    fn an_output_stays_on_its_own_screen() {
        let tv = "DISPLAY2".to_string();
        let find = |list: &[(&str, bool)]| find_monitor(&screens(list), Some(&tv));
        assert_eq!(find(&[("DISPLAY1", true), ("DISPLAY2", false)]), Some(1));
        assert_eq!(find(&[("DISPLAY2", false), ("DISPLAY1", true)]), Some(0));
        // Plugged in again under a new name.
        assert_eq!(find(&[("DISPLAY1", true), ("DISPLAY3", false)]), Some(1));
        // Two others: no telling which is the TV.
        assert_eq!(find(&[("DISPLAY1", true), ("DISPLAY3", false), ("DISPLAY4", false)]), None);
        // Unplugged: never over the controls.
        assert_eq!(find(&[("DISPLAY1", true)]), None);
        // Unless the laptop's own screen is the one picked.
        assert_eq!(find_monitor(&screens(&[("DISPLAY1", true)]), Some(&"DISPLAY1".to_string())), Some(0));
    }

    #[test]
    fn only_a_screen_without_the_controls_is_for_verses() {
        let at = |x: i32| tauri::PhysicalPosition::new(x, 0);
        let laptop = (Some("DISPLAY1".to_string()), at(0));
        let tv = (Some("DISPLAY2".to_string()), at(1920));
        let find = |all: &[_], controls| {
            screens_for_verses(all, Some(at(0)), Some(controls)).iter().map(|s| s.index).collect::<Vec<_>>()
        };
        assert_eq!(find(&[laptop.clone(), tv.clone()], at(0)), [1]);
        assert_eq!(find(&[tv.clone(), laptop.clone()], at(0)), [0]);
        assert!(find(std::slice::from_ref(&laptop), at(0)).is_empty());
        // Chorus itself was moved to the second screen.
        assert!(find(&[laptop, tv], at(1920)).is_empty());
    }

    #[test]
    fn window_label_formats_valid_ids() {
        assert_eq!(window_label("main").unwrap(), "broadcast-main");
        assert_eq!(
            window_label("3f2a9c10-4b7e-4d2a-9c51-8e6f0a1b2c3d").unwrap(),
            "broadcast-3f2a9c10-4b7e-4d2a-9c51-8e6f0a1b2c3d"
        );
        assert_eq!(window_label("out_2").unwrap(), "broadcast-out_2");
    }

    #[test]
    fn window_label_rejects_unsafe_ids() {
        assert!(window_label("").is_err());
        assert!(window_label("has space").is_err());
        assert!(window_label("dot.dot").is_err());
        assert!(window_label("query?x=1").is_err());
        assert!(window_label("slash/id").is_err());
    }
}
