//! Встраивает манифест Windows (новые элементы управления, чёткость на любых DPI, длинные пути)
//! и значок программы.
fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_manifest::embed_manifest(embed_manifest::new_manifest("BestStart")).expect("не удалось встроить манифест");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/best-start.ico");
        res.set("FileDescription", "Best Start — меню «Пуск»");
        res.set("ProductName", "Best Start");
        // Без компилятора ресурсов (rc.exe или windres) программа соберётся, просто без значка.
        if let Err(e) = res.compile() {
            println!("cargo:warning=значок не встроен: {e}");
        }
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/best-start.ico");
}
