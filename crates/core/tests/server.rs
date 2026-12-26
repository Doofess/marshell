mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_core::fonts::SystemFont;
use marshell_core::server::{AppState, router};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5555;
const ORIGIN: &str = "http://tauri.localhost";

fn app() -> axum::Router {
    app_in(&temp_home())
}

/// A home of its own that outlives the router. The core installs its shell scripts there at start.
fn temp_home() -> std::path::PathBuf {
    tempfile::tempdir().unwrap().keep()
}

fn app_in(home: &std::path::Path) -> axum::Router {
    router(AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.to_path_buf(),
        vec![detected_profile()],
    ))
}

#[test]
fn test_apps_write_nothing_into_the_crate() {
    let _ = app();
    let _ = sessions_app();
    // The core installs its shell scripts into the home at start; a relative home put them in this crate.
    assert!(!std::path::Path::new("no-such-marshell-home").exists());
}

fn detected_profile() -> marshell_protocol::api::Profile {
    marshell_protocol::api::Profile {
        id: "cmd".into(),
        name: "Command Prompt".into(),
        command: vec!["cmd.exe".into()],
        family: marshell_protocol::api::ShellFamily::Cmd,
        cwd: None,
        env: Vec::new(),
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    }
}

fn profiles_request(method: &str, body: Option<serde_json::Value>) -> Request<Body> {
    let builder = get("/v1/profiles")
        .method(method)
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
    match body {
        Some(json) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    }
}

async fn json_body(res: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn profiles_get_then_put_roundtrip() {
    let home = tempfile::tempdir().unwrap();
    let app = app_in(home.path());

    let res = app.clone().oneshot(profiles_request("GET", None)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let before = json_body(res).await;
    assert_eq!(before["default_id"], "cmd");
    assert_eq!(before["profiles"].as_array().unwrap().len(), 1);

    let mut doc = before.clone();
    doc["profiles"].as_array_mut().unwrap().push(serde_json::json!({
        "id": "my-pwsh", "name": "My PowerShell", "command": ["pwsh.exe", "-NoLogo"],
        "family": "power_shell", "cwd": null, "env": [["FOO", "bar"]], "detected": false
    }));
    let res = app.clone().oneshot(profiles_request("PUT", Some(doc))).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await["profiles"].as_array().unwrap().len(), 2);

    let res = app.oneshot(profiles_request("GET", None)).await.unwrap();
    let after = json_body(res).await;
    assert_eq!(after["profiles"][1]["id"], "my-pwsh");
    assert_eq!(after["profiles"][0]["detected"], true);

    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.path().join("profiles.json")).unwrap()).unwrap();
    assert_eq!(saved["profiles"].as_array().unwrap().len(), 1);
    assert_eq!(saved["profiles"][0]["id"], "my-pwsh");
}

#[tokio::test]
async fn detected_profiles_keep_their_original_values_after_an_edit() {
    let home = tempfile::tempdir().unwrap();
    let app = app_in(home.path());

    // Edit the detected profile: the saved list now shows it as the user's own.
    let mut doc = json_body(app.clone().oneshot(profiles_request("GET", None)).await.unwrap()).await;
    doc["profiles"][0]["command"] = serde_json::json!(["cmd.exe", "/k"]);
    let res = app.clone().oneshot(profiles_request("PUT", Some(doc))).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await["profiles"][0]["detected"], false);

    // The detected list still has what detection found, so the page can reset to it.
    let mut req = profiles_request("GET", None);
    *req.uri_mut() = "/v1/profiles/detected".parse().unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let found = json_body(res).await;
    assert_eq!(found.as_array().unwrap().len(), 1);
    assert_eq!(found[0]["id"], "cmd");
    assert_eq!(found[0]["command"], serde_json::json!(["cmd.exe"]));
    assert_eq!(found[0]["detected"], true);
}

#[tokio::test]
async fn profiles_put_invalid_is_400() {
    let home = tempfile::tempdir().unwrap();
    let doc = serde_json::json!({
        "profiles": [{
            "id": "bad", "name": "Bad", "command": [],
            "family": "cmd", "cwd": null, "env": [], "detected": false
        }],
        "default_id": "bad"
    });
    let res = app_in(home.path())
        .oneshot(profiles_request("PUT", Some(doc)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let bytes = axum::body::to_bytes(res.into_body(), 1024).await.unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("command"));
    assert!(!home.path().join("profiles.json").exists());
}

fn settings_request(method: &str, body: Option<serde_json::Value>) -> Request<Body> {
    let mut req = profiles_request(method, body);
    *req.uri_mut() = "/v1/settings".parse().unwrap();
    req
}

#[tokio::test]
async fn settings_put_invalid_is_400() {
    let home = tempfile::tempdir().unwrap();
    let app = app_in(home.path());
    let mut settings = json_body(app.clone().oneshot(settings_request("GET", None)).await.unwrap()).await;
    assert_eq!(settings["appearance"]["terminal_font"]["size"], 13);
    settings["appearance"]["terminal_font"]["size"] = 40.into();
    let res = app.oneshot(settings_request("PUT", Some(settings))).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let bytes = axum::body::to_bytes(res.into_body(), 1024).await.unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("font size"));
    assert!(!home.path().join("settings.json").exists());
}

#[tokio::test]
async fn settings_put_with_an_old_accent_is_accepted_and_not_saved() {
    let home = tempfile::tempdir().unwrap();
    let app = app_in(home.path());
    let body = serde_json::json!({ "appearance": { "theme": "dark", "accent": "pink" } });
    let res = app.clone().oneshot(settings_request("PUT", Some(body))).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let after = json_body(app.oneshot(settings_request("GET", None)).await.unwrap()).await;
    assert_eq!(after["appearance"]["theme"], "dark");
    assert!(after["appearance"].get("accent").is_none());
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.path().join("settings.json")).unwrap()).unwrap();
    assert!(saved["appearance"].get("accent").is_none());
}

#[tokio::test]
async fn windows_terminal_import_lists_files_as_an_array() {
    let mut req = profiles_request("GET", None);
    *req.uri_mut() = "/v1/import/windows-terminal".parse().unwrap();
    let res = app().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    // Which files exist depends on this machine; each one has a path and its text.
    let bytes = axum::body::to_bytes(res.into_body(), 4 * 1024 * 1024).await.unwrap();
    let list: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    for file in list.as_array().unwrap() {
        assert!(file["path"].is_string() && file["text"].is_string());
    }
}

#[tokio::test]
async fn the_font_list_is_refused_without_the_bearer() {
    let mut req = api("GET", "/v1/fonts", None);
    req.headers_mut().remove(header::AUTHORIZATION);
    assert_eq!(status_of(&app(), req).await, StatusCode::UNAUTHORIZED);
}

/// A core nobody gave a reader (another system, the command line's core, every test's) says it can't list fonts.
#[tokio::test]
async fn the_font_list_says_so_when_fonts_cant_be_listed() {
    let res = app().oneshot(api("GET", "/v1/fonts", None)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        json_body(res).await,
        serde_json::json!({ "listed": false, "families": [] })
    );
}

/// A family with made-up widths: `width` says how wide each plain character is, None where the face lacks it.
fn system_font(names: &[(&str, &str)], windows_names: &[&str], width: fn(char) -> Option<u32>) -> SystemFont {
    SystemFont {
        names: names.iter().map(|(l, n)| (l.to_string(), n.to_string())).collect(),
        windows_names: windows_names.iter().map(|n| n.to_string()).collect(),
        symbol: false,
        widths: marshell_core::fonts::plain_characters().map(width).collect(),
    }
}

fn even(_: char) -> Option<u32> {
    Some(600)
}

async fn fonts_from(reader: marshell_core::fonts::FontReader) -> serde_json::Value {
    let state =
        AppState::new(TOKEN.into(), PORT, vec![ORIGIN.into()], temp_home(), Vec::new()).with_font_reader(reader);
    let res = router(state).oneshot(api("GET", "/v1/fonts", None)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    json_body(res).await
}

#[tokio::test]
async fn the_font_list_names_each_family_as_people_know_it_in_name_order() {
    let list = fonts_from(|| {
        Ok(vec![
            system_font(&[("zh-cn", "宋体"), ("zh-sg", "宋体")], &[], even),
            system_font(
                // A Nerd Font as Windows lists it: the short name first, the known one in English (US).
                &[("en-gb", "JetBrainsMono NF"), ("en-us", "JetBrainsMono Nerd Font")],
                &["JetBrainsMono NF"],
                even,
            ),
            system_font(&[("en-us", "OCR A")], &["OCR A Extended"], even),
            system_font(&[("en-us", "arial")], &["arial"], even),
            system_font(&[], &["No Name"], even),
        ])
    })
    .await;
    assert_eq!(
        list,
        serde_json::json!({ "listed": true, "families": [
            { "name": "arial", "other_names": [], "fixed_width": true },
            { "name": "JetBrainsMono Nerd Font", "other_names": ["JetBrainsMono NF"], "fixed_width": true },
            { "name": "OCR A", "other_names": ["OCR A Extended"], "fixed_width": true },
            { "name": "宋体", "other_names": [], "fixed_width": true },
        ] })
    );
}

#[tokio::test]
async fn a_family_is_fixed_width_only_when_every_plain_character_is_there_and_as_wide() {
    let list = fonts_from(|| {
        let symbols = SystemFont {
            symbol: true,
            ..system_font(&[("en-us", "Pictures")], &[], even)
        };
        Ok(vec![
            system_font(&[("en-us", "One wide")], &[], |c| {
                Some(if c == 'm' { 900 } else { 600 })
            }),
            system_font(&[("en-us", "No tilde")], &[], |c| (c != '~').then_some(600)),
            system_font(&[("en-us", "No width")], &[], |_| Some(0)),
            symbols,
            system_font(&[("en-us", "Plain")], &[], even),
        ])
    })
    .await;
    let fixed: Vec<(&str, bool)> = list["families"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["name"].as_str().unwrap(), f["fixed_width"].as_bool().unwrap()))
        .collect();
    assert_eq!(
        fixed,
        [
            ("No tilde", false),
            ("No width", false),
            ("One wide", false),
            ("Pictures", false),
            ("Plain", true),
        ]
    );
}

#[tokio::test]
async fn a_font_installed_while_marshell_runs_is_in_the_next_answer() {
    static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let state =
        AppState::new(TOKEN.into(), PORT, vec![ORIGIN.into()], temp_home(), Vec::new()).with_font_reader(|| {
            let mut fonts = vec![system_font(&[("en-us", "Old")], &[], even)];
            if READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0 {
                fonts.push(system_font(&[("en-us", "Newly installed")], &[], even));
            }
            Ok(fonts)
        });
    let app = router(state);
    let mut counts = Vec::new();
    for _ in 0..2 {
        let res = app.clone().oneshot(api("GET", "/v1/fonts", None)).await.unwrap();
        counts.push(json_body(res).await["families"].as_array().unwrap().len());
    }
    assert_eq!(counts, [1, 2]);
}

#[tokio::test]
async fn a_font_listing_that_fails_says_so_and_nothing_else_breaks() {
    for reader in [
        (|| Err("DirectWrite is gone".to_string())) as marshell_core::fonts::FontReader,
        || panic!("the reader panics"),
    ] {
        assert_eq!(
            fonts_from(reader).await,
            serde_json::json!({ "listed": false, "families": [] })
        );
    }
}

#[tokio::test]
async fn a_settings_save_keeps_the_font_mark_until_it_names_a_font() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("settings.json"), r#"{"version":1}"#).unwrap();
    let app = app_in(home.path());
    let get = |app: axum::Router| async { json_body(app.oneshot(settings_request("GET", None)).await.unwrap()).await };
    let put = |app: axum::Router, body: serde_json::Value| async {
        let res = app.oneshot(settings_request("PUT", Some(body))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        json_body(res).await
    };
    let mut settings = get(app.clone()).await;
    assert_eq!(settings["font_was_matching"], true);

    // A save of something else, from a window that leaves the field out.
    settings.as_object_mut().unwrap().remove("font_was_matching");
    settings["appearance"]["theme"] = "dark".into();
    assert_eq!(put(app.clone(), settings.clone()).await["font_was_matching"], true);
    // The next run finds it again.
    assert_eq!(get(app_in(home.path())).await["font_was_matching"], true);

    settings["appearance"]["terminal_font"]["family"] = "JetBrains Mono".into();
    settings["font_was_matching"] = true.into();
    let saved = put(app.clone(), settings.clone()).await;
    assert!(saved.get("font_was_matching").is_none(), "{saved}");
    assert!(get(app.clone()).await.get("font_was_matching").is_none());

    // No save brings it back.
    settings["appearance"]["terminal_font"]["family"] = serde_json::Value::Null;
    let saved = put(app, settings).await;
    assert!(saved.get("font_was_matching").is_none(), "{saved}");
    assert!(get(app_in(home.path())).await.get("font_was_matching").is_none());
}

#[tokio::test]
async fn settings_put_then_get_returns_it() {
    let home = tempfile::tempdir().unwrap();
    let app = app_in(home.path());
    let body = serde_json::json!({ "appearance": { "theme": "dark", "text_size": "large" }, "close_to_tray": false });
    let res = app.clone().oneshot(settings_request("PUT", Some(body))).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let after = json_body(app.oneshot(settings_request("GET", None)).await.unwrap()).await;
    assert_eq!(after["appearance"]["theme"], "dark");
    assert_eq!(after["appearance"]["text_size"], "large");
    assert_eq!(after["close_to_tray"], false);
    // Fields the body left out come back as their defaults.
    assert_eq!(after["appearance"]["terminal_theme"], "follow-app");
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.path().join("settings.json")).unwrap()).unwrap();
    assert_eq!(saved["version"], 1);
    assert_eq!(saved["close_to_tray"], false);
}

#[tokio::test]
async fn paused_starts_false_and_round_trips() {
    let (app, state) = sessions_app_and_state();
    assert!(!state.notify_paused());
    let res = app
        .clone()
        .oneshot(api("GET", "/v1/notify/paused", None))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await, serde_json::json!({ "paused": false }));
    for paused in [true, false] {
        let req = api(
            "PUT",
            "/v1/notify/paused",
            Some(serde_json::json!({ "paused": paused })),
        );
        assert_eq!(status_of(&app, req).await, StatusCode::NO_CONTENT);
        assert_eq!(state.notify_paused(), paused);
        let res = app
            .clone()
            .oneshot(api("GET", "/v1/notify/paused", None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(json_body(res).await, serde_json::json!({ "paused": paused }));
    }
}

#[tokio::test]
async fn paused_routes_need_the_token() {
    let app = app();
    for method in ["GET", "PUT"] {
        let mut req = api(method, "/v1/notify/paused", Some(serde_json::json!({ "paused": true })));
        req.headers_mut().remove(header::AUTHORIZATION);
        assert_eq!(status_of(&app, req).await, StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn paused_routes_reject_an_untrusted_origin() {
    let app = app();
    for method in ["GET", "PUT"] {
        let mut req = api(method, "/v1/notify/paused", Some(serde_json::json!({ "paused": true })));
        req.headers_mut()
            .insert(header::ORIGIN, "https://untrusted.example".parse().unwrap());
        assert_eq!(status_of(&app, req).await, StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn a_paused_body_that_is_not_a_bool_is_rejected() {
    let (app, state) = sessions_app_and_state();
    for body in [
        serde_json::json!({ "paused": "true" }),
        serde_json::json!({ "paused": null }),
        serde_json::json!({}),
    ] {
        let status = status_of(&app, api("PUT", "/v1/notify/paused", Some(body))).await;
        assert!(matches!(
            status,
            StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY
        ));
        assert!(!state.notify_paused());
    }
}

fn get(path: &str) -> axum::http::request::Builder {
    Request::builder()
        .uri(path)
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
}

#[tokio::test]
async fn health_requires_token() {
    let res = app()
        .oneshot(get("/v1/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn health_with_token_is_ok() {
    let req = get("/v1/health")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let res = app().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

/// What a request with (`bearer`) or without the token is answered: the status, the headers and the body.
async fn answer(
    app: &axum::Router,
    method: &str,
    path: &str,
    bearer: bool,
) -> (StatusCode, header::HeaderMap, axum::body::Bytes) {
    let mut req = get(path)
        .method(method)
        .header(header::CONTENT_TYPE, "application/json");
    if bearer {
        req = req.header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
    }
    let res = app.clone().oneshot(req.body(Body::from("{}")).unwrap()).await.unwrap();
    let (parts, body) = res.into_parts();
    let body = axum::body::to_bytes(body, 1 << 20).await.unwrap();
    (parts.status, parts.headers, body)
}

// The Doctor is gone (#571), and its routes went without a stub.
#[tokio::test]
async fn the_doctors_old_routes_answer_as_any_unknown_route_does() {
    const OLD: [(&str, &[&str]); 7] = [
        ("/v1/doctor/run", &["POST"]),
        ("/v1/doctor/cli", &["POST"]),
        ("/v1/doctor/measure", &["POST"]),
        ("/v1/doctor/report", &["GET"]),
        ("/v1/doctor/fix", &["POST"]),
        ("/v1/doctor/fix/apply", &["POST"]),
        ("/v1/doctor/undo", &["GET", "POST"]),
    ];
    const UNKNOWN: &str = "/v1/no-such-route";
    let app = app();
    // First a method none of them ever took: a core that still has the routes answers 405 here and the test ends, before
    // a request below could start a check of this PC's own harnesses.
    let unknown = answer(&app, "DELETE", UNKNOWN, true).await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
    let mut known = Vec::new();
    for (path, _) in OLD {
        let got = answer(&app, "DELETE", path, true).await;
        if got != unknown {
            known.push((path, got.0));
        }
    }
    assert!(known.is_empty(), "the core still knows {known:?}");

    for (path, methods) in OLD {
        for method in methods {
            for bearer in [true, false] {
                let unknown = answer(&app, method, UNKNOWN, bearer).await;
                let want = if bearer {
                    StatusCode::NOT_FOUND
                } else {
                    StatusCode::UNAUTHORIZED
                };
                assert_eq!(unknown.0, want);
                assert_eq!(
                    answer(&app, method, path, bearer).await,
                    unknown,
                    "{method} {path}, bearer: {bearer}"
                );
            }
        }
    }
}

#[tokio::test]
async fn wrong_host_is_forbidden_even_with_token() {
    let req = Request::builder()
        .uri("/v1/health")
        .header(header::HOST, "evil.example:5555")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(app().oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn foreign_origin_is_forbidden() {
    let req = get("/v1/health")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::ORIGIN, "https://evil.example")
        .body(Body::empty())
        .unwrap();
    assert_eq!(app().oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn token_in_websocket_subprotocol_is_accepted() {
    let req = get("/v1/health")
        .header(header::SEC_WEBSOCKET_PROTOCOL, format!("marshell.v1, token.{TOKEN}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(app().oneshot(req).await.unwrap().status(), StatusCode::OK);
}

#[tokio::test]
async fn cors_preflight_from_allowed_origin() {
    let req = get("/v1/health")
        .method("OPTIONS")
        .header(header::ORIGIN, ORIGIN)
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
        .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "authorization,content-type")
        .body(Body::empty())
        .unwrap();
    let res = app().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], ORIGIN);
}

#[tokio::test]
async fn start_writes_endpoint_file_and_serves() {
    let home = tempfile::tempdir().unwrap();
    let core = marshell_core::server::start(marshell_core::server::CoreConfig {
        home: home.path().to_path_buf(),
        allowed_origins: vec![],
        programs_dir: None,
        notify: None,
        focus: None,
        notify_paused: Default::default(),
        window_hidden: Default::default(),
        in_front: None,
        import: None,
        default_folder: None,
        dev_build: false,
        dev_scratch_home: false,
    })
    .await
    .unwrap();
    let ep: marshell_protocol::api::Endpoint =
        serde_json::from_slice(&std::fs::read(home.path().join("run/endpoint.json")).unwrap()).unwrap();
    assert_eq!(ep.port, core.endpoint.port);
    let url = format!("http://127.0.0.1:{}/v1/health", ep.port);
    let token = ep.token.clone();
    let status = tokio::task::spawn_blocking(move || {
        ureq::get(&url)
            .header("Authorization", &format!("Bearer {token}"))
            .call()
            .unwrap()
            .status()
    })
    .await
    .unwrap();
    assert_eq!(status, 200);
    core.shutdown();
}

async fn start_core(home: &std::path::Path) -> marshell_core::server::RunningCore {
    marshell_core::server::start(marshell_core::server::CoreConfig {
        home: home.to_path_buf(),
        allowed_origins: vec![],
        programs_dir: None,
        notify: None,
        focus: None,
        notify_paused: Default::default(),
        window_hidden: Default::default(),
        in_front: None,
        import: None,
        default_folder: None,
        dev_build: false,
        dev_scratch_home: false,
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn endpoint_file_names_the_core_process() {
    let home = tempfile::tempdir().unwrap();
    let core = start_core(home.path()).await;
    let raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.path().join("run/endpoint.json")).unwrap()).unwrap();
    assert_eq!(raw["pid"], std::process::id());
    core.shutdown();
}

#[tokio::test]
async fn shutdown_deletes_the_endpoint_file() {
    let home = tempfile::tempdir().unwrap();
    let core = start_core(home.path()).await;
    let file = home.path().join("run/endpoint.json");
    assert!(file.exists());
    core.shutdown();
    assert!(!file.exists());
}

#[tokio::test]
async fn shutdown_keeps_the_endpoint_file_of_a_newer_core() {
    let home = tempfile::tempdir().unwrap();
    let old = start_core(home.path()).await;
    let newer = start_core(home.path()).await;
    old.shutdown();
    let raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.path().join("run/endpoint.json")).unwrap()).unwrap();
    assert_eq!(raw["token"], newer.endpoint.token);
    newer.shutdown();
    assert!(!home.path().join("run/endpoint.json").exists());
}

#[tokio::test]
async fn bad_bearer_token_is_unauthorized() {
    let req = get("/v1/health")
        .header(header::AUTHORIZATION, "Bearer nope")
        .body(Body::empty())
        .unwrap();
    assert_eq!(app().oneshot(req).await.unwrap().status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn bad_subprotocol_token_is_unauthorized() {
    let req = get("/v1/health")
        .header(header::SEC_WEBSOCKET_PROTOCOL, "marshell.v1, token.nope")
        .body(Body::empty())
        .unwrap();
    assert_eq!(app().oneshot(req).await.unwrap().status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn empty_subprotocol_token_is_unauthorized() {
    let req = get("/v1/health")
        .header(header::SEC_WEBSOCKET_PROTOCOL, "marshell.v1, token.")
        .body(Body::empty())
        .unwrap();
    assert_eq!(app().oneshot(req).await.unwrap().status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn allowed_origin_with_token_is_ok() {
    let req = get("/v1/health")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::ORIGIN, ORIGIN)
        .body(Body::empty())
        .unwrap();
    assert_eq!(app().oneshot(req).await.unwrap().status(), StatusCode::OK);
}

#[tokio::test]
async fn missing_host_is_forbidden() {
    let req = Request::builder()
        .uri("/v1/health")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(app().oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn duplicate_host_is_forbidden() {
    let req = get("/v1/health")
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(app().oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn preflight_with_wrong_host_is_forbidden() {
    let req = Request::builder()
        .uri("/v1/health")
        .method("OPTIONS")
        .header(header::HOST, "evil.example:5555")
        .header(header::ORIGIN, ORIGIN)
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
        .body(Body::empty())
        .unwrap();
    assert_eq!(app().oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);
}

/// `CommandBuilder::from_argv` indexes `argv[0]`, so an empty argv must be refused before spawning.
#[tokio::test]
async fn empty_shell_argv_is_a_bad_request() {
    let req = get("/v1/sessions")
        .method("POST")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"shell":[],"cols":80,"rows":24}"#))
        .unwrap();
    let res = app().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let body = axum::body::to_bytes(res.into_body(), 1024).await.unwrap();
    let text = String::from_utf8_lossy(&body);
    assert!(text.contains("empty"), "body: {text}");
}

// ---- session endpoints ----

/// A profile that starts the fake agent in `sleep` mode, so a session stays open until closed.
fn sleeper_profile() -> marshell_protocol::api::Profile {
    common::tie_children_to_test();
    marshell_protocol::api::Profile {
        id: "sleeper".into(),
        name: "Sleeper".into(),
        command: vec![env!("CARGO_BIN_EXE_fake-agent").into(), "sleep".into()],
        family: marshell_protocol::api::ShellFamily::Posix,
        cwd: None,
        env: Vec::new(),
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    }
}

fn sessions_app() -> axum::Router {
    // Every agent counts as installed, so the test does not depend on this machine's PATH.
    sessions_app_with(|_| true)
}

fn sessions_app_with(agent_on_path: fn(&str) -> bool) -> axum::Router {
    router(
        AppState::new(
            TOKEN.into(),
            PORT,
            vec![ORIGIN.into()],
            temp_home(),
            vec![sleeper_profile()],
        )
        .with_agent_check(agent_on_path)
        .with_codex_version(None),
    )
}

fn fake_argv(args: &[&str]) -> Vec<String> {
    common::tie_children_to_test();
    let mut v = vec![env!("CARGO_BIN_EXE_fake-agent").to_string()];
    v.extend(args.iter().map(|s| s.to_string()));
    v
}

fn api(method: &str, path: &str, body: Option<serde_json::Value>) -> Request<Body> {
    let builder = get(path)
        .method(method)
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
    match body {
        Some(json) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    }
}

/// POST /v1/sessions with the sleeper profile unless `extra` overrides it.
async fn create_session(app: &axum::Router, extra: serde_json::Value) -> (StatusCode, serde_json::Value) {
    let mut body = serde_json::json!({ "cols": 80, "rows": 24, "profile_id": "sleeper" });
    for (k, v) in extra.as_object().unwrap() {
        body[k] = v.clone();
    }
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024).await.unwrap();
    let json = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| serde_json::Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, json)
}

async fn list_sessions(app: &axum::Router) -> serde_json::Value {
    let res = app.clone().oneshot(api("GET", "/v1/sessions", None)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    json_body(res).await
}

async fn status_of(app: &axum::Router, req: Request<Body>) -> StatusCode {
    app.clone().oneshot(req).await.unwrap().status()
}

#[tokio::test]
async fn create_returns_ids_and_lists_session() {
    let app = sessions_app();
    let (s1, a) = create_session(&app, serde_json::json!({})).await;
    let (s2, b) = create_session(&app, serde_json::json!({})).await;
    assert_eq!((s1, s2), (StatusCode::OK, StatusCode::OK));
    assert!(a.get("number").is_none() && b.get("number").is_none());
    assert!(a.get("terminal_id").is_none() && b.get("terminal_id").is_none());
    assert_ne!(a["tab_id"], b["tab_id"]);

    let list = list_sessions(&app).await;
    let rows = list["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["tab_id"], a["tab_id"]);
    assert_eq!(rows[1]["tab_id"], b["tab_id"]);
    assert_eq!(rows[0]["name"], "Sleeper");
    assert_eq!(rows[1]["name"], "Sleeper", "a taken name is left as it is");
    assert_eq!(rows[0]["profile_id"], "sleeper");
    assert_eq!(rows[0]["state"]["kind"], "running");
    assert_eq!(list["closed"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn failed_spawn_leaves_no_row() {
    let app = sessions_app();
    let (status, _) = create_session(&app, serde_json::json!({ "shell": ["definitely-not-a-program-xyz"] })).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(list_sessions(&app).await["sessions"].as_array().unwrap().len(), 0);

    let (status, _) = create_session(&app, serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list_sessions(&app).await["sessions"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn rename_and_reorder() {
    let app = sessions_app();
    let (_, a) = create_session(&app, serde_json::json!({})).await;
    let (_, b) = create_session(&app, serde_json::json!({})).await;
    let (a_id, b_id) = (a["tab_id"].as_str().unwrap(), b["tab_id"].as_str().unwrap());

    let rename = |name: &str| {
        api(
            "PATCH",
            &format!("/v1/sessions/{a_id}"),
            Some(serde_json::json!({ "name": name })),
        )
    };
    assert_eq!(status_of(&app, rename("  api  ")).await, StatusCode::NO_CONTENT);
    assert_eq!(status_of(&app, rename("   ")).await, StatusCode::BAD_REQUEST);
    let unknown = api("PATCH", "/v1/sessions/t_nope", Some(serde_json::json!({ "name": "x" })));
    assert_eq!(status_of(&app, unknown).await, StatusCode::NOT_FOUND);

    let reorder = |ids: &[&str]| {
        api(
            "POST",
            "/v1/sessions/reorder",
            Some(serde_json::json!({ "tab_ids": ids })),
        )
    };
    assert_eq!(status_of(&app, reorder(&[b_id, a_id])).await, StatusCode::NO_CONTENT);
    assert_eq!(status_of(&app, reorder(&[b_id])).await, StatusCode::BAD_REQUEST);
    assert_eq!(status_of(&app, reorder(&[a_id, a_id])).await, StatusCode::BAD_REQUEST);

    let rows = list_sessions(&app).await["sessions"].clone();
    assert_eq!(rows[0]["tab_id"], b["tab_id"]);
    assert_eq!(rows[1]["tab_id"], a["tab_id"]);
    assert_eq!(rows[1]["name"], "api");
}

#[tokio::test]
async fn close_twice_and_unknown_tab_are_204() {
    let app = sessions_app();
    let (_, a) = create_session(&app, serde_json::json!({})).await;
    let path = format!("/v1/sessions/{}", a["tab_id"].as_str().unwrap());
    assert_eq!(
        status_of(&app, api("DELETE", &path, None)).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        status_of(&app, api("DELETE", &path, None)).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        status_of(&app, api("DELETE", "/v1/sessions/t_never", None)).await,
        StatusCode::NO_CONTENT
    );
    let rename = api("PATCH", &path, Some(serde_json::json!({ "name": "x" })));
    assert_eq!(status_of(&app, rename).await, StatusCode::NOT_FOUND);

    let list = list_sessions(&app).await;
    assert_eq!(list["sessions"].as_array().unwrap().len(), 0);
    assert_eq!(list["closed"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn reopen_restores_profile_and_name() {
    let app = sessions_app();
    let (_, a) = create_session(&app, serde_json::json!({})).await;
    let a_id = a["tab_id"].as_str().unwrap();
    let rename = api(
        "PATCH",
        &format!("/v1/sessions/{a_id}"),
        Some(serde_json::json!({ "name": "api" })),
    );
    assert_eq!(status_of(&app, rename).await, StatusCode::NO_CONTENT);
    let close = api("DELETE", &format!("/v1/sessions/{a_id}"), None);
    assert_eq!(status_of(&app, close).await, StatusCode::NO_CONTENT);

    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions/reopen", None))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let reopened = json_body(res).await;
    assert_ne!(reopened["tab_id"], a["tab_id"]);
    // A reopened terminal is a new one, with a tab id of its own.

    let list = list_sessions(&app).await;
    let rows = list["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["tab_id"], reopened["tab_id"]);
    assert_eq!(rows[0]["name"], "api");
    assert_eq!(rows[0]["profile_id"], "sleeper");
    assert_eq!(rows[0]["state"]["kind"], "running");
    assert_eq!(list["closed"].as_array().unwrap().len(), 0);

    // Nothing left to reopen.
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions/reopen", None))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_created_name_follows_the_rename_rules() {
    let app = sessions_app();
    let long = "x".repeat(130);
    let names = ["a\tb\nc\u{202e}d", "  padded  ", long.as_str(), " \t\u{200f} "];
    for n in names {
        let (status, _) = create_session(&app, serde_json::json!({ "name": n })).await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, _) = create_session(&app, serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let list = list_sessions(&app).await;
    let got: Vec<&str> = list["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(got[0], "a b c d");
    assert_eq!(got[1], "padded");
    assert_eq!(got[2], "x".repeat(120));
    // A name with nothing left after normalizing gets the default, as an empty one does.
    // (The second unnamed session only gains its number, because the first holds the name.)
    assert!(!got[3].trim().is_empty() && got[4].starts_with(got[3]));
}

#[tokio::test]
async fn reopen_by_tab_id() {
    let app = sessions_app();
    let (_, a) = create_session(&app, serde_json::json!({ "name": "first" })).await;
    let (_, b) = create_session(&app, serde_json::json!({ "name": "second" })).await;
    for t in [&a, &b] {
        let path = format!("/v1/sessions/{}", t["tab_id"].as_str().unwrap());
        assert_eq!(
            status_of(&app, api("DELETE", &path, None)).await,
            StatusCode::NO_CONTENT
        );
    }
    // The most recent close is b; ask for a.
    let body = serde_json::json!({ "tab_id": a["tab_id"] });
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions/reopen", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let list = list_sessions(&app).await;
    assert_eq!(list["sessions"][0]["name"], "first");
    assert_eq!(list["closed"][0]["tab_id"], b["tab_id"]);
}

#[tokio::test]
async fn exited_session_is_ended_in_snapshot() {
    let app = sessions_app();
    let (status, a) = create_session(&app, serde_json::json!({ "shell": fake_argv(&["exit", "0"]) })).await;
    assert_eq!(status, StatusCode::OK);
    let mut kind = String::new();
    for _ in 0..50 {
        let list = list_sessions(&app).await;
        kind = list["sessions"][0]["state"]["kind"].as_str().unwrap().to_string();
        if kind == "exited" {
            assert_eq!(list["sessions"][0]["state"]["code"], 0);
            assert_eq!(list["sessions"][0]["tab_id"], a["tab_id"]);
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("session never showed as exited, last state: {kind}");
}

#[tokio::test]
async fn unknown_agent_is_400() {
    let app = sessions_app();
    let (status, body) = create_session(&app, serde_json::json!({ "agent": "emacs" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.as_str().unwrap().contains("Unknown agent"), "body: {body}");
    assert_eq!(list_sessions(&app).await["sessions"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn missing_agent_binary_is_400_and_takes_no_id() {
    // Only codex is "installed".
    let app = sessions_app_with(|command| command == "codex");
    let (status, body) = create_session(&app, serde_json::json!({ "agent": "claude" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body.as_str().unwrap(), "Claude Code isn't installed or isn't on PATH.");
    assert_eq!(list_sessions(&app).await["sessions"].as_array().unwrap().len(), 0);

    let (status, _) = create_session(&app, serde_json::json!({ "agent": "codex" })).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn unknown_profile_is_400() {
    let app = sessions_app();
    let (status, body) = create_session(&app, serde_json::json!({ "profile_id": "nope" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.as_str().unwrap().contains("Unknown profile"), "body: {body}");
}

#[tokio::test]
async fn agent_session_is_named_after_the_agent() {
    let app = sessions_app();
    // The sleeper profile is POSIX family, so this runs `fake-agent sleep -c "claude; ..."`.
    // The fake agent ignores its args and sleeps, so the session starts: that is all we check.
    let (status, _) = create_session(&app, serde_json::json!({ "agent": "claude" })).await;
    assert_eq!(status, StatusCode::OK);
    let list = list_sessions(&app).await;
    assert_eq!(list["sessions"][0]["name"], "Claude Code");
    assert_eq!(list["sessions"][0]["agent"], "claude");
}

/// PUT /v1/profiles with the detected profiles plus `extra` custom ones.
async fn put_profiles(app: &axum::Router, extra: Vec<serde_json::Value>) {
    let res = app.clone().oneshot(profiles_request("GET", None)).await.unwrap();
    let mut doc = json_body(res).await;
    doc["profiles"] = serde_json::Value::Array(
        doc["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["detected"] == true)
            .cloned()
            .chain(extra)
            .collect(),
    );
    let res = app.clone().oneshot(profiles_request("PUT", Some(doc))).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

fn temp_profile() -> serde_json::Value {
    serde_json::json!({
        "id": "temp", "name": "Temp", "command": fake_argv(&["sleep"]),
        "family": "posix", "cwd": null, "env": [], "detected": false
    })
}

#[tokio::test]
async fn failed_reopen_keeps_the_closed_entry() {
    let home = tempfile::tempdir().unwrap();
    let app = router(AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.path().to_path_buf(),
        vec![sleeper_profile()],
    ));
    put_profiles(&app, vec![temp_profile()]).await;
    let (status, a) = create_session(&app, serde_json::json!({ "profile_id": "temp" })).await;
    assert_eq!(status, StatusCode::OK);
    let path = format!("/v1/sessions/{}", a["tab_id"].as_str().unwrap());
    assert_eq!(
        status_of(&app, api("DELETE", &path, None)).await,
        StatusCode::NO_CONTENT
    );

    // The profile goes away, so the reopen cannot start.
    put_profiles(&app, vec![]).await;
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions/reopen", None))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    let list = list_sessions(&app).await;
    assert_eq!(list["sessions"].as_array().unwrap().len(), 0);
    let closed = list["closed"].as_array().unwrap();
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0]["tab_id"], a["tab_id"]);

    // With the profile back, the same entry reopens.
    put_profiles(&app, vec![temp_profile()]).await;
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions/reopen", None))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(list_sessions(&app).await["closed"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn created_session_records_its_folder_as_a_project() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let app = router(AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.path().to_path_buf(),
        vec![sleeper_profile()],
    ));

    // Nothing yet.
    let res = app.clone().oneshot(api("GET", "/v1/projects", None)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await, serde_json::json!([]));

    let cwd = project.path().to_string_lossy().into_owned();
    let (status, _) = create_session(&app, serde_json::json!({ "cwd": cwd })).await;
    assert_eq!(status, StatusCode::OK);
    // A session with no cwd runs in the user's home, which is not a project.
    let (status, _) = create_session(&app, serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK);

    let res = app.clone().oneshot(api("GET", "/v1/projects", None)).await.unwrap();
    let projects = json_body(res).await;
    let rows = projects.as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["path"], cwd);
    assert_eq!(
        rows[0]["name"],
        project.path().file_name().unwrap().to_string_lossy().as_ref()
    );
    assert!(rows[0]["branch"].is_null());
}

/// #699: a tab is recorded nowhere, however much it prints, and there is no route to ask for a recording.
#[tokio::test]
async fn a_tab_writes_no_recording_and_no_route_names_one() {
    let home = tempfile::tempdir().unwrap();
    let state = AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.path().to_path_buf(),
        vec![sleeper_profile()],
    );
    let app = router(state.clone());
    let (status, created) =
        create_session(&app, serde_json::json!({ "shell": fake_argv(&["emit", "on-screen"]) })).await;
    assert_eq!(status, StatusCode::OK);
    let tab = created["tab_id"].as_str().unwrap();
    let session = state.session(tab).unwrap();
    let started = std::time::Instant::now();
    while !session.peek(24).join("\n").contains("on-screen") {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "the tab showed nothing"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(!home.path().join("history").join("recordings").exists());

    // The other routes of the tab answer; this one is no route.
    let peek = format!("/v1/sessions/{tab}/peek?lines=1");
    assert_eq!(status_of(&app, api("GET", &peek, None)).await, StatusCode::OK);
    let recording = format!("/v1/sessions/{tab}/recording");
    assert_eq!(
        status_of(&app, api("GET", &recording, None)).await,
        StatusCode::NOT_FOUND
    );
    session.force_kill();
}

#[tokio::test]
async fn peek_route_404_for_unknown_tab() {
    let home = tempfile::tempdir().unwrap();
    let app = app_in(home.path());
    let res = app
        .oneshot(api("GET", "/v1/sessions/no-such-tab/peek?lines=30", None))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let bytes = axum::body::to_bytes(res.into_body(), 1024).await.unwrap();
    assert_eq!(String::from_utf8_lossy(&bytes), "No such terminal.");
}

#[tokio::test]
async fn peek_route_without_token_is_401() {
    let home = tempfile::tempdir().unwrap();
    let req = get("/v1/sessions/no-such-tab/peek?lines=30")
        .body(Body::empty())
        .unwrap();
    let res = app_in(home.path()).oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

/// A sessions app whose state the test keeps, to watch what the core broadcasts.
fn sessions_app_and_state() -> (axum::Router, AppState) {
    let state = AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        temp_home(),
        vec![sleeper_profile()],
    )
    .with_agent_check(|_| true);
    (router(state.clone()), state)
}

fn muted_request(tab: &str, muted: bool) -> Request<Body> {
    api(
        "PUT",
        &format!("/v1/sessions/{tab}/muted"),
        Some(serde_json::json!({ "muted": muted })),
    )
}

#[tokio::test]
async fn mute_round_trips_through_the_session_list() {
    let (app, state) = sessions_app_and_state();
    let (_, a) = create_session(&app, serde_json::json!({})).await;
    let tab = a["tab_id"].as_str().unwrap();
    assert_eq!(list_sessions(&app).await["sessions"][0]["muted"], false);

    assert_eq!(status_of(&app, muted_request(tab, true)).await, StatusCode::NO_CONTENT);
    assert_eq!(list_sessions(&app).await["sessions"][0]["muted"], true);

    // The tab's current project is found beside its start (#524): only once it has it does nothing else change it.
    let started = std::time::Instant::now();
    while list_sessions(&app).await["sessions"][0]
        .get("current_project")
        .is_none()
    {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "the tab never named its project"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    // The same value again changes nothing, so subscribers hear nothing.
    let mut changes = state.registry().subscribe();
    changes.borrow_and_update();
    assert_eq!(status_of(&app, muted_request(tab, true)).await, StatusCode::NO_CONTENT);
    assert!(!changes.has_changed().unwrap());

    assert_eq!(status_of(&app, muted_request(tab, false)).await, StatusCode::NO_CONTENT);
    assert!(changes.has_changed().unwrap());
    assert_eq!(list_sessions(&app).await["sessions"][0]["muted"], false);
}

#[tokio::test]
async fn mute_of_an_unknown_tab_is_404() {
    let app = sessions_app();
    assert_eq!(
        status_of(&app, muted_request("t_nope", true)).await,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn mute_and_view_routes_need_the_token() {
    let app = sessions_app();
    let body = |json: serde_json::Value| Body::from(json.to_string());
    let mute = get("/v1/sessions/t_nope/muted")
        .method("PUT")
        .header(header::CONTENT_TYPE, "application/json")
        .body(body(serde_json::json!({ "muted": true })))
        .unwrap();
    assert_eq!(status_of(&app, mute).await, StatusCode::UNAUTHORIZED);
    let view = get("/v1/ui/view")
        .method("PUT")
        .header(header::CONTENT_TYPE, "application/json")
        .body(body(serde_json::json!({ "window_focused": true, "visible_tabs": [] })))
        .unwrap();
    assert_eq!(status_of(&app, view).await, StatusCode::UNAUTHORIZED);
}

fn view_request(body: serde_json::Value) -> Request<Body> {
    api("PUT", "/v1/ui/view", Some(body))
}

#[tokio::test]
async fn ui_view_put_is_visible_through_the_state() {
    let (app, state) = sessions_app_and_state();
    let view = state.view();
    assert_eq!(
        *view.borrow(),
        marshell_protocol::api::UiView {
            window_focused: false,
            visible_tabs: vec![],
            main_tab: None
        }
    );
    let body = serde_json::json!({ "window_focused": true, "visible_tabs": ["a", "b"] });
    assert_eq!(status_of(&app, view_request(body)).await, StatusCode::NO_CONTENT);
    assert!(view.has_changed().unwrap());
    assert_eq!(
        *view.borrow(),
        marshell_protocol::api::UiView {
            window_focused: true,
            visible_tabs: vec!["a".into(), "b".into()],
            main_tab: None
        }
    );
}

#[tokio::test]
async fn ui_view_rejects_too_many_tabs_and_a_large_body() {
    let (app, state) = sessions_app_and_state();
    let tabs = |n: usize| (0..n).map(|i| format!("t{i}")).collect::<Vec<_>>();
    let ok = serde_json::json!({ "window_focused": true, "visible_tabs": tabs(16) });
    assert_eq!(status_of(&app, view_request(ok)).await, StatusCode::NO_CONTENT);
    let many = serde_json::json!({ "window_focused": false, "visible_tabs": tabs(17) });
    assert_eq!(status_of(&app, view_request(many)).await, StatusCode::BAD_REQUEST);
    // 16 ids of 300 characters is over 4 KiB.
    let long = serde_json::json!({ "window_focused": false, "visible_tabs": vec!["x".repeat(300); 16] });
    assert_eq!(status_of(&app, view_request(long)).await, StatusCode::BAD_REQUEST);
    let junk = serde_json::json!({ "window_focused": "yes" });
    assert_eq!(status_of(&app, view_request(junk)).await, StatusCode::BAD_REQUEST);
    // The rejected bodies left the accepted view alone.
    assert_eq!(state.view().borrow().visible_tabs.len(), 16);
}
