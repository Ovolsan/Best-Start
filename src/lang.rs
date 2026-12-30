//! Язык интерфейса: русский или английский. Строки в коде — русские; для английского
//! они ищутся в таблице переводов (lang_en.rs). Нет перевода — остаётся русская строка.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

static EN: AtomicBool = AtomicBool::new(false);

fn table() -> &'static HashMap<&'static str, &'static str> {
    static T: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    T.get_or_init(|| crate::lang_en::EN.iter().copied().collect())
}

/// Язык Windows русский, украинский или белорусский — русский интерфейс, иначе английский.
#[cfg(windows)]
fn system_is_russian() -> bool {
    let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    matches!(id & 0x3FF, 0x19 | 0x22 | 0x23)
}

#[cfg(not(windows))]
fn system_is_russian() -> bool {
    true
}

/// `lang`: пусто — как в Windows, «ru» или «en».
pub fn set(lang: &str) {
    let en = match lang {
        "en" => true,
        "ru" => false,
        _ => !system_is_russian(),
    };
    EN.store(en, Ordering::Relaxed);
}

pub fn english() -> bool {
    EN.load(Ordering::Relaxed)
}

/// Строка на языке интерфейса.
pub fn tr(s: &'static str) -> &'static str {
    if english() { table().get(s).copied().unwrap_or(s) } else { s }
}

/// То же для строки, известной только во время работы (имена по умолчанию, сохранённые в раскладке).
pub fn tr_dyn(s: &str) -> String {
    if english() { table().get(s).map(|t| t.to_string()).unwrap_or_else(|| s.to_string()) } else { s.to_string() }
}

/// Строка с подстановками: каждое `{}` по очереди заменяется аргументом.
pub fn trf(s: &'static str, args: &[&dyn std::fmt::Display]) -> String {
    let mut out = String::new();
    let mut rest = tr(s);
    let mut k = 0;
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        if let Some(a) = args.get(k) {
            out.push_str(&a.to_string());
        }
        k += 1;
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}
