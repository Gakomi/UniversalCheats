fn main() {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winres::WindowsResource::new();
        if cfg!(not(windows)) && std::env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-gnu") {
            res.set_windres_path("x86_64-w64-mingw32-windres")
                .set_ar_path("x86_64-w64-mingw32-ar");
        }
        res.set_icon("assets/icon.ico")
            .compile()
            .expect("Windows icon resource");
        // GNU ld discards archive members without referenced symbols. Link
        // the compiled resource directly into the binary as well.
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
            println!(
                "cargo:rustc-link-arg-bin=universal_cheats={}",
                out.join("resource.o").display()
            );
        }
    }
    for (name, source) in [
        ("mono", "mono/UniversalCheatsUnityBridge"),
        ("il2cpp", "il2cpp/UniversalCheatsUnityBridge"),
        ("patcher", "il2cpp/UniversalCheatsUnityPatcher"),
        ("libcpp2il", "il2cpp/LibCpp2IL"),
        ("cpp2il", "il2cpp/Cpp2IL.Core"),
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
    let android = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android");
    // Built by android/unity_bridge_native/build.sh.
    for abi in ["arm64-v8a", "armeabi-v7a"] {
        for (name, library) in [
            ("unity", "libuniversalcheats_unity"),
            ("unity-main", "libmain"),
        ] {
            let path = format!("target/unity-native/{abi}/{library}.so");
            println!("cargo:rerun-if-changed={path}");
            let bytes = match std::fs::read(&path) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                Err(e) => panic!("Cannot read {path}: {e}"),
            };
            std::fs::write(out.join(format!("{name}-{abi}.so")), bytes).unwrap();
        }
    }
    if android {
        println!("cargo:rustc-link-arg-cdylib=-Wl,-z,max-page-size=16384");
    }
}
