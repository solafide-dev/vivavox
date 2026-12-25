//! The VivaVox desktop app: runs the same recorder and API as `vivavox --headless`,
//! and shows the same web page in a window, with a tray icon.

use std::sync::Arc;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::ManagerExt;
use vivavox_core::recorder::{Event, Recorder};
use vivavox_core::SourceKind;

struct AppState {
    recorder: Arc<Recorder>,
}

// A window hidden in the tray still runs its page. The page is told, so it stops
// listening to the input for the level meter while nobody can see it.
const PAGE_STARTS_HIDDEN: &str = "window.__vivavoxHidden = true;";
const PAGE_HIDDEN: &str = "window.vivavoxShown && window.vivavoxShown(false);";
const PAGE_SHOWN: &str = "window.vivavoxShown && window.vivavoxShown(true);";

fn show_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.eval(PAGE_SHOWN);
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// The URL the window loads: the API address, using loopback when bound to all interfaces.
fn page_url(bind: &str, token: &str) -> String {
    let addr: std::net::SocketAddr = bind
        .parse()
        .unwrap_or_else(|_| "127.0.0.1:5111".parse().unwrap());
    let host = match addr.ip() {
        std::net::IpAddr::V4(ip) if ip.is_unspecified() => "127.0.0.1".to_string(),
        std::net::IpAddr::V6(ip) if ip.is_unspecified() => "[::1]".to_string(),
        std::net::IpAddr::V4(ip) => ip.to_string(),
        std::net::IpAddr::V6(ip) => format!("[{ip}]"),
    };
    if token.is_empty() {
        format!("http://{host}:{}/", addr.port())
    } else {
        format!("http://{host}:{}/?token={token}", addr.port())
    }
}

async fn wait_for_server(bind: &str) {
    let addr: std::net::SocketAddr = bind
        .parse()
        .unwrap_or_else(|_| "127.0.0.1:5111".parse().unwrap());
    let target = if addr.ip().is_unspecified() {
        std::net::SocketAddr::new(
            if addr.is_ipv6() {
                std::net::Ipv6Addr::LOCALHOST.into()
            } else {
                std::net::Ipv4Addr::LOCALHOST.into()
            },
            addr.port(),
        )
    } else {
        addr
    };
    for _ in 0..100 {
        if tokio::net::TcpStream::connect(target).await.is_ok() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// Makes "open at sign-in" on this computer match the setting.
fn sync_autostart(app: &tauri::AppHandle, want: bool) {
    let auto = app.autolaunch();
    // Asking fails on some systems when it was never set; treat that as off.
    let is = auto.is_enabled().unwrap_or(false);
    if is == want {
        return;
    }
    let done = if want { auto.enable() } else { auto.disable() };
    if let Err(e) = done {
        eprintln!("could not change opening at sign-in: {e}");
    }
}

pub fn run() {
    let kind = if std::env::var("VIVAVOX_FAKE_AUDIO").is_ok() {
        SourceKind::Fake
    } else {
        SourceKind::Device
    };
    let config_arg = std::env::args()
        .skip_while(|a| a != "--config")
        .nth(1)
        .map(std::path::PathBuf::from);
    let (recorder, config_path) = match vivavox_core::build(config_arg, kind) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("VivaVox cannot start: {e:#}");
            std::process::exit(1);
        }
    };
    eprintln!("config: {}", config_path.display());
    recorder.set_desktop(true);
    // Opened at sign-in: stay in the tray until asked for.
    let hidden = std::env::args().any(|a| a == "--hidden");

    tauri::Builder::default()
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .arg("--hidden")
                .build(),
        )
        .manage(AppState {
            recorder: recorder.clone(),
        })
        .setup(move |app| {
            let rec = recorder.clone();
            let bind = rec.config().bind;
            tauri::async_runtime::spawn(async move {
                if let Err(e) = vivavox_core::api::serve(rec).await {
                    eprintln!("{e:#}");
                }
            });
            tauri::async_runtime::block_on(wait_for_server(&bind));

            let cfg = recorder.config();
            let url = page_url(&cfg.bind, &cfg.token);
            let win = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url.parse()?))
                .title("VivaVox")
                .inner_size(900.0, 680.0)
                .min_inner_size(420.0, 500.0)
                .visible(!hidden)
                .initialization_script(if hidden { PAGE_STARTS_HIDDEN } else { "" })
                .build()?;
            // Closing the window hides it; recording carries on. Quit from the tray.
            let w = win.clone();
            win.on_window_event(move |e| {
                if let WindowEvent::CloseRequested { api, .. } = e {
                    api.prevent_close();
                    let _ = w.hide();
                    let _ = w.eval(PAGE_HIDDEN);
                }
            });

            let open = MenuItem::with_id(app, "open", "Open VivaVox", true, None::<&str>)?;
            let start = MenuItem::with_id(app, "start", "Start recording", true, None::<&str>)?;
            let stop = MenuItem::with_id(app, "stop", "Stop recording", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &start, &stop, &quit])?;
            let mut tray = TrayIconBuilder::with_id("main")
                .menu(&menu)
                .tooltip("VivaVox")
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| {
                    let rec = app.state::<AppState>().recorder.clone();
                    match event.id.as_ref() {
                        "open" => show_main(app),
                        "start" => {
                            tauri::async_runtime::spawn(async move {
                                if let Err(e) = rec.start().await {
                                    eprintln!("start failed: {e:#}");
                                }
                            });
                        }
                        "stop" => {
                            tauri::async_runtime::spawn(async move {
                                let _ = rec.stop().await;
                            });
                        }
                        "quit" => {
                            let rec2 = rec.clone();
                            tauri::async_runtime::spawn(async move {
                                if rec2.is_recording() {
                                    let _ = rec2
                                        .stop_with(vivavox_core::recorder::StopReason::Shutdown)
                                        .await;
                                }
                                std::process::exit(0);
                            });
                        }
                        _ => {}
                    }
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            let tray = tray.build(app)?;

            // Keep the tray and the sign-in setting in step with the recorder.
            sync_autostart(app.handle(), cfg.start_at_login);
            let idle_icon = app
                .default_window_icon()
                .map(|i| tauri::image::Image::new_owned(i.rgba().to_vec(), i.width(), i.height()));
            let recording_icon =
                tauri::image::Image::from_bytes(include_bytes!("../icons/tray-recording.png"))?;
            let rec = recorder.clone();
            let handle = app.handle().clone();
            let show = move |recording: bool| {
                let _ = start.set_enabled(!recording);
                let _ = stop.set_enabled(recording);
                let _ = tray.set_tooltip(Some(if recording {
                    "VivaVox: recording"
                } else {
                    "VivaVox"
                }));
                let _ = tray.set_icon(if recording {
                    Some(recording_icon.clone())
                } else {
                    idle_icon.clone()
                });
            };
            show(rec.is_recording());
            let mut events = rec.subscribe();
            tauri::async_runtime::spawn(async move {
                let mut was = rec.is_recording();
                loop {
                    match events.recv().await {
                        Ok(Event::Config) => sync_autostart(&handle, rec.config().start_at_login),
                        Ok(Event::State { status }) if status.recording != was => {
                            was = status.recording;
                            // The tray belongs to the main thread.
                            let show = show.clone();
                            let _ = handle.run_on_main_thread(move || show(was));
                        }
                        Ok(_) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(_) => break,
                    }
                }
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running VivaVox");
}
