fn main() {
    // Свои ключи можно вшить в личную сборку; в публичные релизы они не попадают.
    println!("cargo:rerun-if-env-changed=TGDISCO_API_ID");
    println!("cargo:rerun-if-env-changed=TGDISCO_API_HASH");
    tauri_build::build();
}
