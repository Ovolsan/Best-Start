//! Встраивает манифест Windows: новые элементы управления, чёткость на любых DPI, длинные пути.
fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_manifest::embed_manifest(embed_manifest::new_manifest("BestStart")).expect("не удалось встроить манифест");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
