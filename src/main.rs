#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod audio;
mod audio_file;
mod autostart;
mod coordinator;
mod engine;
mod history;
mod hotkey;
mod local_cleanup;
mod models;
mod overlay;
mod paste;
mod paths;
mod platform_window;
mod secrets;
mod settings;
mod single_instance;
mod text_cleanup;
mod tray;
mod updater;

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use tracing_subscriber::EnvFilter;
use wry::{WebContext, WebView, WebViewBuilder};

use crate::coordinator::{Coordinator, CoordinatorCmd, UserEvent};
use crate::hotkey::HotkeyEvent;
use crate::paths::AppPaths;
use crate::platform_window::{
    apply_dark_mode, begin_window_drag, install_capture_menu_guard, show_and_focus,
};
use crate::settings::{Settings, ThemeMode};
use crate::single_instance::SingleInstanceGuard;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let launch_hidden_flag = args.iter().any(|a| a == "--hidden");
    let launch_show_flag = args.iter().any(|a| a == "--show");

    let mut guard = match SingleInstanceGuard::acquire() {
        Ok(g) => g,
        Err(existing_token) => {
            if !launch_hidden_flag {
                SingleInstanceGuard::notify_existing_instance(existing_token);
            }
            return;
        }
    };

    let paths = AppPaths::resolve();
    let (boot_settings, _) = Settings::load_or_default(&paths);
    let _ = paths.ensure_dirs(&boot_settings.models_dir);

    let file_appender = tracing_appender::rolling::daily(&paths.logs_dir, "hush.log");
    let (non_blocking, _log_guard) = tracing_appender::non_blocking(file_appender);
    let filter = EnvFilter::try_new(boot_settings.log_level.as_filter_str())
        .unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_writer(non_blocking)
        .with_env_filter(filter)
        .with_ansi(false)
        .try_init();

    // Initialize ggml/transcribe.cpp dynamic backends ONCE on main thread before spawning workers.
    if let Err(err) = transcribe_engine::init_backends_default() {
        tracing::error!("transcribe.cpp backend initialization failed: {err}");
    }

    let start_hidden = if !boot_settings.onboarding_completed && !launch_hidden_flag {
        false
    } else {
        !launch_show_flag && (launch_hidden_flag || boot_settings.start_hidden)
    };

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let window = WindowBuilder::new()
        .with_title("Hush")
        .with_decorations(false)
        .with_inner_size(LogicalSize::new(900.0, 640.0))
        .with_min_inner_size(LogicalSize::new(760.0, 520.0))
        .with_visible(!start_hidden)
        .build(&event_loop)
        .expect("create Hush main window");

    let is_dark = boot_settings.theme != ThemeMode::Light;
    apply_dark_mode(&window, is_dark);
    install_capture_menu_guard(&window);

    guard.install_listener(&window, proxy.clone());

    let mut web_context = WebContext::new(Some(paths.webview_dir.clone()));
    let ipc_proxy = proxy.clone();
    let (ipc_tx, ipc_rx) = std::sync::mpsc::channel::<String>();

    #[cfg(target_os = "windows")]
    let app_url = "http://hush.localhost/";
    #[cfg(not(target_os = "windows"))]
    let app_url = "hush://localhost/";

    let builder = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_custom_protocol("hush".to_string(), |_id, request| {
            assets::handle_protocol(request, "/index.html")
        })
        .with_hotkeys_zoom(false)
        .with_navigation_handler(|uri| {
            uri.starts_with("http://hush.localhost/")
                || uri.starts_with("https://hush.localhost/")
                || uri == "http://hush.localhost"
                || uri == "https://hush.localhost"
                || uri.starts_with("hush://localhost/")
                || uri == "hush://localhost"
        })
        .with_ipc_handler(move |req| {
            let body = req.body().to_string();
            let _ = ipc_tx.send(body);
            let _ = ipc_proxy.send_event(UserEvent::Wake);
        })
        .with_url(app_url);

    #[cfg(not(target_os = "linux"))]
    let webview = builder.build(&window).expect("create WebView for Hush");

    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window.default_vbox().expect("GTK default vbox");
        builder
            .build_gtk(vbox)
            .expect("create WebKitGTK WebView for Hush")
    };

    let mut coordinator = Coordinator::new(proxy.clone());

    event_loop.run(move |event, _, control_flow| {
        let _guard_keepalive = &guard;
        *control_flow = ControlFlow::Wait;

        let mut need_snapshot = false;

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                window.set_visible(false);
            }
            #[cfg(target_os = "macos")]
            Event::Reopen { .. } => {
                show_and_focus(&window);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::ShowWindow) | Event::UserEvent(UserEvent::TrayClick) => {
                show_and_focus(&window);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::Quit) => {
                coordinator.shutdown();
                *control_flow = ControlFlow::Exit;
                return;
            }
            Event::UserEvent(UserEvent::Hotkey(hk)) => {
                let is_preview = matches!(hk, HotkeyEvent::CapturePreview { .. });
                if let Some(json) = coordinator.handle_hotkey(hk) {
                    push_json_to_webview(&webview, &json);
                }
                if !is_preview {
                    need_snapshot = true;
                }
            }
            Event::UserEvent(UserEvent::TrayMenu(id)) => {
                match coordinator.handle_tray_action(&id) {
                    CoordinatorCmd::OpenSettings => {
                        show_and_focus(&window);
                        need_snapshot = true;
                    }
                    CoordinatorCmd::QuitRequested => {
                        coordinator.shutdown();
                        *control_flow = ControlFlow::Exit;
                        return;
                    }
                    CoordinatorCmd::PushSnapshot => {
                        need_snapshot = true;
                    }
                }
            }
            Event::UserEvent(UserEvent::FinishDelayedStop(sid)) => {
                coordinator.handle_delayed_stop(sid);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::AudioInputReady {
                session_id,
                from_timeout,
            }) => {
                coordinator.on_audio_input_ready(session_id, from_timeout);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::ChimeFinished { session_id }) => {
                coordinator.on_chime_finished(session_id);
            }
            Event::UserEvent(UserEvent::PlaybackEnded(id, generation)) => {
                coordinator.on_playback_ended(&id, generation);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::StartupDiscoveryDone(data)) => {
                coordinator.on_startup_discovery_done(data);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::ModelsDirPicked(dir)) => {
                coordinator.on_models_dir_picked(dir);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::ModelsScanned {
                dir,
                models,
                prefer,
            }) => {
                coordinator.on_models_scanned(dir, models, prefer);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::AudioDevicesRefreshed { inputs, outputs }) => {
                coordinator.on_audio_devices_refreshed(inputs, outputs);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::PasteFinished(outcome)) => {
                coordinator.on_paste_finished(outcome);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::CleanupDone(done)) => {
                coordinator.on_cleanup_done(done);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::CleanupCancelled { request_id }) => {
                coordinator.on_cleanup_cancelled(request_id);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::ProviderModelsFetched { provider, result }) => {
                coordinator.on_provider_models_fetched(provider, result);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::CleanupTestDone(result)) => {
                coordinator.on_cleanup_test_done(result);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::AudioFilePicked(path)) => {
                coordinator.on_audio_file_picked(path);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::FileDecoded { job_id, result }) => {
                coordinator.on_file_decoded(job_id, result);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::FileExported(result)) => {
                coordinator.on_file_exported(result);
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::UpdateCheckDone(result)) => {
                if coordinator.on_update_check_done(result) {
                    show_and_focus(&window);
                }
                need_snapshot = true;
            }
            Event::UserEvent(UserEvent::Wake) => {}
            _ => {}
        }

        while let Ok(raw) = ipc_rx.try_recv() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                match v["action"].as_str().unwrap_or("") {
                    "dragWindow" => {
                        begin_window_drag(&window);
                        continue;
                    }
                    "minimizeWindow" => {
                        window.set_minimized(true);
                        continue;
                    }
                    "closeWindow" => {
                        window.set_visible(false);
                        continue;
                    }
                    _ => {}
                }
            }
            let prev_theme = coordinator.settings.theme;
            match coordinator.handle_ipc_command(&raw) {
                CoordinatorCmd::QuitRequested => {
                    coordinator.shutdown();
                    *control_flow = ControlFlow::Exit;
                    return;
                }
                CoordinatorCmd::OpenSettings => {
                    show_and_focus(&window);
                }
                CoordinatorCmd::PushSnapshot => {}
            }
            if coordinator.settings.theme != prev_theme {
                apply_dark_mode(&window, coordinator.settings.theme != ThemeMode::Light);
            }
            need_snapshot = true;
        }

        if coordinator.poll_background() {
            need_snapshot = true;
        }

        if need_snapshot && window.is_visible() {
            let snap = coordinator.snapshot_json();
            push_json_to_webview(&webview, &snap);
        }
    });
}

fn push_json_to_webview(webview: &WebView, json_str: &str) {
    let script = format!("window.__hushReceive && window.__hushReceive({json_str});");
    let _ = webview.evaluate_script(&script);
}
