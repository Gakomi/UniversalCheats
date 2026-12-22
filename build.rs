fn main() {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    for (name, source) in [
        ("mono", "mono/UniversalCheatsUnityBridge"),
        ("il2cpp", "il2cpp/UniversalCheatsUnityBridge"),
        ("patcher", "il2cpp/UniversalCheatsUnityPatcher"),
    ] {
        let path = format!("target/unity/{source}.dll");
        println!("cargo:rerun-if-changed={path}");
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => panic!("Cannot read Unity plugin: {e}"),
        };
        std::fs::write(out.join(format!("{name}.dll")), bytes).unwrap();
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-arg-cdylib=-Wl,-z,max-page-size=16384");
    }
}
