#[cfg(any(target_os = "android", test))]
mod android_proton;
#[cfg(target_os = "android")]
mod android_ui;
mod bridges;
mod config;
mod detector;
mod fonts;
#[cfg(not(target_os = "android"))]
mod gamepad;
#[cfg(not(target_os = "android"))]
mod overlay;
mod state;
#[cfg(not(target_os = "android"))]
mod steam;
mod translator;
mod ui;

#[cfg(not(target_os = "android"))]
static GAMESCOPE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
    cfg!(target_os = "linux") && gaming_mode(|key| std::env::var(key).ok())
});

#[cfg(not(target_os = "android"))]
fn gaming_mode(get: impl Fn(&str) -> Option<String>) -> bool {
    get("GAMESCOPE_WAYLAND_DISPLAY").is_some()
        || ["SteamDeck", "SteamTenfoot"]
            .iter()
            .any(|key| get(key).as_deref() == Some("1"))
}

#[test]
fn gaming_mode_flags() {
    assert!(!gaming_mode(|k| (k == "SteamDeck").then(|| "0".into())));
    for key in ["SteamDeck", "SteamTenfoot", "GAMESCOPE_WAYLAND_DISPLAY"] {
        assert!(gaming_mode(|k| (k == key).then(|| "1".into())));
    }
}

// A stale DISPLAY can coexist with a working Wayland socket. Check before
// creating winit's event loop: it cannot be recreated after a failed attempt.
#[cfg(target_os = "linux")]
static USE_X11: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
    if std::env::var_os("DISPLAY").is_none_or(|s| s.is_empty()) {
        return false;
    }
    match x11rb::connect(None) {
        Ok(_) => true,
        Err(e) => {
            eprintln!("X11 unavailable ({e}); trying the default display backend.");
            false
        }
    }
});

#[cfg(target_os = "android")]
static APP_DATA: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
    let Some(dir) = app.internal_data_path() else {
        eprintln!("Android app storage unavailable");
        return;
    };
    let _ = APP_DATA.set(dir);
    let _ = run(app);
}

pub fn run(
    #[cfg(target_os = "android")] app: android_activity::AndroidApp,
    #[cfg(not(target_os = "android"))] wrapped: Option<Vec<std::ffi::OsString>>,
) -> eframe::Result {
    let options = eframe::NativeOptions {
        #[cfg(target_os = "android")]
        android_app: Some(app),
        #[cfg(not(target_os = "android"))]
        viewport: eframe::egui::ViewportBuilder::default()
            .with_visible(*GAMESCOPE || wrapped.is_none())
            .with_maximized(true)
            .with_transparent(true)
            .with_min_inner_size([480., 420.]),
        // winit does not implement hide/show on native Wayland. This only
        // selects the trainer backend; leave the game's environment intact.
        #[cfg(target_os = "linux")]
        event_loop_builder: Some(Box::new(|builder| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            if *USE_X11 {
                builder.with_x11();
            }
        })),
        ..Default::default()
    };
    let trainer = ui::Trainer::new(
        #[cfg(not(target_os = "android"))]
        wrapped,
    );
    #[cfg(target_os = "linux")]
    let mut trainer = trainer;
    #[cfg(target_os = "linux")]
    if !trainer.wait_for_wrapper() {
        return Ok(());
    }
    eframe::run_native(
        "UniversalCheats",
        options,
        Box::new(move |cc| {
            trainer.install_style(&cc.egui_ctx);
            Ok(Box::new(trainer))
        }),
    )
    .inspect_err(|e| eprintln!("UniversalCheats could not run the GUI: {e}"))
}
