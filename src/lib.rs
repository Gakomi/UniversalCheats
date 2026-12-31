#[cfg(target_os = "linux")]
mod above;
#[path = "android/mod.rs"]
mod android_native;
#[cfg(any(target_os = "android", test))]
mod android_proton;
#[cfg(any(target_os = "android", test))]
mod android_runtime;
#[cfg(target_os = "windows")]
mod cloak;
#[cfg(target_os = "windows")]
mod ingame;
#[cfg(target_os = "windows")]
mod inject;
mod log;
pub(crate) use log::log;
#[cfg(target_os = "android")]
mod android_ui;
mod bridges;
mod config;
mod detector;
mod files;
mod fonts;
#[cfg(not(target_os = "android"))]
mod gamepad;
#[cfg(target_os = "linux")]
mod gamescope;
mod groups;
#[cfg(not(target_os = "android"))]
pub mod installer;
#[cfg(not(target_os = "android"))]
mod launchers;
#[cfg(not(target_os = "android"))]
mod overlay;
mod scan;
mod script;
mod state;
#[cfg(not(target_os = "android"))]
mod steam;
mod translator;
mod ui;
mod updater;
mod variables;

#[cfg(not(target_os = "android"))]
static GAMESCOPE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
    cfg!(target_os = "linux") && gaming_mode(|key| std::env::var(key).ok())
});

#[cfg(not(target_os = "android"))]
fn gaming_mode(get: impl Fn(&str) -> Option<String>) -> bool {
    // Steam also sets its flags in the Deck's Desktop Mode and in Big Picture.
    let desktop = get("XDG_CURRENT_DESKTOP").is_some_and(|name| {
        !name.is_empty() && !name.split(':').any(|s| s.eq_ignore_ascii_case("gamescope"))
    });
    get("GAMESCOPE_WAYLAND_DISPLAY").is_some()
        || !desktop
            && ["SteamDeck", "SteamTenfoot"]
                .iter()
                .any(|key| get(key).as_deref() == Some("1"))
}

#[test]
fn gaming_mode_flags() {
    let mode = |set: &[(&str, &str)]| {
        gaming_mode(|key| {
            set.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.to_string())
        })
    };
    assert!(!mode(&[]) && !mode(&[("SteamDeck", "0")]));
    for flag in ["SteamDeck", "SteamTenfoot"] {
        assert!(mode(&[(flag, "1")]));
        assert!(mode(&[(flag, "1"), ("XDG_CURRENT_DESKTOP", "gamescope")]));
        assert!(!mode(&[(flag, "1"), ("XDG_CURRENT_DESKTOP", "KDE")]));
    }
    assert!(mode(&[
        ("GAMESCOPE_WAYLAND_DISPLAY", "gamescope-0"),
        ("XDG_CURRENT_DESKTOP", "KDE")
    ]));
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
    if let Err(e) = android_ui::Host::set(&app) {
        eprintln!("Android activity unavailable: {e}");
        return;
    }
    let _ = run(app);
    android_ui::Host::clear();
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
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
                    .expect("bundled icon"),
            )
            .with_app_id("universal_cheats")
            .with_visible(wrapped.is_none())
            .with_maximized(true)
            // Gamescope ignores maximizing and would stretch a small window.
            .with_fullscreen(*GAMESCOPE)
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
    #[cfg(any(target_os = "linux", target_os = "windows"))]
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
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            trainer.attach(cc);
            #[cfg(target_os = "android")]
            let trainer = android_native::bubble::App::new(trainer);
            Ok(Box::new(trainer))
        }),
    )
    .inspect_err(|e| eprintln!("UniversalCheats could not run the GUI: {e}"))
}
