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
    #[cfg(target_os = "windows")]
    if first.as_deref() == Some("--uninstall".as_ref()) {
        if let Err(error) = universal_cheats::installer::uninstall() {
            eprintln!("Uninstall failed: {error}");
            std::process::exit(1);
        }
        return Ok(());
    }
    // Only wrapper launches bypass the shared UI's startup update check.
    if first.is_some_and(|arg| arg == "--wrap") {
        // Heroic's wrapper field has no placeholder and passes this text on.
        let args = args.filter(|arg| arg != "%command%");
        return universal_cheats::run(Some(args.collect()));
    }
    universal_cheats::run(None)
}

#[cfg(target_os = "android")]
fn main() {}
