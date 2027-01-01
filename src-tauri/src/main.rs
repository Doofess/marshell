// No console window behind the app in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod attention;
mod browser;
mod capture;
mod diagnostics;
mod export;
mod file_picker;
mod folder_picker;
#[cfg(windows)]
mod fonts;
mod link;
mod notify;
mod toast;
mod tray;
mod window_bg;
mod window_strip;
mod window_theme;

use stackade_core::server::CoreConfig;
use stackade_core::supervisor::{CoreEvent, Supervisor};
use stackade_protocol::api::Endpoint;
#[cfg_attr(not(target_os = "linux"), allow(unused_imports))]
use stackade_protocol::brand;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tauri::{Emitter, Listener, Manager};

/// Keeps the core running for the app's lifetime (restarting it if it fails); shut down on exit.
struct CoreHandle(Arc<Supervisor>);

#[tauri::command]
fn core_endpoint(core: tauri::State<'_, CoreHandle>) -> Result<Endpoint, String> {
    core.0.endpoint().ok_or_else(|| "the core is not running".to_string())
}

const CORE_DOWN: &str = "StackADE's core isn't running.";

/// The window's trusted path to administrator sessions (decision 8). The token API refuses their input, resize and approval
/// answers, so the window sends them here, to the in-process core. The error is the core's own sentence.
/// The pipe write can wait on the helper, so it runs off the main thread, which also draws the window.
#[tauri::command]
async fn elevated_input(core: tauri::State<'_, CoreHandle>, tab_id: String, text: String) -> Result<(), String> {
    let trusted = core.0.trusted().ok_or_else(|| CORE_DOWN.to_string())?;
    tauri::async_runtime::spawn_blocking(move || trusted.input(&tab_id, text.into_bytes()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn elevated_resize(
    core: tauri::State<'_, CoreHandle>,
    tab_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let trusted = core.0.trusted().ok_or_else(|| CORE_DOWN.to_string())?;
    tauri::async_runtime::spawn_blocking(move || trusted.resize(&tab_id, cols, rows))
        .await
        .map_err(|e| e.to_string())?
}

/// Starting a session as administrator is the window's alone too (decision 10): the token API refuses it.
#[tauri::command]
async fn elevated_create(
    core: tauri::State<'_, CoreHandle>,
    req: stackade_protocol::api::CreateSessionRequest,
) -> Result<stackade_protocol::api::CreateSessionResponse, String> {
    core.0.trusted().ok_or_else(|| CORE_DOWN.to_string())?.create(req).await
}

#[tauri::command]
async fn elevated_restart(
    core: tauri::State<'_, CoreHandle>,
    tab_id: String,
    req: stackade_protocol::api::RestartRequest,
) -> Result<stackade_protocol::api::CreateSessionResponse, String> {
    elevated_restart_with(&core.0, &tab_id, req).await
}

/// The row menu's Restart, which names the mode it restarts in. The core refuses one with no mode.
async fn elevated_restart_with(
    core: &Supervisor,
    tab_id: &str,
    req: stackade_protocol::api::RestartRequest,
) -> Result<stackade_protocol::api::CreateSessionResponse, String> {
    core.trusted()
        .ok_or_else(|| CORE_DOWN.to_string())?
        .restart(tab_id, req)
        .await
}

#[tauri::command]
async fn elevated_resume(
    core: tauri::State<'_, CoreHandle>,
    tab_id: String,
    cols: u16,
    rows: u16,
    // What the Resume bar showed; the click refuses when the plan changed since (#410's ruling 17), and without it
    // (ruling 37). An `Option`, so that a call without it gets the core's sentence, not Tauri's missing-argument error.
    shown: Option<stackade_protocol::api::ResumePlan>,
    // The background the terminal draws now, as `RestartRequest` has it. Without one the core uses the tab's last.
    terminal_background: Option<String>,
) -> Result<stackade_protocol::api::CreateSessionResponse, String> {
    elevated_resume_with(&core.0, &tab_id, cols, rows, shown, terminal_background).await
}

async fn elevated_resume_with(
    core: &Supervisor,
    tab_id: &str,
    cols: u16,
    rows: u16,
    shown: Option<stackade_protocol::api::ResumePlan>,
    terminal_background: Option<String>,
) -> Result<stackade_protocol::api::CreateSessionResponse, String> {
    core.trusted()
        .ok_or_else(|| CORE_DOWN.to_string())?
        .resume(tab_id, cols, rows, shown, terminal_background)
        .await
}

/// "Check again" on an administrator tab's Resume bar (the owner's ruling 46 on #410, ruling 50 on #443): the token's
/// route refuses an administrator tab, so the window asks here. It answers the fresh plan, or the core's own sentence.
#[tauri::command]
async fn elevated_recheck(
    core: tauri::State<'_, CoreHandle>,
    tab_id: String,
) -> Result<stackade_protocol::api::ResumePlan, String> {
    recheck_with(&core.0, &tab_id).await
}

async fn recheck_with(core: &Supervisor, tab_id: &str) -> Result<stackade_protocol::api::ResumePlan, String> {
    core.trusted()
        .ok_or_else(|| CORE_DOWN.to_string())?
        .recheck(tab_id)
        .await
}

#[tauri::command]
async fn elevated_reopen(
    core: tauri::State<'_, CoreHandle>,
    tab_id: Option<String>,
    // The background the terminal draws now, as `ReopenRequest` has it. Without one the core uses the tab's last.
    terminal_background: Option<String>,
) -> Result<stackade_protocol::api::CreateSessionResponse, String> {
    core.0
        .trusted()
        .ok_or_else(|| CORE_DOWN.to_string())?
        .reopen(tab_id, terminal_background)
        .await
}

#[tauri::command]
async fn elevated_decide(
    core: tauri::State<'_, CoreHandle>,
    rid: String,
    decision: stackade_protocol::hook::PermissionDecision,
) -> Result<(), String> {
    let trusted = core.0.trusted().ok_or_else(|| CORE_DOWN.to_string())?;
    trusted.decide(&rid, decision).await.map_err(|(_status, text)| text)
}

/// Tells the window when the core restarted (its sessions ended) or gave up.
fn emit_core_event(app: &tauri::AppHandle, event: CoreEvent) {
    let name = match event {
        CoreEvent::Restarted { .. } => "core-restarted",
        CoreEvent::Failed => "core-failed",
        CoreEvent::Notify(request) => return notify::deliver(app, request),
        CoreEvent::Focus { tab_id } => return link::open(app, Some(link::Link::Focus(tab_id))),
    };
    let sent = app.emit(name, event);
    if let Err(e) = sent {
        eprintln!("could not tell the window about the core: {e}");
    }
}

fn allowed_origins() -> Vec<String> {
    let mut origins = vec![
        "tauri://localhost".to_string(),
        "http://tauri.localhost".to_string(),
        "https://tauri.localhost".to_string(),
    ];
    if cfg!(debug_assertions) {
        origins.push("http://localhost:1420".to_string());
    }
    origins
}

/// Spike S1 tries WebKitGTK workarounds one at a time through the `brand::env_var("LINUX_GFX")` env var.
/// Never overrides a value the user already set.
fn linux_webview_workarounds() {
    #[cfg(target_os = "linux")]
    {
        let mode = std::env::var(brand::env_var("LINUX_GFX")).unwrap_or_default();
        let vars: &[&str] = match mode.as_str() {
            "no-dmabuf" => &["WEBKIT_DISABLE_DMABUF_RENDERER"],
            "no-compositing" => &["WEBKIT_DISABLE_COMPOSITING_MODE"],
            "both" => &["WEBKIT_DISABLE_DMABUF_RENDERER", "WEBKIT_DISABLE_COMPOSITING_MODE"],
            _ => &[],
        };
        for v in vars {
            if std::env::var_os(v).is_none() {
                // SAFETY: runs first thing in main, before any other thread exists.
                unsafe { std::env::set_var(v, "1") };
            }
        }
    }
}

/// WebView2 runs its own shortcuts (Ctrl+Shift+I devtools, F5 and Ctrl+R reload, Ctrl+F find, Ctrl+P print)
/// before the page sees the key, so they would shadow app shortcuts. Off in debug builds too: the shortcut
/// must behave the same while developing. WebKit on mac and Linux has none of these, so they need nothing yet.
/// Runs at setup, before any browser page exists, so the window still has its one webview to look up.
fn disable_browser_shortcuts(window: &tauri::WebviewWindow) {
    #[cfg(windows)]
    {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings3;
        use windows_core::Interface;
        let result = window.with_webview(|webview| {
            // SAFETY: COM calls on the live controller, made on the webview's own thread by with_webview.
            let off = unsafe {
                webview
                    .controller()
                    .CoreWebView2()
                    .and_then(|core| core.Settings())
                    .and_then(|settings| settings.cast::<ICoreWebView2Settings3>())
                    .and_then(|settings| settings.SetAreBrowserAcceleratorKeysEnabled(false))
            };
            if let Err(e) = off {
                eprintln!("StackADE: the browser's own shortcuts stay on: {e}");
            }
        });
        if let Err(e) = result {
            eprintln!("StackADE: the browser's own shortcuts stay on: {e}");
        }
    }
    #[cfg(not(windows))]
    let _ = window;
}

/// The app's window. Once a browser page exists the window holds two webviews, and Tauri's
/// `get_webview_window("main")` then finds none: everything that acts on the window asks for it here.
pub fn main_window(app: &tauri::AppHandle) -> Option<tauri::Window> {
    app.get_window("main")
}

/// The core's probe of whether the app's window is the one in front, so a focused report the shell's blur overtook
/// can't count a turn as seen. The handle is read once, on the main thread at setup: the core asks from its own
/// threads, and a read through Tauri there would wait on the event loop. Windows only, as `browser::still_in_front`
/// is: elsewhere the webview's report decides alone.
fn in_front_probe(app: &tauri::AppHandle) -> Option<stackade_core::server::InFront> {
    #[cfg(windows)]
    {
        let Some(hwnd) = main_window(app).and_then(|w| w.hwnd().ok()) else {
            eprintln!("StackADE: no window handle, a report the window's blur overtook may count a turn as seen");
            return None;
        };
        let hwnd = hwnd.0 as usize;
        Some(Arc::new(move || {
            // SAFETY: takes no argument and returns a handle that is only compared, never used.
            let front = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
            front as usize == hwnd
        }))
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        None
    }
}

/// What the close button does.
enum CloseAction {
    Quit,
    Hide,
    Ask,
}

/// Without a tray nothing could bring a hidden window back, so the close button quits whatever was saved.
/// With one it follows the saved choice, and asks the person once when there is none.
fn close_action(tray_ready: bool, close_to_tray: Option<bool>) -> CloseAction {
    match close_to_tray {
        None if tray_ready => CloseAction::Ask,
        choice => close_once_action(tray_ready, choice.unwrap_or(false)),
    }
}

/// Carries out a choice without saving it, with the same no-tray safeguard as a normal close.
fn close_once_action(tray_ready: bool, keep_in_tray: bool) -> CloseAction {
    if tray_ready && keep_in_tray {
        CloseAction::Hide
    } else {
        CloseAction::Quit
    }
}

fn hide_to_tray(window: &tauri::Window) {
    if let Some(core) = window.app_handle().try_state::<CoreHandle>() {
        core.0.set_window_hidden(true);
    }
    let _ = window.hide();
}

/// The dialog's fallback when saving failed or the core is unavailable. Never changes the saved choice.
#[tauri::command]
fn close_once(app: tauri::AppHandle, keep_in_tray: bool) {
    match close_once_action(tray::tray_ready(&app), keep_in_tray) {
        CloseAction::Hide => {
            if let Some(window) = main_window(&app) {
                hide_to_tray(&window);
            }
        }
        CloseAction::Quit | CloseAction::Ask => quit(&app),
    }
}

/// What a quit does first.
enum QuitStep {
    /// This many pushes run: the window asks whether to stop them and quit.
    Ask(u32),
    Go,
}

/// A running push is only ended on purpose: the person is asked first.
fn quit_step(pushes_running: u32) -> QuitStep {
    if pushes_running > 0 {
        QuitStep::Ask(pushes_running)
    } else {
        QuitStep::Go
    }
}

/// The quit that is going on (#777). While one is, the window stays gone and nothing is told.
#[derive(Default)]
struct Quit(AtomicBool);

impl Quit {
    /// The first ask starts the quit, and runs `hide`; a later one starts nothing. The quit counts as going on before
    /// `hide` runs: the window's blur would otherwise send a reminder that waited while the window was in focus.
    fn start(&self, hide: impl FnOnce()) -> bool {
        let first = !self.0.swap(true, Ordering::SeqCst);
        if first {
            hide();
        }
        first
    }

    /// It could not go on: the next ask starts over, and `show` brings the window back.
    fn fail(&self, show: impl FnOnce()) {
        self.0.store(false, Ordering::SeqCst);
        show();
    }

    fn going(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// How long a quit waits for the page's unsaved edits.
const PAGE_SAVE_WAIT: Duration = Duration::from_secs(5);

/// What a quit does once the page has handed over its unsaved edits.
type Then = Box<dyn FnOnce() + Send>;

/// A quit's wait for the page's unsaved edits (#782). Each quit has its own, so an old limit can't end a later wait.
#[derive(Clone, Default)]
struct PageSave(Arc<Mutex<Option<Then>>>);

impl PageSave {
    /// Asks the page through `tell`, and runs `then` at its answer or after `limit`, whichever comes first. A page that
    /// can't be told can't answer, so `then` runs at once. The calling thread never waits: the page's requests and the
    /// window need the main thread.
    fn ask(&self, tell: impl FnOnce() -> Result<(), String>, limit: Duration, then: impl FnOnce() + Send + 'static) {
        // In place before the page is told, so an answer that comes at once finds it.
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(then));
        if let Err(e) = tell() {
            eprintln!("StackADE: could not ask the window for its unsaved edits: {e}");
            return self.answered();
        }
        let late = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(limit);
            if let Some(then) = late.take() {
                let secs = limit.as_secs();
                eprintln!("StackADE: the window's unsaved edits did not come in {secs} s; quitting without the rest");
                then();
            }
        });
    }

    fn answered(&self) {
        if let Some(then) = self.take() {
            then();
        }
    }

    /// What comes next, for the first that asks for it alone.
    fn take(&self) -> Option<Then> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// Whether a quit is going on. `tray::show_main` then leaves the window gone, so a second start, a link or a click on
/// the tray or a notification can't bring back a window that is about to end.
pub fn quitting(app: &tauri::AppHandle) -> bool {
    app.try_state::<Quit>().is_some_and(|quit| quit.going())
}

/// The quit could not go on: the window comes back, as the app stays.
pub fn quit_failed(app: &tauri::AppHandle) {
    if let Some(quit) = app.try_state::<Quit>() {
        quit.fail(|| tray::show_main(app));
    }
}

/// Takes the window off the screen for a quit. Unlike `hide_to_tray`, the core isn't told it is hidden: that is for a
/// window that stays.
fn hide_for_quit(app: &tauri::AppHandle) {
    let Some(window) = main_window(app) else { return };
    // tao hears of a minimise only from its own call and the window menu's command. After one made another way, hiding
    // would drop the minimised style, and the off-screen place would be saved as the window's own for the next start.
    // Minimising a minimised window only tells tao.
    if window.is_minimized().unwrap_or(false) {
        let _ = window.minimize();
    }
    let _ = window.hide();
}

/// Every quit the person asks for comes through here: the tray's Quit, the close button when it quits, and the close
/// dialog's fallback. While a push runs the window is shown and asks (`quit-ask`, as `close-choice` is sent); its Quit
/// stops the pushes and then comes back here with none running. When the window can't be found or can't be told, this
/// quits as it always did: a quit never becomes impossible.
pub fn quit(app: &tauri::AppHandle) {
    let running = app.try_state::<CoreHandle>().map_or(0, |core| core.0.pushes_running());
    if let QuitStep::Ask(count) = quit_step(running)
        && main_window(app).is_some()
    {
        tray::show_main(app);
        match app.emit("quit-ask", count) {
            Ok(()) => return,
            Err(e) => eprintln!("StackADE: could not ask the window about quitting: {e}"),
        }
    }
    quit_now(app);
}

/// Ends StackADE. The window goes first (#777). The page is then asked for its unsaved edits, and the quit goes on at
/// its answer or after `PAGE_SAVE_WAIT` (#782). A second ask to quit while this one goes on does nothing.
fn quit_now(app: &tauri::AppHandle) {
    if !app.state::<Quit>().start(|| hide_for_quit(app)) {
        // A second run would clear the cookies and close the pages again.
        return;
    }
    let page = PageSave::default();
    let answer = page.clone();
    let handle = app.clone();
    page.ask(
        || {
            app.get_webview("main").ok_or("no main window")?;
            // Listening before sending, so a quick answer isn't missed. A browser page can't send it: the capability
            // names the app's own webview alone.
            app.once("quit-saved", move |_| answer.answered());
            app.emit_to("main", "quit-save", ()).map_err(|e| e.to_string())
        },
        PAGE_SAVE_WAIT,
        move || {
            let on_main = handle.clone();
            if handle.run_on_main_thread(move || end_app(&on_main)).is_err() {
                eprintln!("StackADE: quitting could not go on after the window's unsaved edits");
                quit_failed(&handle);
            }
        },
    );
}

/// The rest of a quit, on the main thread. The browser pages are closed while the event loop still runs: a page that is
/// killed with the process loses the sign-ins of its last half minute. Before that, the "until quit" cookie rule clears
/// what the pages stored, which can take a moment (at most three seconds).
fn end_app(app: &tauri::AppHandle) {
    browser::before_quit(app, |app| {
        browser::close_all(app);
        app.exit(0);
    });
}

/// What the window keeps between runs: everything but the frame, which the config sets (none on Windows, where the
/// app draws its own title bar). Restoring a frame saved before that would draw the system's bar over the app's.
/// Not whether it was visible either: quitting from the tray while hidden must not start the next run hidden.
fn window_state_flags() -> tauri_plugin_window_state::StateFlags {
    use tauri_plugin_window_state::StateFlags;
    StateFlags::all() - StateFlags::DECORATIONS - StateFlags::VISIBLE
}

/// Where the StackADE home is, for the settings the close button reads on every request.
struct HomeDir(std::path::PathBuf);

/// The close button, from the title bar, Alt+F4 or the taskbar. Always held back from Tauri's own close, so a
/// live tray icon can never keep the process alive after a quit.
fn on_close_requested(window: &tauri::Window, api: &tauri::CloseRequestApi) {
    let app = window.app_handle();
    api.prevent_close();
    // Read fresh each time: the choice may have been saved since the window opened.
    let saved = app
        .try_state::<HomeDir>()
        .and_then(|home| stackade_core::settings::load(&home.0).close_to_tray);
    match close_action(tray::tray_ready(app), saved) {
        CloseAction::Quit => quit(app),
        CloseAction::Hide => hide_to_tray(window),
        CloseAction::Ask => {
            // The window stays open and in front; the webview shows its one-time dialog.
            tray::show_main(app);
            if let Err(e) = app.emit("close-choice", ()) {
                eprintln!("StackADE: could not ask the window about closing: {e}");
            }
        }
    }
}

/// Whether this is a dev build (`pnpm tauri dev`). The app decides it and tells the core (`CoreConfig::dev_build`):
/// the core never asks, because its tests are debug builds too.
fn dev_build() -> bool {
    cfg!(debug_assertions)
}

/// The app's identifier: the configured one for a release build, which the installer, updates and uninstall are
/// keyed to, and `<configured>.dev` for a dev build, so the single-instance plugin and WebView2's data folder keep a
/// `pnpm tauri dev` run apart from an installed StackADE (#221).
fn identifier_for(configured: &str, dev: bool) -> String {
    if dev {
        format!("{configured}.dev")
    } else {
        configured.to_string()
    }
}

/// Tauri's context, with a dev build's own identifier. Tauri and its plugins read the identifier from here at run
/// time, so `tauri.conf.json` keeps the release one.
fn context() -> tauri::Context<tauri::Wry> {
    let mut context = tauri::generate_context!();
    let identifier = identifier_for(&context.config().identifier, dev_build());
    context.config_mut().identifier = identifier;
    context
}

/// A dev build sets `STACKADE_HOME` to `~/.stackade-dev`, so the core, and the bridge, the command line program, the
/// host and the agent CLIs it starts, which inherit the variable, never use an installed StackADE's home, even one a
/// permanently set `STACKADE_HOME` names. Only in a live check (`STACKADE_LIVE_CHECK=1`, the owner's ruling of
/// 2026-12-05) does a set one, its scratch home, win (`paths::dev_home`). Release builds leave it alone.
fn dev_home() {
    if dev_build()
        && let Some(home) = stackade_core::paths::dev_home()
    {
        // SAFETY: runs first thing in main, before any other thread exists.
        unsafe { std::env::set_var(brand::env_var("HOME"), home) };
    }
}

/// The core the app starts. A dev build says so (`CoreConfig::dev_build`), so the core never writes the real CLI
/// configs (#307); `scratch_home` (`paths::scratch_home`) says whether this is a live check (`STACKADE_LIVE_CHECK=1`)
/// whose `STACKADE_HOME` names a scratch home, the only case where the dev fence opens the folders the CLI home
/// variables name.
fn core_config(
    home: std::path::PathBuf,
    programs_dir: Option<std::path::PathBuf>,
    in_front: Option<stackade_core::server::InFront>,
    scratch_home: bool,
) -> CoreConfig {
    CoreConfig {
        home,
        allowed_origins: allowed_origins(),
        programs_dir,
        notify: None,
        focus: None,
        notify_paused: Default::default(),
        window_hidden: Default::default(),
        in_front,
        import: stackade_core::history::import::system_roots(),
        default_folder: stackade_core::paths::builtin_default_folder(),
        dev_build: dev_build(),
        dev_scratch_home: scratch_home,
    }
}

fn main() {
    // First of all: everything below reads the home folder.
    dev_home();
    // After `dev_home`: the `~/.stackade-dev` it sets is no scratch home, and outside a live check none is.
    let scratch_home = stackade_core::paths::scratch_home();
    // A second launch with a link lets the running StackADE take the foreground when the plugin forwards it.
    #[cfg(windows)]
    if link::from_argv(&std::env::args().collect::<Vec<_>>()).is_some() {
        link::hand_over_foreground();
    }
    stackade_core::diagnostics::perf::mark_launch();
    // First, so every process StackADE starts dies with it, even after a crash (Windows only).
    if let Err(e) = stackade_core::job::tie_children_to_app() {
        eprintln!("StackADE: children may outlive a crash: {e}");
    }
    linux_webview_workarounds();
    // Before the core starts. Nothing is listed until the window asks.
    #[cfg(windows)]
    stackade_core::fonts::set_system_reader(fonts::read);
    let app = tauri::Builder::default()
        .manage(std::sync::Mutex::new(link::Recent::default()))
        .manage(Quit::default())
        // Must be the first plugin: a second launch focuses the existing window instead, but not while a quit goes on (#777).
        // A link in a lone argument selects its tab; anything else on the command line is never read.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            link::open(app, link::from_argv(&argv))
        }))
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(window_state_flags())
                .build(),
        )
        // Opens a web link in the person's browser, only after the preview's confirm; the capability limits it to http(s).
        // No capability grants the dialog to the webview; only the `pick_folder` and `pick_file` commands open it.
        .plugin(tauri_plugin_dialog::init())
        // Without its click script: a browser page's links are the page's own business, never the plugin's.
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        // No capability grants notifications to the webview; only the shell shows banners.
        .plugin(tauri_plugin_notification::init())
        // The UI reports focus too, but a webview that died while focused cannot report losing it.
        .on_window_event(|window, event| {
            // A browser page taking the keyboard inside the window is not the window losing focus.
            if matches!(event, tauri::WindowEvent::Focused(false))
                && !browser::still_in_front(window)
                && let Some(core) = window.try_state::<CoreHandle>()
            {
                core.0.window_blurred();
            }
            if let tauri::WindowEvent::Resized(size) = event
                && window.label() == "main"
            {
                browser::on_resized(window, *size);
                #[cfg(windows)]
                window_strip::on_resized(window, *size);
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event
                && window.label() == "main"
            {
                on_close_requested(window, api);
            }
            // The taskbar may have changed colour, and the wands must stay readable on it.
            if matches!(event, tauri::WindowEvent::ThemeChanged(_)) {
                tray::theme_changed(window.app_handle());
            }
        })
        .setup(move |app| {
            if let Err(e) = notify::init(app.handle()) {
                eprintln!("StackADE: banners will not answer clicks: {e}");
            }
            if let Err(e) = tray::build(app.handle()) {
                eprintln!("StackADE: no tray icon this run: {e}");
            }
            if let Some(w) = app.get_webview_window("main") {
                disable_browser_shortcuts(&w);
            }
            #[cfg(windows)]
            window_strip::install(app.handle());
            app.manage(capture::CaptureState::default());
            let home = stackade_core::paths::home_dir()?;
            app.manage(HomeDir(home.clone()));
            app.manage(browser::BrowserState::new(app.handle(), &home));
            stackade_core::crash::install_panic_hook(&home);
            if let Err(e) = stackade_core::diagnostics::log::init(&home) {
                eprintln!("StackADE: no log file this run: {e:#}");
            }
            // Off the launch path: copying the programs into ~/.stackade/bin may wait on a running copy.
            let bridge_home = home.clone();
            let exe = std::env::current_exe();
            let programs_dir = exe
                .as_ref()
                .ok()
                .and_then(|e| e.parent().map(std::path::Path::to_path_buf));
            std::thread::spawn(move || match exe {
                Ok(exe) => {
                    use stackade_core::bridge::{BRIDGE_EXE, CLI_EXE, ensure, source_next_to};
                    let Some(dir) = exe.parent() else {
                        eprintln!("StackADE: could not find the folder of the app for the hook bridge");
                        return;
                    };
                    match ensure(dir, &bridge_home) {
                        Ok(()) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                            eprintln!("StackADE: no hook bridge next to the app, hooks will not report");
                        }
                        Err(e) => eprintln!("StackADE: {BRIDGE_EXE} or {CLI_EXE} was not installed: {e}"),
                    }
                    // Where the app is, for `stade focus` to start it when it is not running.
                    if let Err(e) = stackade_core::bridge::write_app_record(&bridge_home, &exe) {
                        eprintln!("StackADE: could not record where the app is: {e:#}");
                    }
                    if source_next_to(&exe, CLI_EXE).is_none() {
                        eprintln!("StackADE: no stade program next to the app, `stade uninstall` will not be there");
                    }
                }
                Err(e) => eprintln!("StackADE: could not find the app's own path for the hook bridge: {e}"),
            });
            let cfg = core_config(home, programs_dir, in_front_probe(app.handle()), scratch_home);
            let handle = app.handle().clone();
            let supervisor =
                tauri::async_runtime::block_on(Supervisor::start(cfg, move |event| emit_core_event(&handle, event)))?;
            // Inside block_on so the watch task spawns on Tauri's tokio runtime.
            tauri::async_runtime::block_on(async { supervisor.watch(Duration::from_secs(1)) });
            app.manage(CoreHandle(supervisor));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            diagnostics::save_diagnostics,
            export::save_conversation,
            file_picker::pick_file,
            folder_picker::pick_folder,
            core_endpoint,
            elevated_input,
            elevated_resize,
            elevated_create,
            elevated_restart,
            elevated_resume,
            elevated_recheck,
            elevated_reopen,
            elevated_decide,
            close_once,
            capture::capture_screen_region,
            capture::cancel_capture,
            capture::read_clipboard_image,
            capture::read_clipboard_text,
            capture::write_clipboard_text,
            attention::set_badge,
            tray::set_tray,
            link::notification_link,
            link::set_notification_link,
            window_bg::set_window_background,
            window_theme::set_window_theme,
            window_strip::set_window_strip,
            browser::browser_open,
            browser::browser_show,
            browser::browser_place,
            browser::browser_nav,
            browser::browser_close,
            browser::browser_keys,
            browser::browser_focus,
            browser::browser_capture,
            browser::browser_theme,
            browser::browser_clear_data,
            browser::browser_screenshot,
            browser::browser_cookies
        ])
        .build(context())
        .expect("failed to build the app");

    app.run(|handle, event| {
        if let tauri::RunEvent::Exit = event {
            // For an exit that didn't come through `quit`; nothing to do after one that did.
            browser::close_all(handle);
            handle.state::<CoreHandle>().0.shutdown();
            // The sessions have ended; anything else started from a shell (VS Code, a browser) keeps running.
            stackade_core::job::release_children();
        }
    });
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    /// A dev build is its own app to the single-instance plugin and WebView2's data folder, so it runs beside an
    /// installed StackADE. A release build keeps the installer's identifier.
    #[test]
    fn a_dev_build_has_an_identifier_of_its_own() {
        assert_eq!(super::identifier_for("dev.stackade.app", true), "dev.stackade.app.dev");
        assert_eq!(super::identifier_for("dev.stackade.app", false), "dev.stackade.app");
        // Tests build like `pnpm tauri dev`, in debug.
        assert_eq!(super::context().config().identifier, "dev.stackade.app.dev");
    }

    /// The core the app starts is told it is a dev build, so it never writes the real CLI configs (#307), and whether
    /// its home is a live check's scratch one. Tests build like `pnpm tauri dev`, in debug.
    #[test]
    fn a_debug_app_starts_its_core_as_a_dev_build() {
        let home = std::path::PathBuf::from("home");
        let plain = super::core_config(home.clone(), None, None, false);
        assert!(plain.dev_build);
        assert!(!plain.dev_scratch_home);
        let live_check = super::core_config(home, None, None, true);
        assert!(live_check.dev_build);
        assert!(live_check.dev_scratch_home);
    }

    /// Debug builds inject Tauri's own Ctrl+Shift+I listener (toggle-devtools.js), which opens DevTools
    /// through a command, past the WebView2 shortcut switch. Denying the command leaves the key to focus mode.
    #[test]
    fn ctrl_shift_i_cannot_open_devtools() {
        let caps = include_str!("../capabilities/default.json");
        assert!(caps.contains("\"core:webview:deny-internal-toggle-devtools\""));
    }

    /// The quoted strings in `text` between `open` and the next `close`.
    fn quoted_between(text: &str, open: &str, close: &str) -> Vec<String> {
        let start = text.find(open).expect("the opening marker") + open.len();
        let body = &text[start..];
        let body = &body[..body.find(close).expect("the closing marker")];
        body.split('"').skip(1).step_by(2).map(str::to_string).collect()
    }

    /// A browser page is a second webview in the main window. The capability names the app's own webview, so a
    /// page gets no plugin permission; the app manifest in build.rs puts StackADE's own commands under the same
    /// capability, so a page gets none of those either. A command missing from one of the three lists would be
    /// refused at its first call, or open to every webview if the manifest lost its list.
    #[test]
    fn every_command_is_granted_to_the_main_webview_only() {
        use std::collections::BTreeSet;
        let main = include_str!("main.rs");
        let open = "generate_handler![";
        let start = main.find(open).expect("the handler list") + open.len();
        let handlers: BTreeSet<String> = main[start..][..main[start..].find(']').expect("the list's end")]
            .split(',')
            .map(|path| path.trim().rsplit("::").next().unwrap_or_default().to_string())
            .filter(|name| !name.is_empty())
            .collect();
        assert!(
            handlers.contains("core_endpoint"),
            "the handler list was not read: {handlers:?}"
        );

        let manifest: BTreeSet<String> =
            quoted_between(include_str!("../build.rs"), "const COMMANDS: &[&str] = &[", "];")
                .into_iter()
                .collect();
        assert_eq!(manifest, handlers, "build.rs COMMANDS and generate_handler! differ");

        let caps: serde_json::Value = serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        assert_eq!(caps["webviews"], serde_json::json!(["main"]));
        assert!(
            caps.get("windows").is_none(),
            "a window's capability reaches every webview in it"
        );
        let granted: BTreeSet<String> = caps["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p.as_str())
            .filter(|p| !p.contains(':'))
            .map(|p| {
                p.strip_prefix("allow-")
                    .expect("an app permission allows a command")
                    .replace('-', "_")
            })
            .collect();
        assert_eq!(granted, handlers, "the capability and generate_handler! differ");
    }

    /// #443 and the owner's ruling 50: the administrator recheck is granted once, to the main webview. A browser page, a
    /// second webview in the main window, is named by no capability
    /// (`every_command_is_granted_to_the_main_webview_only`), so Tauri refuses this call from it.
    #[test]
    fn the_recheck_command_is_granted_to_the_main_webview_by_one_entry() {
        let caps: serde_json::Value = serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        let granted: Vec<&str> = caps["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p.as_str())
            .collect();
        // The capability names the main webview alone and no window, so a browser page doesn't get it.
        assert_eq!(caps["webviews"], serde_json::json!(["main"]));
        assert!(caps.get("windows").is_none());
        assert_eq!(granted.iter().filter(|p| **p == "allow-elevated-recheck").count(), 1);
        let manifest = quoted_between(include_str!("../build.rs"), "const COMMANDS: &[&str] = &[", "];");
        assert!(manifest.iter().any(|c| c == "elevated_recheck"), "{manifest:?}");
    }

    /// #792, the owner's limit on the copy: the main webview alone may write the clipboard, as with the read. Tauri's
    /// own authority is asked, as it asks at each call. A browser page is a second webview in the main window, `page-1`
    /// and on, showing a remote address; neither that label nor that address lets a call in.
    #[test]
    fn a_browser_page_can_neither_write_nor_read_the_clipboard() {
        use tauri::ipc::Origin;
        let mut context = super::context();
        let authority = context.runtime_authority_mut();
        let page = Origin::Remote {
            url: "https://example.com/".parse().unwrap(),
        };
        for command in ["write_clipboard_text", "read_clipboard_text"] {
            let may =
                |webview: &str, origin: &Origin| authority.resolve_access(command, "main", webview, origin).is_some();
            assert!(may("main", &Origin::Local), "{command}: the app's own webview");
            assert!(!may("page-1", &page), "{command}: a page");
            // A page that went to the app's own address, and the app's webview showing a page.
            assert!(!may("page-1", &Origin::Local), "{command}: a page on a local address");
            assert!(!may("main", &page), "{command}: a remote address in the app's webview");
        }
    }

    /// A core on a scratch home `name` in the temp folder, as the app starts one, but reading no real folder. The home is
    /// emptied first, and its test removes it at its end.
    fn scratch_core(
        name: &str,
    ) -> (
        std::path::PathBuf,
        std::sync::Arc<stackade_core::supervisor::Supervisor>,
    ) {
        let home = std::env::temp_dir().join(format!("stackade-443-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let cfg = stackade_core::server::CoreConfig {
            import: None,
            default_folder: None,
            ..super::core_config(home.clone(), None, None, false)
        };
        let core = tauri::async_runtime::block_on(stackade_core::supervisor::Supervisor::start(cfg, |_| {})).unwrap();
        (home, core)
    }

    /// #443, ruling 50: the recheck command answers what the core does, a sentence as it is, and refuses nothing of its
    /// own: a tab that isn't there is the core's "No such terminal.", and with no core the window is told so.
    #[test]
    fn the_recheck_command_returns_the_cores_answer_as_it_is() {
        let (home, core) = scratch_core("recheck");
        let none = tauri::async_runtime::block_on(super::recheck_with(&core, "t1"));
        assert_eq!(none, Err("No such terminal.".to_string()));
        core.shutdown();
        let down = tauri::async_runtime::block_on(super::recheck_with(&core, "t1"));
        assert_eq!(down, Err("StackADE's core isn't running.".to_string()));
        let _ = std::fs::remove_dir_all(home);
    }

    /// The Resume bar's plan of an administrator tab, as `GET .../resume-plan` answers one.
    fn harness_plan() -> stackade_protocol::api::ResumePlan {
        serde_json::from_value(serde_json::json!({
            "start": {
                "kind": "harness", "harness": "claude", "command": "claude --continue", "form": "continue_last",
                "mode": "manual",
            },
        }))
        .unwrap()
    }

    /// The core's refusal of a click from Resume that doesn't send what its bar showed.
    const NO_PLAN: &str =
        "StackADE's window didn't say what the Resume bar showed, so nothing was started. Check the bar and try again.";

    /// #533, the owner's rulings 37 and 45 on #410: the window's Resume command refuses a click without the plan its bar
    /// showed, in the core's sentence. With the plan it goes on to the core, which here has no such tab.
    #[test]
    fn the_resume_command_refuses_a_click_without_the_plan_its_bar_showed() {
        let (home, core) = scratch_core("resume-door");
        let resume = |shown| {
            tauri::async_runtime::block_on(super::elevated_resume_with(&core, "t1", 80, 24, shown, None)).map(|_| ())
        };
        assert_eq!(resume(None), Err(NO_PLAN.to_string()));
        assert_eq!(resume(Some(harness_plan())), Err("No such terminal.".to_string()));
        core.shutdown();
        assert_eq!(
            resume(Some(harness_plan())),
            Err("StackADE's core isn't running.".to_string())
        );
        let _ = std::fs::remove_dir_all(home);
    }

    /// #533 and #607: the window's Restart command takes the row menu's body, a mode and the terminal's size, on to the
    /// core, which here has no such tab. With no mode it is refused. A body that still carries the plan a live tab's bar
    /// once showed, as Resume's Restart sent it, is no request at all: Tauri reads the command's argument with this same
    /// `Deserialize`, so such a call never reaches the core.
    #[test]
    fn the_restart_command_takes_the_row_menus_and_no_live_bars_plan() {
        let (home, core) = scratch_core("restart-door");
        let restart = |body: serde_json::Value| {
            let req = serde_json::from_value(body).map_err(|e| e.to_string())?;
            tauri::async_runtime::block_on(super::elevated_restart_with(&core, "t1", req)).map(|_| ())
        };
        let plan = serde_json::to_value(harness_plan()).unwrap();
        assert_eq!(
            restart(serde_json::json!({ "cols": 80, "rows": 24 })),
            Err(NO_PLAN.to_string())
        );
        assert_eq!(
            restart(serde_json::json!({ "mode": "bypass", "cols": 80, "rows": 24 })),
            Err("No such terminal.".to_string())
        );
        for body in [
            serde_json::json!({ "mode": "manual", "cols": 80, "rows": 24, "shown": plan }),
            serde_json::json!({ "cols": 80, "rows": 24, "shown": plan }),
        ] {
            let refused = restart(body.clone()).unwrap_err();
            assert!(refused.contains("unknown field `shown`"), "{body}: {refused}");
        }
        core.shutdown();
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn no_capability_names_a_page() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
        let mut seen = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let caps: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert!(caps.get("remote").is_none(), "{path:?} grants a remote origin");
            assert!(caps.get("windows").is_none(), "{path:?} names a window");
            assert_eq!(caps["webviews"], serde_json::json!(["main"]), "{path:?}");
            seen += 1;
        }
        assert!(seen > 0);
    }

    /// The opener plugin's script would send a page's `target="_blank"` links to the system browser by calling
    /// the plugin from the page. A page's popup becomes a tab instead, and the page has no plugin to call.
    #[test]
    fn the_opener_leaves_page_links_alone() {
        // The code above this module, without its whitespace: rustfmt decides the line breaks.
        let code = include_str!("main.rs").split("#[cfg(test)]").next().unwrap();
        let code: String = code.split_whitespace().collect();
        assert!(code.contains(".plugin(tauri_plugin_opener::Builder::new().open_js_links_on_click(false).build(),)"));
        assert!(!code.contains("tauri_plugin_opener::init()"));
    }

    /// A window saved while it still had the system frame must not get it back: the config decides the frame.
    #[test]
    fn saved_window_state_leaves_the_frame_to_the_config() {
        use tauri_plugin_window_state::StateFlags;
        assert!(!super::window_state_flags().contains(StateFlags::DECORATIONS));
        // Quitting while hidden must not start the next run hidden.
        assert!(!super::window_state_flags().contains(StateFlags::VISIBLE));
        assert!(super::window_state_flags().contains(StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED));
    }

    #[test]
    fn quit_asks_while_a_push_runs() {
        assert!(matches!(super::quit_step(1), super::QuitStep::Ask(1)));
        assert!(matches!(super::quit_step(3), super::QuitStep::Ask(3)));
    }

    #[test]
    fn quit_goes_with_no_push() {
        assert!(matches!(super::quit_step(0), super::QuitStep::Go));
    }

    /// #777: the window goes as a quit starts, and the quit counts as going on by then, so what hiding the window stirs
    /// up (its blur would send a reminder that waited for it) is already dropped.
    #[test]
    fn a_quit_hides_the_window_as_it_starts() {
        let quit = super::Quit::default();
        assert!(!quit.going());
        let mut going_at_hide = None;
        assert!(quit.start(|| going_at_hide = Some(quit.going())));
        assert_eq!(going_at_hide, Some(true));
        assert!(quit.going());
    }

    #[test]
    fn a_second_ask_to_quit_starts_nothing() {
        let quit = super::Quit::default();
        quit.start(|| {});
        let mut hidden = false;
        assert!(!quit.start(|| hidden = true));
        assert!(!hidden);
    }

    /// The window is shown again only once the quit no longer counts as going on: `show_main` refuses one before that.
    #[test]
    fn a_quit_that_could_not_go_on_shows_the_window_and_the_next_one_starts_over() {
        let quit = super::Quit::default();
        quit.start(|| {});
        let mut going_at_show = None;
        quit.fail(|| going_at_show = Some(quit.going()));
        assert_eq!(going_at_show, Some(false));
        assert!(quit.start(|| {}));
    }

    /// How often what comes after the page's wait has run, and the closure that counts it.
    fn counted() -> (Arc<AtomicUsize>, impl FnOnce() + Send + 'static) {
        let ran = Arc::new(AtomicUsize::new(0));
        let count = ran.clone();
        (ran, move || {
            count.fetch_add(1, Ordering::SeqCst);
        })
    }

    /// A limit no test reaches.
    const NEVER: Duration = Duration::from_secs(600);

    /// #782: the quit goes on at the page's answer, and not before it.
    #[test]
    fn a_quit_goes_on_at_the_pages_answer() {
        let page = super::PageSave::default();
        let (ran, then) = counted();
        page.ask(|| Ok(()), NEVER, then);
        assert_eq!(ran.load(Ordering::SeqCst), 0);
        page.answered();
        assert_eq!(ran.load(Ordering::SeqCst), 1);
    }

    /// A page that never answers holds the quit no longer than the limit.
    #[test]
    fn a_quit_goes_on_at_the_limit() {
        let page = super::PageSave::default();
        let (went, gone) = std::sync::mpsc::channel();
        let asked = std::time::Instant::now();
        let limit = Duration::from_millis(50);
        page.ask(|| Ok(()), limit, move || went.send(()).unwrap());
        gone.recv_timeout(Duration::from_secs(30)).expect("the limit went on");
        assert!(asked.elapsed() >= limit);
    }

    /// The answer and the limit can both come, and what follows ends the app: it runs once.
    #[test]
    fn an_answer_and_the_limit_go_on_once() {
        let limit = Duration::from_millis(50);
        let page = super::PageSave::default();
        let (ran, then) = counted();
        page.ask(|| Ok(()), limit, then);
        page.answered();
        std::thread::sleep(limit * 10);
        assert_eq!(ran.load(Ordering::SeqCst), 1, "the answer first");

        let page = super::PageSave::default();
        let (ran, then) = counted();
        page.ask(|| Ok(()), limit, then);
        std::thread::sleep(limit * 10);
        page.answered();
        assert_eq!(ran.load(Ordering::SeqCst), 1, "the limit first");
    }

    /// A stray answer, one before the page was asked or one after the quit went on, neither goes on nor spoils the ask.
    #[test]
    fn an_answer_before_the_ask_or_after_the_end_does_nothing() {
        let page = super::PageSave::default();
        page.answered();
        let (ran, then) = counted();
        page.ask(|| Ok(()), NEVER, then);
        assert_eq!(ran.load(Ordering::SeqCst), 0);
        page.answered();
        page.answered();
        assert_eq!(ran.load(Ordering::SeqCst), 1);
    }

    /// What is to follow is in place before the page is told, so an answer that comes at once isn't missed.
    #[test]
    fn a_quick_answer_is_not_missed() {
        let page = super::PageSave::default();
        let (ran, then) = counted();
        let answer = page.clone();
        page.ask(
            move || {
                answer.answered();
                Ok(())
            },
            NEVER,
            then,
        );
        assert_eq!(ran.load(Ordering::SeqCst), 1);
    }

    /// No main window, or an ask that can't be sent: there is no answer to wait for.
    #[test]
    fn a_page_that_cannot_be_told_is_not_waited_for() {
        let page = super::PageSave::default();
        let (ran, then) = counted();
        page.ask(|| Err("no main window".to_string()), NEVER, then);
        assert_eq!(ran.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn close_action_quits_without_a_tray_whatever_was_saved() {
        for saved in [None, Some(true), Some(false)] {
            assert!(matches!(super::close_action(false, saved), super::CloseAction::Quit));
        }
    }

    #[test]
    fn close_action_follows_the_saved_choice() {
        assert!(matches!(
            super::close_action(true, Some(true)),
            super::CloseAction::Hide
        ));
        assert!(matches!(
            super::close_action(true, Some(false)),
            super::CloseAction::Quit
        ));
    }

    #[test]
    fn close_action_asks_when_nothing_is_saved() {
        assert!(matches!(super::close_action(true, None), super::CloseAction::Ask));
    }

    #[test]
    fn close_once_action_follows_the_choice_with_a_tray() {
        assert!(matches!(super::close_once_action(true, true), super::CloseAction::Hide));
        assert!(matches!(
            super::close_once_action(true, false),
            super::CloseAction::Quit
        ));
    }

    #[test]
    fn close_once_action_quits_without_a_tray_whatever_was_chosen() {
        for keep_in_tray in [true, false] {
            assert!(matches!(
                super::close_once_action(false, keep_in_tray),
                super::CloseAction::Quit
            ));
        }
    }
}
