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
mod menus;
mod picker;
mod settings;
mod shell;
mod view;
mod winutil;

use std::path::PathBuf;

/// Ключи: `--config <папка>` — где настройки (по умолчанию `config` рядом с программой);
/// `--edit` — сразу открыть правку раскладки. Повторный запуск открывает или закрывает меню.
fn main() {
    let mut config = default_config();
    let mut edit = false;
    let mut it = std::env::args_os().skip(1);
    while let Some(a) = it.next() {
        match a.to_string_lossy().as_ref() {
            "--config" => {
                if let Some(p) = it.next() {
                    config = PathBuf::from(p);
                }
            }
            "--edit" => edit = true,
            _ => {}
        }
    }
    if let Err(e) = std::fs::create_dir_all(&config) {
        app::fatal(&format!("Не удалось создать папку настроек {}:\n{e}", config.display()));
        return;
    }
    if let Err(e) = app::run(config, edit) {
        app::fatal(&format!("Не удалось запустить Best Start:\n{e}"));
    }
}

fn default_config() -> PathBuf {
    std::env::current_exe().ok().and_then(|exe| exe.parent().map(|d| d.join("config"))).unwrap_or_else(|| PathBuf::from("config"))
}
