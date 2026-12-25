// No console window behind the app in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod attention;
mod browser;
mod capture;
mod diagnostics;
mod export;
mod file_picker;
mod folder_picker;
mod link;
mod notify;
mod toast;
mod tray;
mod window_bg;
mod window_strip;
mod window_theme;

use marshell_core::server::CoreConfig;
use marshell_core::supervisor::{CoreEvent, Supervisor};
use marshell_protocol::api::Endpoint;
#[cfg_attr(not(target_os = "linux"), allow(unused_imports))]
use marshell_protocol::brand;
use std::sync::Arc;
use std::time::Duration;
use tauri::{Emitter, Manager};

/// Keeps the core running for the app's lifetime (restarting it if it fails); shut down on exit.
struct CoreHandle(Arc<Supervisor>);

#[tauri::command]
fn core_endpoint(core: tauri::State<'_, CoreHandle>) -> Result<Endpoint, String> {
    core.0.endpoint().ok_or_else(|| "the core is not running".to_string())
}

const CORE_DOWN: &str = "Marshell's core isn't running.";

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
    req: marshell_protocol::api::CreateSessionRequest,
) -> Result<marshell_protocol::api::CreateSessionResponse, String> {
    core.0.trusted().ok_or_else(|| CORE_DOWN.to_string())?.create(req).await
}

#[tauri::command]
async fn elevated_restart(
    core: tauri::State<'_, CoreHandle>,
    tab_id: String,
    req: marshell_protocol::api::RestartRequest,
) -> Result<marshell_protocol::api::CreateSessionResponse, String> {
    elevated_restart_with(&core.0, &tab_id, req).await
}

/// The core refuses a Restart with neither a mode nor a plan (`shown`). One that names a mode without `shown` is taken as
/// the mode bar's (the owner's ruling 45 on #410), even if it came from Resume, whose plan here names Manual.
async fn elevated_restart_with(
    core: &Supervisor,
    tab_id: &str,
    req: marshell_protocol::api::RestartRequest,
) -> Result<marshell_protocol::api::CreateSessionResponse, String> {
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
    shown: Option<marshell_protocol::api::ResumePlan>,
    // The background the terminal draws now, as `RestartRequest` has it. Without one the core uses the tab's last.
    terminal_background: Option<String>,
) -> Result<marshell_protocol::api::CreateSessionResponse, String> {
    elevated_resume_with(&core.0, &tab_id, cols, rows, shown, terminal_background).await
}

async fn elevated_resume_with(
    core: &Supervisor,
    tab_id: &str,
    cols: u16,
    rows: u16,
    shown: Option<marshell_protocol::api::ResumePlan>,
    terminal_background: Option<String>,
) -> Result<marshell_protocol::api::CreateSessionResponse, String> {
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
) -> Result<marshell_protocol::api::ResumePlan, String> {
    recheck_with(&core.0, &tab_id).await
}

async fn recheck_with(core: &Supervisor, tab_id: &str) -> Result<marshell_protocol::api::ResumePlan, String> {
    core.trusted()
        .ok_or_else(|| CORE_DOWN.to_string())?
        .recheck(tab_id)
        .await
}

/// Resume (b) on a live tab whose launched harness has exited: Marshell types the tab's Resume line at its shell's
/// prompt and runs it (ADR 0007, #411's guarded write). It is the window's door alone: no route of the token API, the CLI
/// or a skill reaches it, and only the main webview's capability grants it. `shown` is the plan the bar showed, exactly
/// as `GET .../resume-plan` answered it, which the core compares with the line it works out again (the owner's rulings
/// 22 and 45). A refusal is a `TypedRefusal`: its kind, which the window branches on, and the gate's own sentence.
#[tauri::command]
async fn type_resume(
    core: tauri::State<'_, CoreHandle>,
    tab_id: String,
    shown: marshell_protocol::api::ResumePlan,
) -> Result<(), marshell_protocol::api::TypedRefusal> {
    type_resume_with(&core.0, &tab_id, shown).await
}

async fn type_resume_with(
    core: &Supervisor,
    tab_id: &str,
    shown: marshell_protocol::api::ResumePlan,
) -> Result<(), marshell_protocol::api::TypedRefusal> {
    use marshell_protocol::api::{TypedRefusal, TypedRefusalKind};
    let typist = core.typist().ok_or_else(|| TypedRefusal {
        kind: TypedRefusalKind::CoreDown,
        message: CORE_DOWN.to_string(),
    })?;
    // `shown` goes on as it came, and the gate's refusal comes back as its kind and its own sentence.
    typist
        .resume_live_shown(tab_id, shown)
        .await
        .map_err(|refusal| refusal.typed())
}

/// Turns "Allow Marshell to Input" on or off, and saves it with the settings (ADR 0007, the owner's ruling 58 on #443).
/// The window's alone: `PUT /v1/settings` keeps the saved value whatever its body says, so no token route, the CLI or a
/// skill can set it, and only the main webview's capability grants this. It answers the value now saved, or the core's
/// own sentence.
#[tauri::command]
async fn set_allow_input(core: tauri::State<'_, CoreHandle>, on: bool) -> Result<bool, String> {
    set_allow_input_with(&core.0, on).await
}

async fn set_allow_input_with(core: &Supervisor, on: bool) -> Result<bool, String> {
    let typist = core.typist().ok_or_else(|| CORE_DOWN.to_string())?;
    // Saving writes the settings file, so it runs off the thread that draws the window.
    tauri::async_runtime::spawn_blocking(move || typist.set_allow_input(on))
        .await
        .map_err(|e| e.to_string())??;
    Ok(on)
}

#[tauri::command]
async fn elevated_reopen(
    core: tauri::State<'_, CoreHandle>,
    tab_id: Option<String>,
    // The background the terminal draws now, as `ReopenRequest` has it. Without one the core uses the tab's last.
    terminal_background: Option<String>,
) -> Result<marshell_protocol::api::CreateSessionResponse, String> {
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
    decision: marshell_protocol::hook::PermissionDecision,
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
                eprintln!("Marshell: the browser's own shortcuts stay on: {e}");
            }
        });
        if let Err(e) = result {
            eprintln!("Marshell: the browser's own shortcuts stay on: {e}");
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
fn in_front_probe(app: &tauri::AppHandle) -> Option<marshell_core::server::InFront> {
    #[cfg(windows)]
    {
        let Some(hwnd) = main_window(app).and_then(|w| w.hwnd().ok()) else {
            eprintln!("Marshell: no window handle, a report the window's blur overtook may count a turn as seen");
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
            Err(e) => eprintln!("Marshell: could not ask the window about quitting: {e}"),
        }
    }
    quit_now(app);
}

/// Ends Marshell. The browser pages are closed first, while the event loop still runs: a page that is killed
/// with the process loses the sign-ins of its last half minute. Before that, the "until quit" cookie rule clears
/// what the pages stored, which can take a moment (at most three seconds).
fn quit_now(app: &tauri::AppHandle) {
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

/// Where the Marshell home is, for the settings the close button reads on every request.
struct HomeDir(std::path::PathBuf);

/// The close button, from the title bar, Alt+F4 or the taskbar. Always held back from Tauri's own close, so a
/// live tray icon can never keep the process alive after a quit.
fn on_close_requested(window: &tauri::Window, api: &tauri::CloseRequestApi) {
    let app = window.app_handle();
    api.prevent_close();
    // Read fresh each time: the choice may have been saved since the window opened.
    let saved = app
        .try_state::<HomeDir>()
        .and_then(|home| marshell_core::settings::load(&home.0).close_to_tray);
    match close_action(tray::tray_ready(app), saved) {
        CloseAction::Quit => quit(app),
        CloseAction::Hide => hide_to_tray(window),
        CloseAction::Ask => {
            // The window stays open and in front; the webview shows its one-time dialog.
            tray::show_main(app);
            if let Err(e) = app.emit("close-choice", ()) {
                eprintln!("Marshell: could not ask the window about closing: {e}");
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
/// `pnpm tauri dev` run apart from an installed Marshell (#221).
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

/// A dev build sets `MARSHELL_HOME` to `~/.marshell-dev`, so the core, and the bridge, the command line program, the
/// host and the agent CLIs it starts, which inherit the variable, never use an installed Marshell's home, even one a
/// permanently set `MARSHELL_HOME` names. Only in a live check (`MARSHELL_LIVE_CHECK=1`, the owner's ruling of
/// 2026-12-05) does a set one, its scratch home, win (`paths::dev_home`). Release builds leave it alone.
fn dev_home() {
    if dev_build()
        && let Some(home) = marshell_core::paths::dev_home()
    {
        // SAFETY: runs first thing in main, before any other thread exists.
        unsafe { std::env::set_var(brand::env_var("HOME"), home) };
    }
}

/// The core the app starts. A dev build says so (`CoreConfig::dev_build`), so the core never writes the real CLI
/// configs (#307); `scratch_home` (`paths::scratch_home`) says whether this is a live check (`MARSHELL_LIVE_CHECK=1`)
/// whose `MARSHELL_HOME` names a scratch home, the only case where the dev fence opens the folders the CLI home
/// variables name.
fn core_config(
    home: std::path::PathBuf,
    programs_dir: Option<std::path::PathBuf>,
    in_front: Option<marshell_core::server::InFront>,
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
        import: marshell_core::history::import::system_roots(),
        doctor_on_start: true,
        default_folder: marshell_core::paths::builtin_default_folder(),
        dev_build: dev_build(),
        dev_scratch_home: scratch_home,
    }
}

fn main() {
    // First of all: everything below reads the home folder.
    dev_home();
    // After `dev_home`: the `~/.marshell-dev` it sets is no scratch home, and outside a live check none is.
    let scratch_home = marshell_core::paths::scratch_home();
    // A second launch with a link lets the running Marshell take the foreground when the plugin forwards it.
    #[cfg(windows)]
    if link::from_argv(&std::env::args().collect::<Vec<_>>()).is_some() {
        link::hand_over_foreground();
    }
    marshell_core::diagnostics::perf::mark_launch();
    // First, so every process Marshell starts dies with it, even after a crash (Windows only).
    if let Err(e) = marshell_core::job::tie_children_to_app() {
        eprintln!("Marshell: children may outlive a crash: {e}");
    }
    linux_webview_workarounds();
    let app = tauri::Builder::default()
        .manage(std::sync::Mutex::new(link::Recent::default()))
        // Must be the first plugin: a second launch focuses the existing window instead.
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
                eprintln!("Marshell: banners will not answer clicks: {e}");
            }
            if let Err(e) = tray::build(app.handle()) {
                eprintln!("Marshell: no tray icon this run: {e}");
            }
            if let Some(w) = app.get_webview_window("main") {
                disable_browser_shortcuts(&w);
            }
            #[cfg(windows)]
            window_strip::install(app.handle());
            app.manage(capture::CaptureState::default());
            let home = marshell_core::paths::home_dir()?;
            app.manage(HomeDir(home.clone()));
            app.manage(browser::BrowserState::new(app.handle(), &home));
            marshell_core::crash::install_panic_hook(&home);
            if let Err(e) = marshell_core::diagnostics::log::init(&home) {
                eprintln!("Marshell: no log file this run: {e:#}");
            }
            // Off the launch path: copying the programs into ~/.marshell/bin may wait on a running copy.
            let bridge_home = home.clone();
            let exe = std::env::current_exe();
            let programs_dir = exe
                .as_ref()
                .ok()
                .and_then(|e| e.parent().map(std::path::Path::to_path_buf));
            std::thread::spawn(move || match exe {
                Ok(exe) => {
                    use marshell_core::bridge::{BRIDGE_EXE, CLI_EXE, ensure, source_next_to};
                    let Some(dir) = exe.parent() else {
                        eprintln!("Marshell: could not find the folder of the app for the hook bridge");
                        return;
                    };
                    match ensure(dir, &bridge_home) {
                        Ok(()) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                            eprintln!("Marshell: no hook bridge next to the app, hooks will not report");
                        }
                        Err(e) => eprintln!("Marshell: {BRIDGE_EXE} or {CLI_EXE} was not installed: {e}"),
                    }
                    // Where the app is, for `marshell focus` to start it when it is not running.
                    if let Err(e) = marshell_core::bridge::write_app_record(&bridge_home, &exe) {
                        eprintln!("Marshell: could not record where the app is: {e:#}");
                    }
                    if source_next_to(&exe, CLI_EXE).is_none() {
                        eprintln!(
                            "Marshell: no marshell program next to the app, `marshell uninstall` will not be there"
                        );
                    }
                }
                Err(e) => eprintln!("Marshell: could not find the app's own path for the hook bridge: {e}"),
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
            type_resume,
            set_allow_input,
            elevated_reopen,
            elevated_decide,
            close_once,
            capture::capture_screen_region,
            capture::cancel_capture,
            capture::read_clipboard_image,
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
            marshell_core::job::release_children();
        }
    });
}

#[cfg(test)]
mod tests {
    /// A dev build is its own app to the single-instance plugin and WebView2's data folder, so it runs beside an
    /// installed Marshell. A release build keeps the installer's identifier.
    #[test]
    fn a_dev_build_has_an_identifier_of_its_own() {
        assert_eq!(super::identifier_for("dev.marshell.app", true), "dev.marshell.app.dev");
        assert_eq!(super::identifier_for("dev.marshell.app", false), "dev.marshell.app");
        // Tests build like `pnpm tauri dev`, in debug.
        assert_eq!(super::context().config().identifier, "dev.marshell.app.dev");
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
    /// page gets no plugin permission; the app manifest in build.rs puts Marshell's own commands under the same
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

    /// #443 and the owner's ruling 50: the typed Resume's command and the administrator recheck are each granted once,
    /// to the main webview. A browser page, a second webview in the main window, is named by no capability
    /// (`every_command_is_granted_to_the_main_webview_only`), so Tauri refuses each of these calls from it.
    #[test]
    fn the_typing_recheck_and_allow_input_commands_are_granted_to_the_main_webview_by_three_entries() {
        let caps: serde_json::Value = serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        let granted: Vec<&str> = caps["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p.as_str())
            .collect();
        // The capability names the main webview alone and no window, so a browser page gets none of the three.
        assert_eq!(caps["webviews"], serde_json::json!(["main"]));
        assert!(caps.get("windows").is_none());
        for entry in ["allow-type-resume", "allow-elevated-recheck", "allow-set-allow-input"] {
            assert_eq!(granted.iter().filter(|p| **p == entry).count(), 1, "{entry}");
        }
        let manifest = quoted_between(include_str!("../build.rs"), "const COMMANDS: &[&str] = &[", "];");
        for command in ["type_resume", "elevated_recheck", "set_allow_input"] {
            assert!(
                manifest.iter().any(|c| c == command),
                "{command} is not in the app manifest"
            );
        }
    }

    /// A core on a scratch home `name` in the temp folder, as the app starts one, but reading no real folder and starting
    /// no doctor. The home is emptied first, and its test removes it at its end.
    fn scratch_core(
        name: &str,
    ) -> (
        std::path::PathBuf,
        std::sync::Arc<marshell_core::supervisor::Supervisor>,
    ) {
        let home = std::env::temp_dir().join(format!("marshell-443-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let cfg = marshell_core::server::CoreConfig {
            import: None,
            doctor_on_start: false,
            default_folder: None,
            ..super::core_config(home.clone(), None, None, false)
        };
        let core = tauri::async_runtime::block_on(marshell_core::supervisor::Supervisor::start(cfg, |_| {})).unwrap();
        (home, core)
    }

    /// A typed Resume's plan, as the bar shows one.
    fn types_plan() -> marshell_protocol::api::ResumePlan {
        marshell_protocol::api::ResumePlan {
            start: marshell_protocol::api::ResumeStart::Types {
                harness: "codex".into(),
                line: "codex resume".into(),
            },
            directory: None,
            gone: None,
            note: None,
        }
    }

    /// #443: the typed Resume's command hands the gate's refusal to the window as its kind and the gate's own sentence
    /// (never reworded, wrapped or replaced): first "Allow Marshell to Input" is off, as it is by default; then it is on,
    /// and the tab isn't there.
    #[test]
    fn the_typed_resume_command_returns_the_gates_refusal_as_it_is() {
        use marshell_protocol::api::{TypedRefusal, TypedRefusalKind};
        let (home, core) = scratch_core("refusal");
        let off = tauri::async_runtime::block_on(super::type_resume_with(&core, "t1", types_plan()));
        let refused = |kind, message: &str| {
            Err(TypedRefusal {
                kind,
                message: message.to_string(),
            })
        };
        assert_eq!(off, refused(TypedRefusalKind::Off, "Allow Marshell to Input is off."));
        core.typist().unwrap().set_allow_input(true).unwrap();
        let none = tauri::async_runtime::block_on(super::type_resume_with(&core, "t1", types_plan()));
        assert_eq!(none, refused(TypedRefusalKind::NoTerminal, "No such terminal."));
        core.shutdown();
        let _ = std::fs::remove_dir_all(home);
    }

    /// #443: with no core running there is no door to type through, and the window is told so, as `elevated_*` tell it.
    #[test]
    fn the_typed_resume_command_types_nothing_while_no_core_runs() {
        let (home, core) = scratch_core("down-type");
        core.shutdown();
        let answer = tauri::async_runtime::block_on(super::type_resume_with(&core, "t1", types_plan()));
        let down = marshell_protocol::api::TypedRefusal {
            kind: marshell_protocol::api::TypedRefusalKind::CoreDown,
            message: "Marshell's core isn't running.".to_string(),
        };
        assert_eq!(answer, Err(down));
        let _ = std::fs::remove_dir_all(home);
    }

    /// `method path` with `body` on the core's own local API, as a token holder sends it: the answer's JSON.
    fn api(core: &marshell_core::supervisor::Supervisor, method: &str, path: &str, body: &str) -> serde_json::Value {
        use std::io::{Read, Write};
        let endpoint = core.endpoint().unwrap();
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", endpoint.port)).unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            endpoint.port,
            endpoint.token,
            body.len()
        )
        .unwrap();
        let mut raw = String::new();
        stream.read_to_string(&mut raw).unwrap();
        let (head, text) = raw.split_once("\r\n\r\n").expect("an HTTP answer");
        assert!(head.starts_with("HTTP/1.1 200"), "{head}\n{text}");
        serde_json::from_str(text.trim()).unwrap()
    }

    /// Whether the settings the token API answers have "Allow Marshell to Input" on.
    fn input_on(core: &marshell_core::supervisor::Supervisor) -> bool {
        api(core, "GET", "/v1/settings", "")["allow_input"]
            .as_bool()
            .unwrap_or(false)
    }

    /// #443, the owner's ruling 58: the window's command turns "Allow Marshell to Input" on and off, answers the value
    /// now saved, and the token API's `GET /v1/settings` reflects it.
    #[test]
    fn the_allow_input_command_sets_the_value_and_get_reflects_it() {
        let (home, core) = scratch_core("allow-input");
        assert!(!input_on(&core), "off by default");
        let on = tauri::async_runtime::block_on(super::set_allow_input_with(&core, true));
        assert_eq!(on, Ok(true));
        assert!(input_on(&core));
        let off = tauri::async_runtime::block_on(super::set_allow_input_with(&core, false));
        assert_eq!(off, Ok(false));
        assert!(!input_on(&core));
        core.shutdown();
        let down = tauri::async_runtime::block_on(super::set_allow_input_with(&core, true));
        assert_eq!(down, Err("Marshell's core isn't running.".to_string()));
        let _ = std::fs::remove_dir_all(home);
    }

    /// #443, ADR 0007: the token API can't set it. `PUT /v1/settings` keeps the saved value whatever its body says,
    /// whether the body asks for it on while it is off, or leaves it out while the window turned it on.
    #[test]
    fn put_settings_cannot_set_allow_input() {
        let (home, core) = scratch_core("put-allow-input");
        let mut body = api(&core, "GET", "/v1/settings", "");
        body["allow_input"] = serde_json::Value::Bool(true);
        api(&core, "PUT", "/v1/settings", &body.to_string());
        assert!(!input_on(&core), "a PUT asking for it on changed nothing");
        let on = tauri::async_runtime::block_on(super::set_allow_input_with(&core, true));
        assert_eq!(on, Ok(true));
        let mut body = api(&core, "GET", "/v1/settings", "");
        body["allow_input"] = serde_json::Value::Bool(false);
        api(&core, "PUT", "/v1/settings", &body.to_string());
        assert!(input_on(&core), "a PUT asking for it off changed nothing either");
        core.shutdown();
        let _ = std::fs::remove_dir_all(home);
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
        assert_eq!(down, Err("Marshell's core isn't running.".to_string()));
        let _ = std::fs::remove_dir_all(home);
    }

    /// The Resume bar's plan of an administrator tab, as `GET .../resume-plan` answers one.
    fn harness_plan() -> marshell_protocol::api::ResumePlan {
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
        "Marshell's window didn't say what the Resume bar showed, so nothing was started. Check the bar and try again.";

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
            Err("Marshell's core isn't running.".to_string())
        );
        let _ = std::fs::remove_dir_all(home);
    }

    /// #533: the window's Restart command, sent each body `restartSession` (`src/lib/api/elevated.ts`) can build. With
    /// neither a plan nor a mode it is refused, since only Resume's Restart can lack both; the mode bar's, a mode and no
    /// plan, and Resume's, its plan with or without a mode, go on to the core, which here has no such tab.
    #[test]
    fn the_restart_command_refuses_a_resume_without_its_plan_and_takes_the_mode_bars() {
        let (home, core) = scratch_core("restart-door");
        let restart = |body: serde_json::Value| {
            let req = serde_json::from_value(body).unwrap();
            tauri::async_runtime::block_on(super::elevated_restart_with(&core, "t1", req)).map(|_| ())
        };
        let no_tab = || Err("No such terminal.".to_string());
        let plan = serde_json::to_value(harness_plan()).unwrap();
        assert_eq!(
            restart(serde_json::json!({ "cols": 80, "rows": 24 })),
            Err(NO_PLAN.to_string())
        );
        for body in [
            serde_json::json!({ "mode": "bypass", "cols": 80, "rows": 24 }),
            serde_json::json!({ "mode": "manual", "cols": 80, "rows": 24, "shown": plan }),
            serde_json::json!({ "cols": 80, "rows": 24, "shown": plan }),
        ] {
            assert_eq!(restart(body.clone()), no_tab(), "{body}");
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

    /// #443, review round 2, Minor: the window's typed Resume holds the click to the plan its bar showed, through
    /// `resume_live_shown`, which takes the plan itself. `resume_live` takes it as an `Option` and stays public for the
    /// core's tests, so a call to it here would pass every other test with the plan check left out.
    #[test]
    fn the_typed_resume_hands_the_core_the_plan_the_bar_showed() {
        // The code above this module, without its whitespace: rustfmt decides the line breaks.
        let code = include_str!("main.rs").split("#[cfg(test)]").next().unwrap();
        let code: String = code.split_whitespace().collect();
        let body = code
            .split("asyncfntype_resume_with(")
            .nth(1)
            .and_then(|rest| rest.split("#[tauri::command]").next())
            .expect("type_resume_with");
        assert!(body.contains(".resume_live_shown(tab_id,shown)"), "{body}");
        assert!(!body.contains(".resume_live("), "{body}");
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
