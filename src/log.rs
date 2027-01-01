//! Короткий журнал `best-start.log` в папке настроек: по нему видно, что было при входе в Windows
//! (когда нашлась кнопка «Пуск», не отключились ли перехваты). Ввод пользователя сюда не пишется.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Больше этого журнал не растёт: при запуске он начинается заново.
const LIMIT: u64 = 128 * 1024;
static FILE: OnceLock<PathBuf> = OnceLock::new();

pub fn init(dir: &Path) {
    let p = dir.join("best-start.log");
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > LIMIT) {
        let _ = std::fs::remove_file(&p);
    }
    let _ = FILE.set(p);
}

pub fn line(text: &str) {
    let Some(p) = FILE.get() else { return };
    if std::fs::metadata(p).is_ok_and(|m| m.len() > LIMIT * 2) {
        return;
    }
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = writeln!(f, "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}  {text}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds);
    }
}
