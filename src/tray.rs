use std::collections::HashMap;
use std::sync::Arc;

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::models::DiscoveredModel;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayIconStatus {
    Idle,
    Warning,
    Recording,
    Transcribing,
}

#[derive(Debug, Clone)]
pub enum TrayAction {
    OpenSettings,
    CopyLast,
    SelectModel(String),
    SelectLanguage(String),
    UnloadModel,
    CancelDictation,
    Quit,
}

pub struct TrayController {
    tray: TrayIcon,
    status: TrayIconStatus,
    model_actions: HashMap<MenuId, String>,
    language_actions: HashMap<MenuId, String>,
    id_settings: MenuId,
    id_copy_last: MenuId,
    id_unload: MenuId,
    id_cancel: MenuId,
    id_quit: MenuId,
}

impl TrayController {
    pub fn install_handlers(
        on_tray_click: impl Fn() + Send + Sync + 'static,
        on_menu: impl Fn(MenuId) + Send + Sync + 'static,
    ) {
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => on_tray_click(),
            _ => {}
        }));

        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            on_menu(event.id);
        })));
    }

    pub fn new(
        visible: bool,
        models: &[DiscoveredModel],
        selected_model: Option<&str>,
        selected_language: &str,
        can_copy_last: bool,
        can_unload: bool,
        can_cancel: bool,
    ) -> Result<Self, String> {
        let (menu, ids) = build_menu(
            models,
            selected_model,
            selected_language,
            can_copy_last,
            can_unload,
            can_cancel,
        );
        let status = if selected_model.is_some() {
            TrayIconStatus::Idle
        } else {
            TrayIconStatus::Warning
        };
        let icon = build_tray_icon(status);

        let tray = TrayIconBuilder::new()
            .with_guid(0x8E43_2D91_4B0F_4D12_9F42_7B2C_6E90_1001)
            .with_tooltip("Hush — Local Dictation")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(cfg!(target_os = "macos"))
            .with_icon(icon)
            .build()
            .map_err(|e| format!("Failed creating tray icon: {e}"))?;

        let _ = tray.set_visible(visible);

        Ok(Self {
            tray,
            status,
            model_actions: ids.model_actions,
            language_actions: ids.language_actions,
            id_settings: ids.id_settings,
            id_copy_last: ids.id_copy_last,
            id_unload: ids.id_unload,
            id_cancel: ids.id_cancel,
            id_quit: ids.id_quit,
        })
    }

    pub fn set_visible(&self, visible: bool) {
        let _ = self.tray.set_visible(visible);
    }

    pub fn update_status(&mut self, status: TrayIconStatus) {
        if self.status == status {
            return;
        }
        self.status = status;
        let _ = self.tray.set_icon(Some(build_tray_icon(status)));
        let tip = match status {
            TrayIconStatus::Idle => "Hush — Ready",
            TrayIconStatus::Warning => "Hush — No model loaded",
            TrayIconStatus::Recording => "Hush — Recording…",
            TrayIconStatus::Transcribing => "Hush — Transcribing…",
        };
        let _ = self.tray.set_tooltip(Some(tip));
    }

    pub fn rebuild_menu(
        &mut self,
        models: &[DiscoveredModel],
        selected_model: Option<&str>,
        selected_language: &str,
        can_copy_last: bool,
        can_unload: bool,
        can_cancel: bool,
    ) {
        let (menu, ids) = build_menu(
            models,
            selected_model,
            selected_language,
            can_copy_last,
            can_unload,
            can_cancel,
        );
        self.tray.set_menu(Some(Box::new(menu)));
        self.model_actions = ids.model_actions;
        self.language_actions = ids.language_actions;
        self.id_settings = ids.id_settings;
        self.id_copy_last = ids.id_copy_last;
        self.id_unload = ids.id_unload;
        self.id_cancel = ids.id_cancel;
        self.id_quit = ids.id_quit;
    }

    pub fn resolve_menu_id(&self, id: &MenuId) -> Option<TrayAction> {
        if id == &self.id_settings {
            return Some(TrayAction::OpenSettings);
        }
        if id == &self.id_copy_last {
            return Some(TrayAction::CopyLast);
        }
        if id == &self.id_unload {
            return Some(TrayAction::UnloadModel);
        }
        if id == &self.id_cancel {
            return Some(TrayAction::CancelDictation);
        }
        if id == &self.id_quit {
            return Some(TrayAction::Quit);
        }
        if let Some(m) = self.model_actions.get(id) {
            return Some(TrayAction::SelectModel(m.clone()));
        }
        if let Some(l) = self.language_actions.get(id) {
            return Some(TrayAction::SelectLanguage(l.clone()));
        }
        None
    }
}

struct BuiltIds {
    model_actions: HashMap<MenuId, String>,
    language_actions: HashMap<MenuId, String>,
    id_settings: MenuId,
    id_copy_last: MenuId,
    id_unload: MenuId,
    id_cancel: MenuId,
    id_quit: MenuId,
}

fn build_menu(
    models: &[DiscoveredModel],
    selected_model: Option<&str>,
    selected_language: &str,
    can_copy_last: bool,
    can_unload: bool,
    can_cancel: bool,
) -> (Menu, BuiltIds) {
    let menu = Menu::new();
    let settings = MenuItem::new("Settings…", true, None);
    let copy_last = MenuItem::new("Copy Last Transcript", can_copy_last, None);
    let unload = MenuItem::new("Unload Model", can_unload, None);
    let cancel = MenuItem::new("Cancel Dictation", can_cancel, None);
    let quit = MenuItem::new("Quit Hush", true, None);

    let mut model_actions = HashMap::new();
    let model_sub = Submenu::new("Model", true);
    if models.is_empty() {
        let empty = MenuItem::new("No models in folder", false, None);
        let _ = model_sub.append(&empty);
    } else {
        for m in models {
            let checked = selected_model.is_some_and(|s| s.eq_ignore_ascii_case(&m.filename));
            let item = CheckMenuItem::new(&m.display_name, true, checked, None);
            model_actions.insert(item.id().clone(), m.filename.clone());
            let _ = model_sub.append(&item);
        }
    }

    let mut language_actions = HashMap::new();
    let lang_sub = Submenu::new("Language", true);
    for (code, label) in [
        ("auto", "Auto-detect"),
        ("en", "English"),
        ("es", "Spanish"),
        ("fr", "French"),
        ("de", "German"),
        ("it", "Italian"),
        ("pt", "Portuguese"),
        ("nl", "Dutch"),
        ("ja", "Japanese"),
        ("zh", "Chinese"),
    ] {
        let checked = selected_language.eq_ignore_ascii_case(code);
        let item = CheckMenuItem::new(label, true, checked, None);
        language_actions.insert(item.id().clone(), code.to_string());
        let _ = lang_sub.append(&item);
    }

    let _ = menu.append(&settings);
    let _ = menu.append(&copy_last);
    if can_cancel {
        let _ = menu.append(&cancel);
    }
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&model_sub);
    let _ = menu.append(&lang_sub);
    let _ = menu.append(&unload);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&quit);

    let ids = BuiltIds {
        model_actions,
        language_actions,
        id_settings: settings.id().clone(),
        id_copy_last: copy_last.id().clone(),
        id_unload: unload.id().clone(),
        id_cancel: cancel.id().clone(),
        id_quit: quit.id().clone(),
    };
    (menu, ids)
}

fn build_tray_icon(status: TrayIconStatus) -> Icon {
    let size = 32usize;
    let mut rgba = vec![0u8; size * size * 4];
    let bars = [
        (11.0f32, 7.0f32),
        (14.5, 14.0),
        (18.0, 10.0),
        (21.5, 5.0),
    ];

    let (bg_r, bg_g, bg_b) = (24u8, 24u8, 27u8);
    let (bar_r, bar_g, bar_b) = match status {
        TrayIconStatus::Idle => (250u8, 250u8, 250u8),
        TrayIconStatus::Warning => (245u8, 158u8, 11u8),
        TrayIconStatus::Recording => (239u8, 68u8, 68u8),
        TrayIconStatus::Transcribing => (96u8, 165u8, 250u8),
    };

    for py in 0..size {
        for px in 0..size {
            let x = px as f32 + 0.5;
            let y = py as f32 + 0.5;
            let idx = (py * size + px) * 4;

            let d_bg = sd_rect(x, y, 16.0, 16.0, 14.0, 14.0, 7.0);
            if d_bg <= 0.5 {
                let a = (0.5 - d_bg).clamp(0.0, 1.0);
                rgba[idx] = bg_r;
                rgba[idx + 1] = bg_g;
                rgba[idx + 2] = bg_b;
                rgba[idx + 3] = (a * 255.0).round() as u8;
            }

            for &(bx, bh) in &bars {
                let d_bar = sd_rect(x, y, bx, 16.0, 1.1, bh * 0.5, 1.1);
                if d_bar <= 0.5 {
                    let a = (0.5 - d_bar).clamp(0.0, 1.0);
                    if a > 0.2 {
                        rgba[idx] = bar_r;
                        rgba[idx + 1] = bar_g;
                        rgba[idx + 2] = bar_b;
                        rgba[idx + 3] = 255;
                    }
                }
            }

            if status != TrayIconStatus::Idle {
                let dx = x - 25.0;
                let dy = y - 25.0;
                let d_dot = (dx * dx + dy * dy).sqrt() - 3.6;
                if d_dot <= 0.5 {
                    rgba[idx] = bar_r;
                    rgba[idx + 1] = bar_g;
                    rgba[idx + 2] = bar_b;
                    rgba[idx + 3] = 255;
                }
            }
        }
    }

    Icon::from_rgba(rgba, size as u32, size as u32).expect("valid 32x32 tray icon")
}

fn sd_rect(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}
