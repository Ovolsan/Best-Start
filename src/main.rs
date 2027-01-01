//! Best Start — лёгкое меню «Пуск» для Windows 11 со свободной раскладкой.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod field;
mod folderview;
mod geom;
mod gfx;
mod hooks;
mod images;
mod lang;
mod lang_en;
mod log;
mod menus;
mod picker;
mod settings;
mod startbtn;
mod stage;
mod support;
mod shell;
mod view;
mod winutil;

use std::path::PathBuf;

/// Ключи: `--config <папка>` — где настройки (по умолчанию `config` рядом с программой);
/// `--edit` — сразу открыть правку раскладки. Повторный запуск открывает или закрывает меню.
fn main() {
    let mut config = default_config();
    let mut edit = false;
    let mut from_task = false;
    let mut it = std::env::args_os().skip(1);
    while let Some(a) = it.next() {
        match a.to_string_lossy().as_ref() {
            "--config" => {
                if let Some(p) = it.next() {
                    config = PathBuf::from(p);
                }
            }
            "--edit" => edit = true,
            winutil::FROM_TASK => from_task = true,
            // Запущено с правами после вопроса Windows: задача — для следующих запусков без вопросов.
            winutil::REGISTER_TASK => {
                winutil::register_task();
                from_task = true;
            }
            _ => {}
        }
    }
    if let Err(e) = std::fs::create_dir_all(&config) {
        app::fatal(&lang::trf("Не удалось создать папку настроек {}:\n{}", &[&config.display(), &e]));
        return;
    }
    log::init(&config);
    log::line(&format!("запуск, выпуск {}, права администратора: {}", winutil::VERSION, winutil::elevated()));
    if let Err(e) = app::run(config, edit, from_task) {
        app::fatal(&lang::trf("Не удалось запустить Best Start:\n{}", &[&e]));
    }
}

fn default_config() -> PathBuf {
    std::env::current_exe().ok().and_then(|exe| exe.parent().map(|d| d.join("config"))).unwrap_or_else(|| PathBuf::from("config"))
}
