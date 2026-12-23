#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(not(target_os = "android"))]
fn main() -> eframe::Result {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.as_deref() == Some("--install".as_ref()) {
        match universal_cheats::installer::install(args.any(|a| a == "--desktop")) {
            Ok(path) => println!("Installed {}", path.display()),
            Err(error) => {
                eprintln!("Installation failed: {error}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    let wrapped = first
        .is_some_and(|arg| arg == "--wrap")
        .then(|| args.collect());
    universal_cheats::run(wrapped)
}

#[cfg(target_os = "android")]
fn main() {}
