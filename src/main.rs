#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(not(target_os = "android"))]
fn main() -> eframe::Result {
    let mut args = std::env::args_os().skip(1);
    let wrapped = args
        .next()
        .is_some_and(|arg| arg == "--wrap")
        .then(|| args.collect());
    universal_cheats::run(wrapped)
}

#[cfg(target_os = "android")]
fn main() {}
