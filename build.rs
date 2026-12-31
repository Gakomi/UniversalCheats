fn main() {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winres::WindowsResource::new();
        if cfg!(not(windows)) && std::env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-gnu") {
            res.set_windres_path("x86_64-w64-mingw32-windres")
                .set_ar_path("x86_64-w64-mingw32-ar");
        }
        // Search, Task Manager and Installed apps show these names.
        res.set_icon("assets/icon.ico")
            .set("ProductName", "UniversalCheats")
            .set("FileDescription", "UniversalCheats")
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
    // The overlay inside full screen games, built from bridges_src/ingame.
    for (name, arch) in [("ingame32", "i686"), ("ingame64", "x86_64")] {
        let mut bytes = Vec::new();
        for abi in ["msvc", "gnullvm", "gnu"] {
            let path =
                format!("target/ingame/{arch}-pc-windows-{abi}/release/universalcheats_ingame.dll");
            println!("cargo:rerun-if-changed={path}");
            if let Ok(found) = std::fs::read(path) {
                bytes = found;
                break;
            }
        }
        std::fs::write(out.join(format!("{name}.dll")), bytes).unwrap();
    }
    // The bridge for the Genome Engine, built from bridges_src/genome. Linux
    // needs it as well, since the games run through Proton.
    for (arch, name) in [("x86_64", "genome64"), ("i686", "genome32")] {
        let mut genome = Vec::new();
        for abi in ["msvc", "gnullvm", "gnu"] {
            let path =
                format!("target/genome/{arch}-pc-windows-{abi}/release/universalcheats_genome.dll");
            println!("cargo:rerun-if-changed={path}");
            if let Ok(found) = std::fs::read(path) {
                genome = found;
                break;
            }
        }
        std::fs::write(out.join(format!("{name}.dll")), genome).unwrap();
    }
    // Unchanged archives from files/fetch.sh. A Windows app starts no Linux games.
    let system = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    println!("cargo:rerun-if-changed=files/SHA256SUMS");
    println!("cargo:rerun-if-changed=target/files");
    let sums = std::fs::read_to_string("files/SHA256SUMS").unwrap();
    let mut loaders = String::from("&[");
    for name in sums.lines().filter_map(|line| line.split_once("  ")) {
        let name = name.1;
        let used = match system.as_str() {
            "linux" => true,
            "windows" => !name.contains("linux"),
            _ => false,
        };
        let path = std::path::Path::new("target/files").join(name);
        if used && name.ends_with(".zip") && path.is_file() {
            let path = path.canonicalize().unwrap();
            loaders += &format!("({name:?}, include_bytes!({path:?})),");
        }
    }
    std::fs::write(out.join("loaders.rs"), loaders + "]").unwrap();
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
    // Built by build.sh in android/unity_bridge_native, cocos_bridge_native and
    // unreal_bridge_native.
    for (abi, name, library) in [
        ("arm64-v8a", "unreal-agent", "agent"),
        ("armeabi-v7a", "unreal-agent", "agent"),
        ("x86_64", "unreal-agent", "agent"),
        ("x86_64", "unreal", "libuniversalcheats_unreal"),
        ("arm64-v8a", "unity", "libuniversalcheats_unity"),
        ("arm64-v8a", "unity-main", "libmain"),
        ("armeabi-v7a", "unity", "libuniversalcheats_unity"),
        ("armeabi-v7a", "unity-main", "libmain"),
        ("arm64-v8a", "cocos", "libuniversalcheats_cocos"),
        ("arm64-v8a", "cocos-main", "libforwarder"),
        ("armeabi-v7a", "cocos", "libuniversalcheats_cocos"),
        ("armeabi-v7a", "cocos-main", "libforwarder"),
        ("arm64-v8a", "unreal", "libuniversalcheats_unreal"),
        ("arm64-v8a", "unreal-main", "libforwarder"),
        ("armeabi-v7a", "unreal", "libuniversalcheats_unreal"),
        ("armeabi-v7a", "unreal-main", "libforwarder"),
    ] {
        let engine = name.split('-').next().unwrap();
        let end = if library == "agent" { "" } else { ".so" };
        let path = format!("target/{engine}-native/{abi}/{library}{end}");
        println!("cargo:rerun-if-changed={path}");
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => panic!("Cannot read {path}: {e}"),
        };
        std::fs::write(out.join(format!("{name}-{abi}.so")), bytes).unwrap();
    }
    if android {
        println!("cargo:rustc-link-arg-cdylib=-Wl,-z,max-page-size=16384");
    }
}
