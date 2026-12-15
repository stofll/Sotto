use std::{
    sync::{
        mpsc::{channel, Receiver, RecvTimeoutError, Sender},
        LazyLock, Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};

use tauri::{
    command, AppHandle, Emitter, Listener, Manager, PhysicalPosition, Position, WebviewUrl,
    WebviewWindowBuilder,
};

#[cfg(windows)]
use super::windows::win_util::{
    apply_noactivate_styles, extract_hwnd, force_topmost_noactivate, hide_window, install_nc_guard,
    set_window_cloaked, show_window_noactivate,
};

const OVERLAY_LABEL: &str = "overlay";
// Where the window is born, before `position_overlay` places it. -32000 is
// the standard Win32 "minimized" sentinel, so nothing is visible even if
// something shows the window before we are ready for it. Not a parking spot
// to return to: a window that sits entirely outside every monitor gets
// classified as occluded and stops being composited.
const OFFSCREEN_X: i32 = -32000;
const OFFSCREEN_Y: i32 = -32000;

use crate::overlay_notch::{ear_width, notch_origin, notch_window, NotchFit};
use crate::overlay_preferences::{Layout, OverlayPreferences};

static PREFERENCES: LazyLock<Mutex<OverlayPreferences>> =
    LazyLock::new(|| Mutex::new(OverlayPreferences::from_config(&serde_json::Value::Null)));
static PRESENTATION: Mutex<(bool, bool)> = Mutex::new((false, false));
/// The cut-out the notch shell was last placed around; `None` without one.
static NOTCH: Mutex<Option<NotchFit>> = Mutex::new(None);

fn preferences() -> OverlayPreferences {
    crate::mutex_recover::lock(&PREFERENCES).clone()
}

pub fn configure(config: &serde_json::Value) {
    post(OverlayOp::Configure(OverlayPreferences::from_config(
        config,
    )));
}

static LAST_STATE: Mutex<Option<String>> = Mutex::new(None);
static OVERLAY_READY: Mutex<bool> = Mutex::new(false);
static WINDOW_CREATE_LOCK: Mutex<()> = Mutex::new(());
/// Whether the pill is currently drawn.
///
/// This is the logical pill state rather than a direct visibility query. It
/// keeps duplicate state events from repeating reveal/z-order work and stays
/// consistent across the pre-warmed and hidden window paths.
static ON_SCREEN: Mutex<bool> = Mutex::new(false);
/// The last `overlay-pointer` sent: `Some(None)` means "outside".
static POINTER_INSIDE: Mutex<Option<Option<PointerAt>>> = Mutex::new(None);

/// The pointer over the overlay window, in CSS pixels from its top-left
/// corner. React hit-tests it against the visible shell, which can be much
/// smaller than the window: the captions chip sits in a 600 px wide window.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
struct PointerAt {
    x: f64,
    y: f64,
}

fn is_on_screen() -> bool {
    ON_SCREEN.lock().map(|g| *g).unwrap_or(false)
}

fn set_on_screen(value: bool) {
    if let Ok(mut guard) = ON_SCREEN.lock() {
        *guard = value;
    }
}

// ---------------------------------------------------------------------------
// Overlay worker thread.
//
// Every operation that touches the overlay window runs here, one at a time,
// and nothing else is allowed to touch it. The reason is a deadlock that
// froze the whole app:
//
//   * Tauri runs a non-`async` `#[command]` on the MAIN thread.
//   * `WebviewWindow::emit` / `show` / `set_position` / `is_visible` /
//     `primary_monitor` called from any other thread post a message to the
//     event loop and block until the MAIN thread answers.
//   * Engine events (`whisper-cancelled`, `recording-started`, …) are
//     delivered on a tokio worker.
//
// So the old code — a `WINDOW_VISIBILITY_LOCK` taken by both `hide()` on the
// main thread (React's `invoke("hide")`) and `hide()` on a tokio thread (the
// `whisper-cancelled` listener) — deadlocks the moment both fire together,
// which is exactly what cancelling does: the tokio side grabs the lock and
// then waits for the main thread, while the main thread waits for the lock.
// Windows then draws its unresponsive-window placeholder: a white box with
// the default frame, titled "Overlay".
//
// With a worker thread the commands only enqueue and return instantly, so
// the main thread never holds a lock the window code needs, and the worker
// is free to block on main-thread round-trips. The channel also preserves
// ordering, which the mutex never guaranteed.
// ---------------------------------------------------------------------------

enum OverlayOp {
    // Only the worker may install a snapshot or decide to retire it.
    Session(&'static str, serde_json::Value),
    Dismiss {
        session_id: Option<u64>,
        entry_id: Option<u64>,
    },
    Show(String),
    ShowFor(String, Duration),
    /// Start leaving: the WebView plays its exit, then `Conceal` follows.
    Hide,
    /// Actually take the window off screen. Only the worker's own deadline
    /// produces it, `LEAVE_DURATION` after a `Hide`.
    Conceal,
    Configure(OverlayPreferences),
    Presentation {
        streaming: bool,
        needs_text: bool,
    },
}

/// How long the WebView has for its exit animation before the window is
/// concealed. The overlay's CSS keeps every exit shorter than this; the
/// window stays on screen, transparent, for the rest.
const LEAVE_DURATION: Duration = Duration::from_millis(220);

static OP_TX: OnceLock<Sender<OverlayOp>> = OnceLock::new();

fn post(op: OverlayOp) {
    match OP_TX.get() {
        Some(tx) => {
            if tx.send(op).is_err() {
                log::warn!("worker thread is gone, dropping op");
            }
        }
        None => log::warn!("worker thread not started yet, dropping op"),
    }
}

/// One deadline belongs to the worker's current presentation. Replacing or
/// hiding that presentation discards its deadline, even if the next state
/// has the same name. No detached timer can enqueue a stale hide afterwards.
///
/// `conceal` is the end of a leave in progress. A new presentation cancels
/// it, so a dictation started during the exit keeps the window on screen
/// instead of waiting for it to disappear first.
#[derive(Default)]
struct AutoHide {
    deadline: Option<Instant>,
    conceal: Option<Instant>,
}

impl AutoHide {
    fn observe(&mut self, op: &OverlayOp, now: Instant) {
        match op {
            OverlayOp::ShowFor(_, delay) => {
                self.deadline = Some(now + *delay);
                self.conceal = None;
            }
            OverlayOp::Show(_) => {
                self.deadline = None;
                self.conceal = None;
            }
            OverlayOp::Hide => self.deadline = None,
            OverlayOp::Conceal => self.conceal = None,
            OverlayOp::Configure(_)
            | OverlayOp::Presentation { .. }
            | OverlayOp::Session(..)
            | OverlayOp::Dismiss { .. } => {}
        }
    }

    /// Called when a `Hide` has started an exit animation; a second hide
    /// during the same exit keeps the first deadline.
    fn leave(&mut self, now: Instant) {
        self.conceal.get_or_insert(now + LEAVE_DURATION);
    }

    fn receive(&self, rx: &Receiver<OverlayOp>) -> Option<OverlayOp> {
        // The earlier of the two deadlines; a conceal wins a tie, since the
        // hide it would race has already happened.
        let conceal_first = match (self.conceal, self.deadline) {
            (Some(conceal), Some(deadline)) => conceal <= deadline,
            (conceal, _) => conceal.is_some(),
        };
        let Some(at) = (if conceal_first {
            self.conceal
        } else {
            self.deadline
        }) else {
            return rx.recv().ok();
        };
        match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
            Ok(op) => Some(op),
            Err(RecvTimeoutError::Timeout) if conceal_first => Some(OverlayOp::Conceal),
            Err(RecvTimeoutError::Timeout) => Some(OverlayOp::Hide),
            Err(RecvTimeoutError::Disconnected) => None,
        }
    }
}

/// Spawn the overlay worker. Call once from `lib.rs::setup()`; later calls
/// are ignored.
pub fn start_worker(app: AppHandle) {
    let (tx, rx) = channel::<OverlayOp>();
    if OP_TX.set(tx).is_err() {
        return;
    }
    if let Ok(config) = crate::config::Config::load(&app) {
        *crate::mutex_recover::lock(&PREFERENCES) =
            OverlayPreferences::from_config(config.as_value());
    }
    thread::spawn(move || {
        let mut auto_hide = AutoHide::default();
        while let Some(op) = auto_hide.receive(&rx) {
            let Some(op) =
                resolve_session_op(op, &mut crate::mutex_recover::lock(&SESSION_SNAPSHOT))
            else {
                continue;
            };
            auto_hide.observe(&op, Instant::now());
            let result = match op {
                OverlayOp::Show(state) | OverlayOp::ShowFor(state, _) => apply_show(&app, state),
                OverlayOp::Hide => begin_leave(&app).map(|leaving| {
                    if leaving {
                        auto_hide.leave(Instant::now());
                    }
                }),
                OverlayOp::Conceal => apply_hide(&app),
                OverlayOp::Session(..) | OverlayOp::Dismiss { .. } => unreachable!(),
                OverlayOp::Configure(next) => {
                    *crate::mutex_recover::lock(&PREFERENCES) = next;
                    refresh_geometry(&app)
                }
                OverlayOp::Presentation {
                    streaming,
                    needs_text,
                } => {
                    *crate::mutex_recover::lock(&PRESENTATION) = (streaming, needs_text);
                    refresh_geometry(&app)
                }
            };
            if let Err(e) = result {
                log::warn!("worker op failed: {e}");
            }
        }
    });
}

/// Stop showing the pill.
///
/// The window used to stay visible and on-screen on Windows while React
/// rendered an empty transparent document. That avoided rebuilding the DWM
/// composition surface, but it also left the native HWND alive. If Windows
/// repainted or restored any non-client style, the empty WebView exposed a
/// permanent system frame titled "Overlay" until the application exited.
///
/// Actually hiding the window is the only reliable way to guarantee that no
/// native fallback surface can remain visible. `apply_show` primes React
/// while the window is hidden before `reveal` shows it again, which keeps the
/// WebView's next frame ready and limits the redirection-bitmap flash that the
/// old hide/show implementation suffered from.
fn conceal(window: &tauri::WebviewWindow) -> Result<(), String> {
    #[cfg(windows)]
    {
        let hwnd = extract_hwnd(window)?;
        // Issue #24: the reported flash happens here, on the first cancel.
        // Three snapshots bracket the two calls, so a caption that appears
        // between any two of them names the call that brought it back.
        crate::windows::overlay_diag::snapshot(hwnd, "conceal:enter");
        // Cloak first: DWM stops presenting the HWND before ShowWindow
        // gets a chance to expose any intermediate native frame.
        if let Err(e) = set_window_cloaked(hwnd, true) {
            log::warn!("cloak before hide failed (falling back to SW_HIDE): {e}");
        }
        crate::windows::overlay_diag::snapshot(hwnd, "conceal:after-cloak");
        hide_window(hwnd);
        crate::windows::overlay_diag::snapshot(hwnd, "conceal:after-hide");
        // The enumeration is the half that can exonerate our HWND entirely:
        // a frame drawn by a window of another class is not ours to restyle.
        crate::windows::overlay_diag::enumerate_top_level(hwnd, "conceal:after-hide");
        Ok(())
    }
    #[cfg(not(windows))]
    {
        window.hide().map_err(|e| e.to_string())
    }
}

/// Start showing the pill. The Windows path performs no show and no move in
/// the steady state. After a conceal it shows the already-primed WebView,
/// reapplies the styles that tao may rebuild on a visibility transition,
/// then stops passing clicks through and re-asserts z-order.
fn reveal(window: &tauri::WebviewWindow) -> Result<(), String> {
    #[cfg(windows)]
    {
        let hwnd = extract_hwnd(window)?;
        crate::windows::overlay_diag::snapshot(hwnd, "reveal:enter");
        // Keep every intermediate frame behind DWM's cloak. This covers
        // the first ShowWindow/HideWindow cycle, where USER32 otherwise
        // briefly presents the native caption before settling.
        if let Err(e) = set_window_cloaked(hwnd, true) {
            log::warn!("cloak before show failed (continuing): {e}");
        }
        // Before the restyle, so a caption present here proves something
        // between window creation and this point put it back — which is
        // the tao-rebuild hypothesis in one line.
        crate::windows::overlay_diag::snapshot(hwnd, "reveal:before-styles");
        apply_noactivate_styles(hwnd);
        crate::windows::overlay_diag::snapshot(hwnd, "reveal:after-styles");
        show_window_noactivate(hwnd);
        crate::windows::overlay_diag::snapshot(hwnd, "reveal:after-show");
        force_topmost_noactivate(hwnd);
        // Once ShowWindow marks the surface visible, give WebView2 a
        // frame to submit the already-queued React state before DWM is
        // allowed to present it.
        thread::sleep(Duration::from_millis(16));
        if let Err(e) = set_window_cloaked(hwnd, false) {
            log::warn!("uncloak after show failed: {e}");
        }
        crate::windows::overlay_diag::snapshot(hwnd, "reveal:after-uncloak");
        crate::windows::overlay_diag::enumerate_top_level(hwnd, "reveal:after-uncloak");
    }
    #[cfg(target_os = "linux")]
    if crate::linux_input::wayland() {
        // A regular Wayland toplevel can steal the focus even when it is
        // marked non-focusable. Never send a paste into our own overlay.
        use gtk_layer_shell::LayerShell;
        let overlay = window.clone();
        return window
            .run_on_main_thread(move || {
                if overlay.gtk_window().is_ok_and(|gtk| gtk.is_layer_window()) {
                    let _ = overlay.show();
                }
            })
            .map_err(|e| e.to_string());
    }
    #[cfg(not(windows))]
    {
        window.show().map_err(|e| e.to_string())?;
        #[cfg(target_os = "macos")]
        apply_macos_overlay_style(window)?;
    }
    Ok(())
}

fn set_last_state(state: Option<&str>) {
    if let Ok(mut guard) = LAST_STATE.lock() {
        *guard = state.map(|s| s.to_string());
    }
}

static SESSION_SNAPSHOT: Mutex<Option<serde_json::Value>> = Mutex::new(None);

// A late webview needs the same identity and result as a live listener.
// Keep only presentation fields, never the draft or recognised text.
fn resolve_session_op(
    op: OverlayOp,
    snapshot: &mut Option<serde_json::Value>,
) -> Option<OverlayOp> {
    let (phase, data) = match op {
        OverlayOp::Session(phase, data) => (phase, data),
        OverlayOp::Dismiss {
            session_id,
            entry_id,
        } => {
            let current = snapshot.as_ref();
            if current.and_then(|s| s["session_id"].as_u64()) != session_id
                || current.and_then(|s| s["entry_id"].as_u64()) != entry_id
            {
                return None;
            }
            return Some(OverlayOp::Hide);
        }
        other => return Some(other),
    };
    let id = data.as_u64().or_else(|| data["session_id"].as_u64());
    match phase {
        "end" => {
            if id.is_none() || snapshot.as_ref()?["session_id"].as_u64() != id {
                return None;
            }
            *snapshot = None;
            return Some(OverlayOp::Hide);
        }
        "loading" | "ready" => {
            let (from, to) = if phase == "loading" {
                ("processing", "loading")
            } else {
                ("loading", "processing")
            };
            let current = snapshot.as_mut().filter(|s| s["state"] == from)?;
            current["state"] = to.into();
            return Some(OverlayOp::Show(to.into()));
        }
        _ => (),
    }
    let previous = snapshot.as_ref().and_then(|s| s["session_id"].as_u64());
    if id.is_some() && previous > id {
        return None;
    }
    let mut next = serde_json::json!({"state":phase,"session_id":id});
    if phase == "pasted" {
        for field in ["length", "destination", "ai_processing"] {
            next[field] = data[field].clone();
        }
    }
    if phase == "error" {
        next["message"] = data["message"].clone();
    }
    if phase == "late" {
        if snapshot.is_some() {
            return None;
        }
        next["entry_id"] = data["entry_id"].clone();
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    if id.is_some() && id == previous {
        if let Some(old) = snapshot.as_ref() {
            for field in ["started_at", "stopped_at", "decoded_at"] {
                next[field] = old[field].clone();
            }
        }
    }
    match phase {
        "recording" => next["started_at"] = now.into(),
        "processing" if next["stopped_at"].is_null() => next["stopped_at"] = now.into(),
        "done" => next["decoded_at"] = now.into(),
        _ => (),
    }
    let delay = match phase {
        "done" => Some(STUCK_OVERLAY_TIMEOUT_MS),
        "pasted" => Some(pasted_hold_ms(
            preferences().pasted_hold_ms,
            pasted_note_warns(&next),
        )),
        "late" => Some(LATE_ANSWER_NOTE_MS),
        "error" => Some(AUTO_HIDE_DELAY_MS),
        _ => None,
    };
    *snapshot = Some(next);
    Some(match delay {
        Some(ms) => OverlayOp::ShowFor(phase.into(), Duration::from_millis(ms)),
        None => OverlayOp::Show(phase.into()),
    })
}

#[command]
pub fn current_state() -> Option<serde_json::Value> {
    crate::mutex_recover::lock(&SESSION_SNAPSHOT)
        .clone()
        .or_else(|| visible_state().map(serde_json::Value::String))
}

fn visible_state() -> Option<String> {
    LAST_STATE.lock().ok().and_then(|g| g.clone())
}

#[command]
pub fn overlay_ready() {
    *crate::mutex_recover::lock(&OVERLAY_READY) = true;
}

fn wait_until_ready(timeout: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < timeout {
        if OVERLAY_READY.lock().map(|g| *g).unwrap_or(false) {
            return true;
        }
        thread::sleep(Duration::from_millis(8));
    }
    false
}

/// Build the overlay window if it doesn't exist yet, parked off-screen and hidden.
///
/// Called once at app startup. The transparent + decorations(false) combination
/// is the canonical cross-platform pattern (same as Handy, open-whisper) —
/// CSS inside React draws the pill shape with anti-aliasing, so we don't need
/// SetWindowRgn or any other Win32 chrome hacks. The single Win32-specific call
/// (`apply_noactivate_styles`) sets WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW so the
/// pill never steals focus from the target app.
///
/// # Deadlock prevention
///
/// `WINDOW_CREATE_LOCK` is acquired only for the double-check + ready-flag
/// reset, then released **before** `WebviewWindowBuilder::build()` (which
/// takes 200–500 ms to spawn a webview). Holding a global mutex across a
/// webview spawn is a deadlock smell — any future caller that takes a second
/// mutex in the same path would risk a cross-mutex deadlock.
#[cfg_attr(not(windows), allow(unused_variables))]
pub fn ensure_window(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window(OVERLAY_LABEL).is_some() {
        return Ok(());
    }

    // Scope: take the lock only for the double-check + ready-flag reset.
    // The lock must NOT be held across the heavy .build() call below.
    {
        let _guard = WINDOW_CREATE_LOCK
            .lock()
            .map_err(|_| "overlay window creation lock poisoned".to_string())?;
        if app.get_webview_window(OVERLAY_LABEL).is_some() {
            return Ok(());
        }

        if let Ok(mut guard) = OVERLAY_READY.lock() {
            *guard = false;
        }
    } // WINDOW_CREATE_LOCK released here

    let prefs = preferences();
    let (width, height) = prefs.window_size(prefs.layout(false, false));
    let window =
        WebviewWindowBuilder::new(app, OVERLAY_LABEL, WebviewUrl::App("overlay.html".into()))
            .title("Overlay")
            .inner_size(width, height)
            .position(OFFSCREEN_X as f64, OFFSCREEN_Y as f64)
            .resizable(false)
            .decorations(false)
            .shadow(false)
            .transparent(true)
            .always_on_top(true)
            .visible_on_all_workspaces(true)
            .skip_taskbar(true)
            .focused(false)
            .focusable(false)
            .visible(false)
            .build()
            .map_err(|e| e.to_string())?;

    #[cfg(windows)]
    {
        let hwnd = extract_hwnd(&window)?;
        crate::windows::overlay_diag::snapshot(hwnd, "ensure_window:after-build");
        // The guard is installed before the styles are edited, not after:
        // it must precede any frame, not any style. Styles applied after it
        // still take effect — they go through SetWindowLongPtrW, not through
        // the window procedure.
        //
        // SAFETY: `install_nc_guard` must run on the window's creating
        // thread. In the normal case it does: the window is built once from
        // `setup` (lib.rs) on the main thread, and the `apply_show` worker's
        // own `ensure_window` call finds it already there and returns early.
        // The exception is a startup build that failed — `setup` only logs
        // that — after which the first `apply_show` takes the creation path
        // from the worker thread, while tao still creates the HWND on the
        // main one. Fixing that means dispatching this call through
        // `run_on_main_thread`, which moves the guard behind the first turn
        // of the event loop, so it is a deliberate change and not a
        // drive-by one.
        if let Err(e) = unsafe { install_nc_guard(hwnd) } {
            log::warn!("non-client guard not installed: {e}");
        }
        apply_noactivate_styles(hwnd);
        // The baseline. Every later snapshot is read as a diff against this
        // one, so it has to be taken before anything else can touch the
        // window — including WebView2 finishing its own initialisation.
        crate::windows::overlay_diag::snapshot(hwnd, "ensure_window:after-styles");
    }
    #[cfg(target_os = "macos")]
    apply_macos_overlay_style(&window)?;
    Ok(())
}

/// macOS counterpart of `apply_noactivate_styles`: lift the NSWindow above
/// regular app windows and let it follow the user across Spaces and into
/// full-screen apps. `always_on_top` alone maps to NSFloatingWindowLevel,
/// which loses to full-screen windows and stays glued to the Space the
/// window was created on.
#[cfg(target_os = "macos")]
fn apply_macos_overlay_style(window: &tauri::WebviewWindow) -> Result<(), String> {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    let ns_window = window.ns_window().map_err(|e| e.to_string())? as usize;
    window
        .run_on_main_thread(move || {
            let ns = ns_window as *mut AnyObject;
            // SAFETY: `ns_window` is the live NSWindow of a window we still
            // hold, this closure runs on the main thread (AppKit's
            // requirement for both selectors), and each selector is sent
            // with the argument type NSWindow declares for it.
            unsafe {
                // NSStatusWindowLevel (25): above normal + floating windows and
                // above full-screen app content, below screen savers/menus.
                let _: () = msg_send![ns, setLevel: 25isize];
                // CanJoinAllSpaces (1<<0) | IgnoresCycle (1<<6) |
                // FullScreenAuxiliary (1<<8): follow every Space including
                // full-screen ones, never participate in Cmd+` cycling.
                let behavior: usize = (1 << 0) | (1 << 6) | (1 << 8);
                let _: () = msg_send![ns, setCollectionBehavior: behavior];
                // The overlay is not the key window. AppKit still withholds
                // mouse-moved events from WKWebView until a click, so CSS
                // :hover and pointerenter stay dead on the first recording.
                // `start_macos_pointer_watch` drives `data-hovered` instead.
                let _: () = msg_send![ns, setAcceptsMouseMovedEvents: true];
                let _: () = msg_send![ns, setIgnoresMouseEvents: false];
            }
        })
        .map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
struct MacosPointerWatch {
    timer: objc2::rc::Retained<objc2_foundation::NSTimer>,
}

#[cfg(target_os = "macos")]
unsafe impl Send for MacosPointerWatch {}

#[cfg(target_os = "macos")]
static MACOS_POINTER_WATCH: Mutex<Option<MacosPointerWatch>> = Mutex::new(None);

/// WKWebView on a non-key window does not run CSS :hover or pointerenter
/// until a click, even with `setAcceptsMouseMovedEvents`. Hit-test the
/// cursor against the window frame on the main run loop while the overlay
/// is visible and drive `overlay-pointer` from that.
#[cfg(target_os = "macos")]
fn start_macos_pointer_watch(window: &tauri::WebviewWindow) {
    let window = window.clone();
    let _ = window
        .clone()
        .run_on_main_thread(move || start_macos_pointer_watch_main(window));
}

#[cfg(target_os = "macos")]
fn stop_macos_pointer_watch(window: &tauri::WebviewWindow) {
    let _ = window.run_on_main_thread(stop_macos_pointer_watch_main);
}

#[cfg(target_os = "macos")]
fn start_macos_pointer_watch_main(window: tauri::WebviewWindow) {
    use std::ptr::NonNull;

    use block2::RcBlock;
    use objc2::runtime::AnyObject;
    use objc2_foundation::{NSRunLoop, NSRunLoopCommonModes, NSTimer};

    stop_macos_pointer_watch_main();
    let Ok(ns) = window.ns_window() else {
        return;
    };
    let ns = ns as usize;
    let window_for_timer = window.clone();
    let block = RcBlock::new(move |_timer: NonNull<NSTimer>| {
        if !is_on_screen() {
            return;
        }
        let at = cursor_over_overlay_ns(ns as *mut AnyObject);
        emit_overlay_pointer(&window_for_timer, at);
    });
    // SAFETY: the block is Send (`WebviewWindow` + `usize`) and the timer
    // is created on the main thread, which is where it must be invalidated.
    let timer =
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.03, true, &block) };
    // Keep hover tracking alive during AppKit menu/mouse tracking loops.
    // SAFETY: both objects belong to the main thread; the mode is an AppKit constant.
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
    *crate::mutex_recover::lock(&MACOS_POINTER_WATCH) = Some(MacosPointerWatch { timer });
    emit_overlay_pointer(&window, cursor_over_overlay_ns(ns as *mut AnyObject));
}

#[cfg(target_os = "macos")]
fn stop_macos_pointer_watch_main() {
    if let Some(watch) = crate::mutex_recover::lock(&MACOS_POINTER_WATCH).take() {
        watch.timer.invalidate();
    }
}

#[cfg(target_os = "macos")]
fn cursor_over_overlay_ns(ns_window: *mut objc2::runtime::AnyObject) -> Option<PointerAt> {
    use objc2_app_kit::{NSEvent, NSWindow};

    if ns_window.is_null() {
        return None;
    }
    // SAFETY: `ns_window` is the live overlay NSWindow and this runs on
    // the main thread, which AppKit requires for `frame` / `mouseLocation`.
    let window = unsafe { &*ns_window.cast::<NSWindow>() };
    let mouse = NSEvent::mouseLocation();
    let frame = window.frame();
    // AppKit points are CSS pixels already, and its frame grows upwards.
    pointer_at(
        (mouse.x, mouse.y),
        (frame.origin.x, frame.origin.y),
        (frame.size.width, frame.size.height),
        1.0,
        true,
    )
}

/// Worker-thread body of `OverlayOp::Show`.
fn apply_show(app: &AppHandle, state: String) -> Result<(), String> {
    let prev_state = visible_state();
    log::debug!("apply_show({state}); current_state={prev_state:?}");
    if state == "recording" && matches!(prev_state.as_deref(), Some("pasted" | "error" | "late")) {
        *crate::mutex_recover::lock(&PRESENTATION) = (false, false);
    }
    set_last_state(Some(&state));
    ensure_window(app)?;
    let window = app
        .get_webview_window(OVERLAY_LABEL)
        .ok_or_else(|| "overlay window missing after ensure_window".to_string())?;
    wait_until_ready(Duration::from_millis(500));
    position_overlay(&window)?;
    // Prime the hidden WebView before making its HWND visible. In particular,
    // after a real window.hide() this prevents show() from presenting the
    // previous transparent/default surface while React catches up.
    window
        .emit("overlay-state", current_state())
        .map_err(|e| e.to_string())?;
    if !is_on_screen() {
        // Issue #24: number the show/hide cycles. The defect is reported on
        // the first cancel after launch, so every diagnostic line carries
        // the cycle it belongs to and cycle=1 is the only one that matters.
        #[cfg(windows)]
        {
            crate::windows::overlay_diag::begin_cycle();
            crate::windows::overlay_diag::probe_main_thread(app, "show:enter");
        }
        // `emit` schedules React's update. Give WebView2 one frame to paint
        // while the HWND is still hidden before reveal makes it visible.
        thread::sleep(Duration::from_millis(16));
        // Only on the hidden -> shown transition. Re-running this on every
        // state event is both pointless and harmful: `recording_stopped` and
        // `processing_started` arrive back-to-back and both land here.
        reveal(&window)?;
        set_on_screen(true);
        #[cfg(windows)]
        {
            // Re-assert z-order once the target app has settled — starting a
            // recording usually coincides with another window activating.
            let hwnd = extract_hwnd(&window)?;
            thread::sleep(Duration::from_millis(16));
            force_topmost_noactivate(hwnd);
        }
        #[cfg(target_os = "macos")]
        start_macos_pointer_watch(&window);
    }
    // The pill can appear under the cursor. WKWebView then never gets a
    // pointerenter, so the cancel control would stay hidden until a click
    // or a mouse move. Tell React where the pointer already is.
    // macOS keeps watching after reveal: CSS :hover still needs a click on
    // a non-key WKWebView, so later movement has to drive `overlay-pointer`.
    #[cfg(not(target_os = "macos"))]
    emit_overlay_pointer(&window, pointer_over_overlay(&window));
    Ok(())
}

fn point_in_rect(x: f64, y: f64, origin_x: f64, origin_y: f64, width: f64, height: f64) -> bool {
    x >= origin_x && y >= origin_y && x < origin_x + width && y < origin_y + height
}

/// Where `point` falls in a window at `origin` of `size`, measured from its
/// top-left corner in CSS pixels, or `None` outside it. AppKit's frame grows
/// upwards, so macOS passes `from_bottom`. Whole pixels keep the macOS
/// watcher from re-sending a point that only moved by a fraction.
fn pointer_at(
    (x, y): (f64, f64),
    (origin_x, origin_y): (f64, f64),
    (width, height): (f64, f64),
    scale: f64,
    from_bottom: bool,
) -> Option<PointerAt> {
    if !point_in_rect(x, y, origin_x, origin_y, width, height) {
        return None;
    }
    let top = if from_bottom {
        origin_y + height - y
    } else {
        y - origin_y
    };
    Some(PointerAt {
        x: ((x - origin_x) / scale).floor(),
        y: (top / scale).floor(),
    })
}

fn emit_overlay_pointer(window: &tauri::WebviewWindow, at: Option<PointerAt>) {
    if at.is_some() && !is_on_screen() {
        return;
    }
    let mut last = crate::mutex_recover::lock(&POINTER_INSIDE);
    if *last == Some(at) {
        return;
    }
    *last = Some(at);
    drop(last);
    let _ = window.emit("overlay-pointer", at);
}

#[cfg(not(target_os = "macos"))]
fn pointer_over_overlay(window: &tauri::WebviewWindow) -> Option<PointerAt> {
    let cursor = window.cursor_position().ok()?;
    let pos = window.outer_position().ok()?;
    let size = window.outer_size().ok()?;
    let scale = window.scale_factor().ok()?;
    pointer_at(
        (cursor.x, cursor.y),
        (f64::from(pos.x), f64::from(pos.y)),
        (f64::from(size.width), f64::from(size.height)),
        scale,
        false,
    )
}

/// Pick the monitor the overlay should appear on.
///
/// The overlay is feedback about a recording that is going to be pasted
/// into a specific window, so it belongs on the display that window is on.
/// On a multi-monitor desk the primary display is often not the one being
/// looked at, and a pill on the wrong screen is feedback nobody sees.
///
/// Falls back to the primary monitor, then to whatever monitor exists.
/// `current_monitor()` is not usable here: it returns `None` for a window
/// that is off-screen, which the overlay is until its first reveal.
fn target_monitor(window: &tauri::WebviewWindow) -> Option<tauri::Monitor> {
    #[cfg(windows)]
    if let Some((x, y)) = crate::windows_util::captured_window_center() {
        if let Ok(Some(monitor)) = window.monitor_from_point(x, y) {
            return Some(monitor);
        }
    }
    if let Ok(Some(monitor)) = window.primary_monitor() {
        return Some(monitor);
    }
    // Headless / unusual display setups.
    window
        .available_monitors()
        .ok()
        .and_then(|v| v.into_iter().next())
}

/// Compute inside the monitor before adding its possibly negative origin.
fn overlay_origin(
    monitor_pos: (i32, i32),
    monitor_size: (u32, u32),
    window_size: (u32, u32),
    edge_offset: i32,
    anchor: &str,
) -> (i32, i32) {
    let available_x = (monitor_size.0 as i64 - window_size.0 as i64).max(0);
    let available_y = (monitor_size.1 as i64 - window_size.1 as i64).max(0);
    let offset = i64::from(edge_offset);
    let x = if anchor.ends_with("left") {
        offset
    } else if anchor.ends_with("right") {
        available_x - offset
    } else {
        available_x / 2
    };
    let y = if anchor.starts_with("top") {
        offset
    } else if anchor.starts_with("bottom") {
        available_y - offset
    } else {
        available_y / 2
    };
    (
        monitor_pos.0 + x.clamp(0, available_x) as i32,
        monitor_pos.1 + y.clamp(0, available_y) as i32,
    )
}

fn refresh_geometry(app: &AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(OVERLAY_LABEL) {
        position_overlay(&window)?;
    }
    Ok(())
}

/// Resize and position the overlay using the configured anchor and logical size.
///
/// Returns without touching the window when it already sits at the computed
/// spot. On Windows that is the normal case for every show after the first,
/// and skipping the redundant `SetWindowPos` is what keeps the composition
/// surface undisturbed. A move now also happens when the user dictates into
/// a window on a different display than last time — which is the point.
fn position_overlay(window: &tauri::WebviewWindow) -> Result<(), String> {
    let monitor = if is_on_screen() {
        window
            .current_monitor()
            .ok()
            .flatten()
            .or_else(|| target_monitor(window))
    } else {
        target_monitor(window)
    };
    let Some(monitor) = monitor else {
        log::warn!("position_overlay: no monitor detected; window stays off-screen");
        return Ok(());
    };
    // Keep clear of the taskbar; it may rise above other topmost windows.
    #[cfg(windows)]
    let (monitor_pos, monitor_size) = (&monitor.work_area().position, &monitor.work_area().size);
    #[cfg(not(windows))]
    let (monitor_pos, monitor_size) = (monitor.position(), monitor.size());
    let prefs = preferences();
    let (streaming, needs_text) = *crate::mutex_recover::lock(&PRESENTATION);
    let state = visible_state();
    let layout = prefs.layout(
        streaming && state.as_deref() == Some("recording"),
        // The late-answer note needs full text width; recipe errors stay in their shell's own size.
        needs_text
            || (state.as_deref() == Some("error") && prefs.shell.is_none())
            || state.as_deref() == Some("late"),
    );
    let (mut width, mut height) = prefs.window_size(layout);
    let scale = monitor.scale_factor();
    let notched = layout == Layout::Notch;
    if notched {
        // The shell hugs the camera notch, so the screen decides its size and
        // the anchor does not apply. Read again on every show: the overlay
        // follows the focused window to another monitor.
        let screen = screen_notch(window, (monitor_pos.x, monitor_pos.y), scale);
        let (size, fit) = notch_window((width, height), ear_width(prefs.size), screen);
        (width, height) = size;
        *crate::mutex_recover::lock(&NOTCH) = fit;
        // Sent before the state that shows the band: asking after
        // "recording-started" could overtake this placement and read the last one.
        let _ = window.emit("overlay-notch", fit);
    }
    #[cfg(target_os = "linux")]
    if crate::linux_input::wayland() {
        use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
        let overlay = window.clone();
        let anchor = if notched { "top-center" } else { prefs.anchor };
        let margin = if notched { 0 } else { prefs.edge_offset as i32 };
        window
            .run_on_main_thread(move || {
                if !gtk_layer_shell::is_supported() {
                    return;
                }
                let Ok(gtk) = overlay.gtk_window() else {
                    return;
                };
                if !gtk.is_layer_window() {
                    gtk.init_layer_shell();
                    gtk.set_layer(Layer::Overlay);
                    gtk.set_keyboard_mode(KeyboardMode::None);
                }
                for (edge, enabled) in [
                    (Edge::Top, anchor.starts_with("top")),
                    (Edge::Bottom, anchor.starts_with("bottom")),
                    (Edge::Left, anchor.ends_with("left")),
                    (Edge::Right, anchor.ends_with("right")),
                ] {
                    gtk.set_anchor(edge, enabled);
                    gtk.set_layer_shell_margin(edge, if enabled { margin } else { 0 });
                }
            })
            .map_err(|e| e.to_string())?;
        return window
            .set_size(tauri::LogicalSize::new(width, height))
            .map_err(|e| e.to_string());
    }
    let win_size = tauri::PhysicalSize::new(
        (width * scale).round() as u32,
        (height * scale).round() as u32,
    );
    let (x, y) = if notched {
        notch_origin(
            (monitor_pos.x, monitor_pos.y),
            (monitor_size.width, monitor_size.height),
            win_size.width,
        )
    } else {
        overlay_origin(
            (monitor_pos.x, monitor_pos.y),
            (monitor_size.width, monitor_size.height),
            (win_size.width, win_size.height),
            (prefs.edge_offset * scale).round() as i32,
            prefs.anchor,
        )
    };
    apply_geometry(window, win_size, PhysicalPosition::new(x, y))
}

/// The camera notch of the screen whose top-left corner is `origin` in
/// physical pixels. Only macOS has one; AppKit is read on the main thread, and
/// a main thread that does not answer in time counts as no notch.
#[cfg(target_os = "macos")]
fn screen_notch(
    window: &tauri::WebviewWindow,
    origin: (i32, i32),
    scale: f64,
) -> Option<crate::overlay_notch::ScreenNotch> {
    let points = (f64::from(origin.0) / scale, f64::from(origin.1) / scale);
    let (tx, rx) = channel();
    window
        .run_on_main_thread(move || {
            let _ = tx.send(crate::overlay_notch::read_screen_notch(points));
        })
        .ok()?;
    rx.recv_timeout(Duration::from_millis(250)).ok().flatten()
}

#[cfg(not(target_os = "macos"))]
fn screen_notch(
    _window: &tauri::WebviewWindow,
    _origin: (i32, i32),
    _scale: f64,
) -> Option<crate::overlay_notch::ScreenNotch> {
    None
}

/// The cut-out the notch shell sits around, or `None` when the screen has
/// none and the scene draws the centre itself.
#[tauri::command]
pub fn overlay_notch() -> Option<NotchFit> {
    *crate::mutex_recover::lock(&NOTCH)
}

trait OverlayGeometry {
    fn size(&self) -> Result<tauri::PhysicalSize<u32>, String>;
    fn position(&self) -> Result<PhysicalPosition<i32>, String>;
    fn resize(&self, size: tauri::PhysicalSize<u32>) -> Result<(), String>;
    fn move_to(&self, position: PhysicalPosition<i32>) -> Result<(), String>;
}

impl OverlayGeometry for tauri::WebviewWindow {
    fn size(&self) -> Result<tauri::PhysicalSize<u32>, String> {
        self.inner_size().map_err(|e| e.to_string())
    }

    fn position(&self) -> Result<PhysicalPosition<i32>, String> {
        self.outer_position().map_err(|e| e.to_string())
    }

    fn resize(&self, size: tauri::PhysicalSize<u32>) -> Result<(), String> {
        self.set_size(tauri::Size::Physical(size))
            .map_err(|e| e.to_string())
    }

    fn move_to(&self, position: PhysicalPosition<i32>) -> Result<(), String> {
        self.set_position(Position::Physical(position))
            .map_err(|e| e.to_string())
    }
}

fn apply_geometry(
    window: &impl OverlayGeometry,
    size: tauri::PhysicalSize<u32>,
    position: PhysicalPosition<i32>,
) -> Result<(), String> {
    let moved = window.position()? != position;
    if moved {
        // Moving across monitors lets Tao apply the new DPI first. Resizing in
        // target physical pixels before that move would scale the size twice.
        window.move_to(position)?;
    }
    let resized = window.size()? != size;
    if moved || resized {
        log::debug!("apply_geometry: window={size:?} -> {position:?}");
    }
    if resized {
        window.resize(size)?;
    }
    // DPI handling and macOS resizing can shift the origin. Always enqueue a
    // final move after a resize: macOS applies content sizes asynchronously.
    if resized || (moved && window.position()? != position) {
        window.move_to(position)?;
    }
    Ok(())
}

/// Serialize presentation changes with show/hide so native operations cannot race.
#[tauri::command]
pub fn set_overlay_presentation(streaming: bool, needs_text: bool) {
    post(OverlayOp::Presentation {
        streaming,
        needs_text,
    });
}

/// Enqueue a hide. Returns as soon as the op is posted — see the
/// worker-thread comment for why this must never do the work inline. This
/// is the command React calls from its own close button, at the same moment
/// the backend's `whisper-cancelled` listener calls it from a tokio thread;
/// doing the work here is what deadlocked the app.
#[command]
pub fn hide(session_id: Option<u64>, entry_id: Option<u64>) {
    post(OverlayOp::Dismiss {
        session_id,
        entry_id,
    });
}

/// Worker-thread body of `OverlayOp::Hide`. A window on screen gets its exit
/// animation first and is concealed by the following `Conceal`; `true` means
/// that exit has started. A window already off screen is concealed at once.
fn begin_leave(app: &AppHandle) -> Result<bool, String> {
    if !is_on_screen() {
        return apply_hide(app).map(|()| false);
    }
    match app.get_webview_window(OVERLAY_LABEL) {
        Some(window) => {
            // A failed emit only costs the animation, never the hide.
            if let Err(e) = window.emit("overlay-leaving", ()) {
                log::warn!("hide: leaving emit failed: {e}");
            }
            Ok(true)
        }
        None => apply_hide(app).map(|()| false),
    }
}

// This queue receives capture events even when the overlay is hidden.
// Only fixed, translated labels may cross the notification boundary.
#[cfg(target_os = "linux")]
fn subscribe_notices(app: &AppHandle) {
    if !crate::linux_input::wayland() || gtk_layer_shell::is_supported() {
        return;
    }
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    for event in [
        "recording-started",
        "recording-stopped",
        "whisper-empty",
        "whisper-cancelled",
        "whisper-failed",
        "paste-failed",
    ] {
        let tx = tx.clone();
        app.listen(event, move |e| {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(e.payload()) else {
                return;
            };
            let Some(id) = value.as_u64().or_else(|| value["session_id"].as_u64()) else {
                return;
            };
            let _ = tx.send((
                id,
                event,
                value["emergency_copy"] == true,
                value["start_failed"] == true,
            ));
        });
    }
    tauri::async_runtime::spawn(async move {
        use zbus::{zvariant::Value, Connection, Proxy};
        let name = "org.freedesktop.Notifications";
        let mut active = None;
        let mut replace = 0u32;
        let mut service = None;
        while let Some((id, event, emergency, start_failed)) = rx.recv().await {
            let recording = event == "recording-started";
            let failed = event == "whisper-failed";
            let warning = emergency || failed || event == "paste-failed";
            let replaces_recording = failed && active == Some(id);
            if replaces_recording {
                active = None;
            }
            let label = if recording {
                active = Some(id);
                crate::ui_text::t("Идёт запись")
            } else if emergency {
                crate::ui_text::t(
                    "Не удалось сохранить диктовку. Текст мог остаться в буфере обмена. Проверьте активное окно и откройте Sotto.",
                )
            } else if event == "paste-failed" {
                crate::ui_text::t("Не удалось подтвердить доставку. Проверьте активное окно и откройте Sotto для восстановления текста.")
            } else if start_failed {
                crate::ui_text::t("Не удалось начать запись. Проверьте микрофон в Sotto.")
            } else if failed {
                crate::ui_text::t("Диктовка прервана. Проверьте микрофон и модель в Sotto.")
            } else if active == Some(id) {
                active = None;
                crate::ui_text::t("Запись завершена")
            } else {
                continue;
            };
            let args = (
                "Sotto",
                if warning && !replaces_recording {
                    0
                } else {
                    replace
                },
                "",
                label,
                "",
                Vec::<String>::new(),
                std::collections::HashMap::from([("transient", Value::from(!warning))]),
                if recording {
                    // A failed stop notification must not leave a permanent indicator.
                    30_000i32
                } else if warning {
                    10000
                } else {
                    2000
                },
            );
            let sent = tokio::time::timeout(Duration::from_secs(3), async {
                if service.is_none() {
                    service = Some(
                        Proxy::new_owned(
                            Connection::session().await?,
                            name,
                            "/org/freedesktop/Notifications",
                            name,
                        )
                        .await?,
                    );
                }
                service
                    .as_ref()
                    .unwrap()
                    .call::<_, _, u32>("Notify", &args)
                    .await
            })
            .await;
            match sent {
                Ok(Ok(n)) => {
                    if !warning || replaces_recording {
                        replace = if recording { n } else { 0 }
                    }
                }
                _ => {
                    service = None;
                    replace = 0;
                }
            }
        }
    });
}

/// Worker-thread body of `OverlayOp::Conceal`.
fn apply_hide(app: &AppHandle) -> Result<(), String> {
    log::debug!("apply_hide()");
    set_last_state(None);
    *crate::mutex_recover::lock(&SESSION_SNAPSHOT) = None;
    *crate::mutex_recover::lock(&PRESENTATION) = (false, false);
    // Issue #24: the cancel path is where the flash is reported. If Windows
    // is substituting a stand-in frame for a stalled UI thread, this probe
    // is what says so — and it says it without delaying the hide.
    #[cfg(windows)]
    crate::windows::overlay_diag::probe_main_thread(app, "hide:enter");
    if let Some(window) = app.get_webview_window(OVERLAY_LABEL) {
        // Wipe the previous-recording UI so the next show cannot flash stale
        // DOM (e.g. "23 символов вставлено") before its new state is ready.
        let _ = window.emit("overlay-reset", ());
        match conceal(&window) {
            Ok(()) => {
                set_on_screen(false);
                #[cfg(target_os = "macos")]
                stop_macos_pointer_watch(&window);
                *crate::mutex_recover::lock(&POINTER_INSIDE) = None;
                log::debug!("hide: window concealed successfully");
            }
            Err(e) => {
                log::warn!("hide: conceal failed: {e}");
                return Err(e);
            }
        }
    } else {
        log::warn!("hide: overlay window not found");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Engine-event subscriptions.
//
// The dispatcher (`engine_events`) emits `whisper-*` and the paste events;
// this module turns them into overlay states:
//
//   `recording-started`       → Show("recording")   (from `dictation::start`)
//   `whisper-started`         → Show("processing")  (InferenceStarted)
//   `whisper-done`            → Show("done"), no auto-hide (paste pending)
//   `paste-done`              → Show("pasted") + auto-hide after 1800ms
//   `whisper-failed`          → Show("error") + auto-hide after 1800ms
//   `whisper-cancelled`       → Hide
//   `whisper-loading`         → Show("loading")
//   `whisper-load-failed`     → return from loading to processing
//
// Auto-hide belongs to the current presentation in the worker. A subsequent
// show/hide replaces that deadline, including a new session with the same state.
//
// `whisper-done` is the one state that does NOT auto-hide on that cadence.
// It used to, which is what made a slow LLM look like a finished cycle:
// the overlay announced a character count and vanished while the text was
// still being cleaned up, and the paste landed seconds later into an empty
// screen. Decoding and inserting are now two separate states.
// ---------------------------------------------------------------------------

const AUTO_HIDE_DELAY_MS: u64 = 1800;

/// Whether the delivery note carries an LLM warning. Mirrors
/// `shortAiProblem` in useOverlaySession.ts.
fn pasted_note_warns(payload: &serde_json::Value) -> bool {
    let ai = &payload["ai_processing"];
    payload["ai_problem"]
        .as_str()
        .is_some_and(|text| !text.is_empty())
        || ai["fallback"].as_bool() == Some(true)
        || matches!(
            ai["skipped_reason"].as_str(),
            Some("missing_provider" | "missing_api_key" | "missing_system_prompt")
        )
}

fn pasted_hold_ms(chosen: u64, warned: bool) -> u64 {
    if warned {
        chosen.max(AUTO_HIDE_DELAY_MS)
    } else {
        chosen
    }
}

/// How long the overlay may sit in "распознано" before we assume the rest
/// of the pipeline died and hide it anyway.
///
/// Not a deadline for the LLM — that has its own timeout, which grows with
/// the length of the text — but a floor under the worst legitimate case:
/// the longest LLM attempt plus room for formatting and the paste, so a
/// genuinely slow model is never cut off mid-flight. What it actually
/// guards against is a paste path that never reports back at all, which
/// would otherwise leave the overlay on screen until the app restarts.
const STUCK_OVERLAY_TIMEOUT_MS: u64 = (crate::ai::step::MAX_ATTEMPT_SECS + 30) * 1000;

/// How long the late-answer note stays: it carries two buttons, and the
/// user has to notice it in the middle of other work first.
const LATE_ANSWER_NOTE_MS: u64 = 8_000;

/// Subscribe the overlay to engine lifecycle events. Call once from
/// `lib.rs::setup()` after the engine dispatcher task is spawned. The
/// listeners live for the lifetime of the `AppHandle` (i.e. the app
/// process) — there is no unlisten because the listener IDs are tied to
/// the managed state and don't need explicit cleanup.
///
/// The listeners only enqueue: the actual window work happens on the
/// overlay worker thread. They run on tokio workers, so doing it inline is
/// what used to deadlock against React's own `invoke("hide")` on the main
/// thread.
pub fn subscribe_engine_events(app: &AppHandle) {
    #[cfg(target_os = "linux")]
    subscribe_notices(app);
    for (event, phase) in [
        ("recording-started", "recording"),
        ("recording-stopped", "processing"),
        ("whisper-started", "processing"),
        ("whisper-done", "done"),
        ("paste-done", "pasted"),
        ("paste-failed", "error"),
        ("whisper-failed", "error"),
        ("llm-late-answer", "late"),
        ("whisper-empty", "end"),
        ("whisper-cancelled", "end"),
        ("whisper-loading", "loading"),
        ("whisper-ready", "ready"),
        ("whisper-load-failed", "ready"),
    ] {
        app.listen(event, move |e| {
            let Ok(mut data) = serde_json::from_str::<serde_json::Value>(e.payload()) else {
                return;
            };
            // Do not queue transcripts or other unneeded event fields.
            if let Some(fields) = data.as_object_mut() {
                fields.retain(|key, _| {
                    matches!(
                        key.as_str(),
                        "session_id"
                            | "entry_id"
                            | "message"
                            | "length"
                            | "destination"
                            | "ai_processing"
                    )
                });
            }
            post(OverlayOp::Session(phase, data));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_webview_receives_only_the_current_session_timing_and_delivery() {
        use serde_json::json;
        let mut current = Some(json!({
            "state":"processing", "session_id":7, "started_at":10, "stopped_at":20
        }));
        let done = OverlayOp::Session("done", json!({"session_id":7, "text":"private"}));
        assert!(matches!(
            resolve_session_op(done, &mut current),
            Some(OverlayOp::ShowFor(state, delay))
                if state == "done" && delay == Duration::from_millis(STUCK_OVERLAY_TIMEOUT_MS)
        ));
        let decoded = current.as_ref().unwrap()["decoded_at"].as_u64().unwrap();
        let delivery = OverlayOp::Session(
            "pasted",
            json!({
                "session_id":7, "length":42, "destination":"clipboard",
                "ai_processing":{"fallback":true}, "text":"private"
            }),
        );
        assert!(matches!(
            resolve_session_op(delivery, &mut current),
            Some(OverlayOp::ShowFor(state, delay))
                if state == "pasted" && delay >= Duration::from_millis(AUTO_HIDE_DELAY_MS)
        ));
        let delivered = json!({
            "state":"pasted", "session_id":7, "length":42, "destination":"clipboard",
            "ai_processing":{"fallback":true}, "started_at":10, "stopped_at":20, "decoded_at":decoded
        });
        assert_eq!(current.as_ref(), Some(&delivered));
        let stale = OverlayOp::Session("error", json!({"session_id":6,"message":"old"}));
        assert!(resolve_session_op(stale, &mut current).is_none());
        assert_eq!(current.as_ref(), Some(&delivered));

        let error = OverlayOp::Session("error", json!({"session_id":8,"message":"new"}));
        assert!(matches!(
            resolve_session_op(error, &mut current),
            Some(OverlayOp::ShowFor(state, delay))
                if state == "error" && delay == Duration::from_millis(AUTO_HIDE_DELAY_MS)
        ));
        assert_eq!(
            current,
            Some(json!({"state":"error","session_id":8,"message":"new"}))
        );
    }

    #[test]
    fn late_answer_has_its_own_deadline_and_cannot_replace_a_recording() {
        use serde_json::json;
        let note = || OverlayOp::Session("late", json!({"entry_id":9}));
        let recording = json!({"state":"recording","session_id":5});
        let mut current = Some(recording.clone());
        assert!(resolve_session_op(note(), &mut current).is_none());
        assert_eq!(current, Some(recording));
        current = None;
        assert!(matches!(
            resolve_session_op(note(), &mut current),
            Some(OverlayOp::ShowFor(state, delay))
                if state == "late" && delay == Duration::from_millis(LATE_ANSWER_NOTE_MS)
        ));
        assert_eq!(current.as_ref().unwrap()["entry_id"], 9);
    }

    #[test]
    fn old_hide_cannot_erase_the_next_session_or_cancel_its_timer() {
        use serde_json::json;
        let mut current = None;
        let mut timer = AutoHide::default();
        let now = Instant::now();
        let (tx, rx) = std::sync::mpsc::channel();
        for (phase, id) in [("recording", 1), ("end", 1), ("recording", 2)] {
            tx.send(OverlayOp::Session(phase, json!(id))).unwrap();
        }
        for _ in 0..3 {
            let op = resolve_session_op(timer.receive(&rx).unwrap(), &mut current).unwrap();
            timer.observe(&op, now);
            if matches!(op, OverlayOp::Hide) {
                timer.leave(now);
            }
        }
        assert!(timer.conceal.is_none());
        assert_eq!(current.as_ref().unwrap()["session_id"], 2);
        for stale in [
            OverlayOp::Dismiss {
                session_id: None,
                entry_id: Some(10),
            },
            OverlayOp::Dismiss {
                session_id: Some(1),
                entry_id: None,
            },
            OverlayOp::Session("end", json!(1)),
        ] {
            assert!(resolve_session_op(stale, &mut current).is_none());
        }
        assert!(matches!(
            resolve_session_op(OverlayOp::Session("end", json!(2)), &mut current),
            Some(OverlayOp::Hide)
        ));
        assert!(current.is_none());
    }

    #[test]
    fn only_the_displayed_history_entry_can_dismiss_its_note() {
        let mut snapshot = Some(serde_json::json!({"state":"late","entry_id":7}));
        for (entry_id, accepted) in [(None, false), (Some(6), false), (Some(7), true)] {
            let op = OverlayOp::Dismiss {
                session_id: None,
                entry_id,
            };
            assert_eq!(resolve_session_op(op, &mut snapshot).is_some(), accepted);
        }
    }

    #[test]
    fn terminal_deadlines_belong_to_the_latest_presentation() {
        for terminal in ["done", "pasted", "error"] {
            let start = Instant::now();
            let delay = Duration::from_secs(2);
            let mut timer = AutoHide::default();
            timer.observe(&OverlayOp::ShowFor(terminal.into(), delay), start);
            timer.observe(&OverlayOp::Show("recording".into()), start + delay / 4);
            assert!(timer.deadline.is_none(), "recording cancels the old timer");
            timer.observe(&OverlayOp::Show("processing".into()), start + delay / 2);
            timer.observe(&OverlayOp::ShowFor(terminal.into(), delay), start + delay);
            assert_eq!(timer.deadline, Some(start + delay * 2));
            timer.observe(&OverlayOp::Hide, start + delay);
            assert!(timer.deadline.is_none());
        }
    }

    #[test]
    fn queued_new_presentation_wins_over_an_expired_deadline() {
        let (tx, rx) = channel();
        let mut timer = AutoHide {
            deadline: Some(Instant::now()),
            ..AutoHide::default()
        };
        tx.send(OverlayOp::ShowFor("error".into(), Duration::from_secs(2)))
            .unwrap();
        let next = timer.receive(&rx).unwrap();
        assert!(matches!(next, OverlayOp::ShowFor(_, _)));
        timer.observe(&next, Instant::now());
        assert!(timer.deadline.unwrap() > Instant::now());
        timer.deadline = Some(Instant::now());
        assert!(matches!(timer.receive(&rx), Some(OverlayOp::Hide)));
    }

    #[test]
    fn a_warning_keeps_the_inserted_note_long_enough_to_read() {
        use serde_json::json;
        assert_eq!(pasted_hold_ms(1000, false), 1000);
        assert_eq!(pasted_hold_ms(3500, true), 3500);
        let warned = pasted_note_warns(&json!({"ai_processing":{"fallback":true}}));
        assert_eq!(pasted_hold_ms(1000, warned), AUTO_HIDE_DELAY_MS);
        assert!(pasted_note_warns(&json!({"ai_problem":"LLM is down"})));
        assert!(pasted_note_warns(
            &json!({"ai_processing":{"skipped_reason":"missing_api_key"}})
        ));
        assert!(pasted_note_warns(
            &json!({"ai_processing":{"skipped_reason":"missing_system_prompt"}})
        ));
        assert!(!pasted_note_warns(
            &json!({"length":23,"ai_processing":{"fallback":false}})
        ));
    }

    #[test]
    fn a_hide_leaves_first_and_a_new_show_keeps_the_window() {
        let (tx, rx) = channel();
        let start = Instant::now();
        let mut timer = AutoHide::default();
        timer.observe(&OverlayOp::Hide, start);
        timer.leave(start);
        assert_eq!(timer.conceal, Some(start + LEAVE_DURATION));
        // A repeated hide during the exit does not push the conceal back.
        timer.leave(start + LEAVE_DURATION / 2);
        assert_eq!(timer.conceal, Some(start + LEAVE_DURATION));
        timer.observe(&OverlayOp::Show("recording".into()), start);
        assert!(
            timer.conceal.is_none(),
            "a new dictation cancels the conceal"
        );

        timer.leave(start);
        timer.conceal = Some(Instant::now());
        assert!(matches!(timer.receive(&rx), Some(OverlayOp::Conceal)));
        timer.observe(&OverlayOp::Conceal, Instant::now());
        assert!(timer.conceal.is_none());
        drop(tx);
    }

    struct SimulatedGeometry {
        size: tauri::PhysicalSize<u32>,
        position: PhysicalPosition<i32>,
        scale: f64,
        writes: usize,
    }

    struct SimulatedWindow {
        geometry: std::cell::RefCell<SimulatedGeometry>,
        target_scale: f64,
    }

    impl OverlayGeometry for SimulatedWindow {
        fn size(&self) -> Result<tauri::PhysicalSize<u32>, String> {
            Ok(self.geometry.borrow().size)
        }

        fn position(&self) -> Result<PhysicalPosition<i32>, String> {
            Ok(self.geometry.borrow().position)
        }

        fn resize(&self, size: tauri::PhysicalSize<u32>) -> Result<(), String> {
            let mut geometry = self.geometry.borrow_mut();
            // A native resize may preserve the bottom edge rather than the top.
            geometry.position.y += geometry.size.height as i32 - size.height as i32;
            geometry.size = size;
            geometry.writes += 1;
            Ok(())
        }

        fn move_to(&self, position: PhysicalPosition<i32>) -> Result<(), String> {
            let mut geometry = self.geometry.borrow_mut();
            geometry.position = position;
            if geometry.scale != self.target_scale {
                // Tao's WM_DPICHANGED preserves the window's logical size.
                geometry.size = geometry
                    .size
                    .to_logical::<f64>(geometry.scale)
                    .to_physical(self.target_scale);
                geometry.scale = self.target_scale;
                geometry.position.y += 17;
            }
            geometry.writes += 1;
            Ok(())
        }
    }

    #[test]
    fn a_move_without_a_resize_only_sets_the_origin_once() {
        let size = tauri::PhysicalSize::new(308, 64);
        let window = SimulatedWindow {
            geometry: std::cell::RefCell::new(SimulatedGeometry {
                size,
                position: PhysicalPosition::new(0, 0),
                scale: 1.0,
                writes: 0,
            }),
            target_scale: 1.0,
        };
        let position = PhysicalPosition::new(400, 800);
        apply_geometry(&window, size, position).unwrap();
        assert_eq!(window.position().unwrap(), position);
        assert_eq!(window.geometry.borrow().writes, 1);
    }

    #[test]
    fn geometry_survives_dpi_changes_and_native_origin_adjustments() {
        for (old_scale, target_scale) in [(1.0, 2.0), (2.0, 1.0), (1.25, 1.5)] {
            for (width, height) in [(72.0, 72.0), (308.0, 64.0), (600.0, 150.0)] {
                let window = SimulatedWindow {
                    geometry: std::cell::RefCell::new(SimulatedGeometry {
                        size: tauri::LogicalSize::new(72.0, 72.0).to_physical(old_scale),
                        position: PhysicalPosition::new(-1000, 50),
                        scale: old_scale,
                        writes: 0,
                    }),
                    target_scale,
                };
                let size = tauri::LogicalSize::new(width, height).to_physical(target_scale);
                let position = PhysicalPosition::new(400, 800);
                apply_geometry(&window, size, position).unwrap();
                assert_eq!(window.size().unwrap(), size);
                assert_eq!(window.position().unwrap(), position);
                let writes = window.geometry.borrow().writes;
                apply_geometry(&window, size, position).unwrap();
                assert_eq!(
                    window.geometry.borrow().writes,
                    writes,
                    "stable geometry must not touch the native window"
                );
            }
        }
    }

    /// Overlay 308×64 — the size from tauri.conf.json.
    const OVERLAY: (u32, u32) = (308, 64);
    const BOTTOM_OFFSET: i32 = 96;
    const FHD: (u32, u32) = (1920, 1080);

    #[test]
    fn the_overlay_is_centred_horizontally() {
        let (x, _y) = overlay_origin((0, 0), FHD, OVERLAY, BOTTOM_OFFSET, "bottom-center");
        assert_eq!(x, (1920 - 308) / 2);
    }

    #[test]
    fn the_overlay_sits_above_the_bottom_edge() {
        let (_x, y) = overlay_origin((0, 0), FHD, OVERLAY, BOTTOM_OFFSET, "bottom-center");
        assert_eq!(y, 1080 - 64 - BOTTOM_OFFSET);
        assert!(y + 64 < 1080, "оверлей должен не доходить до нижней кромки");
    }

    /// A monitor to the left of the primary one has a negative origin. Clamping
    /// the absolute coordinate here would drag the overlay onto the primary
    /// screen — that is, onto the wrong monitor for the person dictating.
    #[test]
    fn a_monitor_left_of_the_primary_keeps_the_overlay() {
        let (x, y) = overlay_origin((-1920, 0), FHD, OVERLAY, BOTTOM_OFFSET, "bottom-center");
        assert_eq!(x, -1920 + (1920 - 308) / 2);
        assert!(x < 0, "оверлей уехал на основной монитор");
        assert_eq!(y, 1080 - 64 - BOTTOM_OFFSET);
    }

    #[test]
    fn a_monitor_below_the_primary_keeps_the_overlay() {
        let (_x, y) = overlay_origin((0, 1080), FHD, OVERLAY, BOTTOM_OFFSET, "bottom-center");
        assert_eq!(y, 1080 + 1080 - 64 - BOTTOM_OFFSET);
    }

    /// Window wider than the monitor: snap to the left edge, do not go past it.
    #[test]
    fn a_window_wider_than_the_monitor_pins_to_the_left_edge() {
        let (x, _y) = overlay_origin(
            (100, 0),
            (200, 1080),
            OVERLAY,
            BOTTOM_OFFSET,
            "bottom-center",
        );
        assert_eq!(x, 100, "moved left of the monitor");
    }

    /// Monitor shorter than the window plus its offset: snap to the top edge.
    #[test]
    fn a_monitor_shorter_than_the_window_pins_to_the_top_edge() {
        let (_x, y) = overlay_origin(
            (0, 50),
            (1920, 100),
            OVERLAY,
            BOTTOM_OFFSET,
            "bottom-center",
        );
        assert_eq!(y, 50, "moved above the monitor");
    }

    /// Scaling must not break centring: the coordinates are physical, and on 4K
    /// the overlay is still required to sit in the middle.
    #[test]
    fn centring_holds_on_a_larger_monitor() {
        let (x, _y) = overlay_origin(
            (0, 0),
            (3840, 2160),
            OVERLAY,
            BOTTOM_OFFSET,
            "bottom-center",
        );
        assert_eq!(x, (3840 - 308) / 2);
    }
    #[test]
    fn all_anchors_stay_inside_a_negative_origin_monitor() {
        let cases = [
            ("top-left", (96, 96)),
            ("top-center", (846, 96)),
            ("top-right", (1596, 96)),
            ("center-left", (96, 548)),
            ("center", (846, 548)),
            ("center-right", (1596, 548)),
            ("bottom-left", (96, 1000)),
            ("bottom-center", (846, 1000)),
            ("bottom-right", (1596, 1000)),
        ];
        for (anchor, (x, y)) in cases {
            assert_eq!(
                overlay_origin((-2000, -1200), (2000, 1160), OVERLAY, 96, anchor),
                (x - 2000, y - 1200)
            );
        }
    }

    #[test]
    fn offsets_clamp_locally_and_scale_with_the_monitor() {
        for scale in [1.0, 1.25, 2.0] {
            let window = ((308.0 * scale) as u32, (64.0 * scale) as u32);
            let offset = (96.0 * scale) as i32;
            let (x, y) = overlay_origin((-1920, 0), FHD, window, offset, "bottom-left");
            assert_eq!(x, -1920 + offset);
            assert_eq!(y, 1080 - window.1 as i32 - offset);
        }
        assert_eq!(
            overlay_origin((-100, 50), (200, 100), OVERLAY, 512, "bottom-right"),
            (-100, 50)
        );
        assert_eq!(
            overlay_origin((0, 0), FHD, OVERLAY, 9999, "top-left"),
            (1612, 1016)
        );
    }

    #[test]
    fn the_pointer_is_measured_from_the_window_top_left_in_css_pixels() {
        // Windows: physical pixels at 150 %, y grows downwards.
        let at = pointer_at((460.0, 330.0), (400.0, 300.0), (600.0, 225.0), 1.5, false);
        assert_eq!(at, Some(PointerAt { x: 40.0, y: 20.0 }));
        // macOS: points, the frame's origin is its bottom-left corner.
        let at = pointer_at((110.0, 140.0), (100.0, 100.0), (400.0, 150.0), 1.0, true);
        assert_eq!(at, Some(PointerAt { x: 10.0, y: 110.0 }));
        assert_eq!(
            pointer_at((99.0, 140.0), (100.0, 100.0), (400.0, 150.0), 1.0, true),
            None
        );
    }

    #[test]
    fn point_in_rect_is_half_open_on_the_far_edges() {
        assert!(point_in_rect(10.0, 20.0, 10.0, 20.0, 100.0, 50.0));
        assert!(point_in_rect(109.9, 69.9, 10.0, 20.0, 100.0, 50.0));
        assert!(!point_in_rect(110.0, 20.0, 10.0, 20.0, 100.0, 50.0));
        assert!(!point_in_rect(10.0, 70.0, 10.0, 20.0, 100.0, 50.0));
        assert!(!point_in_rect(9.9, 20.0, 10.0, 20.0, 100.0, 50.0));
    }
}
