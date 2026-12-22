use ab_glyph::{Font, FontRef};
use eframe::egui::{Context, FontData, FontDefinitions, FontFamily};
use flate2::read::ZlibDecoder;
use std::{fs, io::Read, path::PathBuf};

const SAMPLE: &str = "日本語あカ简體中文한글";

pub fn details(bold: bool) -> FontFamily {
    FontFamily::Name(if bold { "Details Bold" } else { "Details" }.into())
}

fn details_fonts() -> Vec<[PathBuf; 2]> {
    #[cfg(windows)]
    let roots = [
        PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into()))
            .join("Fonts"),
    ];
    #[cfg(target_os = "android")]
    let roots = [PathBuf::from("/system/fonts")];
    #[cfg(not(any(windows, target_os = "android")))]
    let roots = [
        PathBuf::from("/usr/share/fonts"),
        PathBuf::from("/usr/local/share/fonts"),
    ];
    let mut pairs = Vec::new();
    for root in roots {
        #[cfg(windows)]
        pairs.push([root.join("segoeui.ttf"), root.join("seguisb.ttf")]);
        #[cfg(target_os = "android")]
        pairs.push([
            root.join("Roboto-Regular.ttf"),
            root.join("Roboto-Medium.ttf"),
        ]);
        #[cfg(not(any(windows, target_os = "android")))]
        for prefix in [
            "inter/Inter",
            "truetype/inter/Inter",
            "noto/NotoSans",
            "truetype/noto/NotoSans",
            "google-noto/NotoSans",
            "cantarell/Cantarell",
        ] {
            pairs.push(
                ["Regular", "Bold"].map(|weight| root.join(format!("{prefix}-{weight}.ttf"))),
            );
        }
    }
    pairs
}

fn load_face(path: &std::path::Path) -> Option<FontData> {
    let bytes = fs::read(path).ok()?;
    let font = FontRef::try_from_slice(&bytes).ok()?;
    if "Game:/".chars().any(|c| font.glyph_id(c).0 == 0) {
        return None;
    }
    Some(FontData::from_owned(bytes))
}

fn candidates() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let dir = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into()))
            .join("Fonts");
        [
            "NotoSansCJK-Regular.ttc",
            "SourceHanSans-Regular.ttc",
            "DroidSansFallback.ttf",
            "msgothic.ttc",
            "msyh.ttc",
            "malgun.ttf",
            "seguisym.ttf",
        ]
        .map(|name| dir.join(name))
        .to_vec()
    }
    #[cfg(not(windows))]
    {
        let mut paths = Vec::new();
        let mut roots = vec![
            PathBuf::from("/usr/share/fonts"),
            PathBuf::from("/usr/local/share/fonts"),
        ];
        #[cfg(target_os = "android")]
        roots.push("/system/fonts".into());
        #[cfg(not(target_os = "android"))]
        if let Some(dir) = dirs::data_dir() {
            roots.push(dir.join("fonts"));
        }
        for root in roots {
            for subdir in [
                "noto-cjk",
                "opentype/noto",
                "truetype/noto",
                "noto",
                "google-noto-cjk",
                "adobe-source-han-sans",
                "truetype/droid",
                "",
            ] {
                for name in [
                    "NotoSansCJK-Regular.ttc",
                    "NotoSansCJKjp-Regular.otf",
                    "NotoSansCJKsc-Regular.otf",
                    "NotoSansCJKkr-Regular.otf",
                    "SourceHanSans-Regular.ttc",
                    "SourceHanSansJP-Regular.otf",
                    "SourceHanSansCN-Regular.otf",
                    "DroidSansFallback.ttf",
                ] {
                    paths.push(root.join(subdir).join(name));
                }
            }
        }
        paths
    }
}

fn fallback() -> Vec<u8> {
    let mut font = Vec::new();
    if let Err(e) = ZlibDecoder::new(&include_bytes!("../assets/unifont-16.0.04.otf.zlib")[..])
        .read_to_end(&mut font)
    {
        eprintln!("Bundled CJK font unavailable: {e}");
        font.clear();
    }
    font
}

fn definitions(paths: Vec<PathBuf>, faces: Vec<[PathBuf; 2]>) -> FontDefinitions {
    // Keep egui's Ubuntu-Light and Hack first. Only append fallbacks.
    let mut defs = FontDefinitions::default();
    let mut missing = SAMPLE.to_owned();
    for (index, bytes) in paths
        .into_iter()
        .filter_map(|path| fs::read(path).ok())
        .enumerate()
    {
        // Validate the same face egui will use, including face zero of TTC collections.
        let Ok(font) = FontRef::try_from_slice(&bytes) else {
            continue;
        };
        let before = missing.len();
        missing.retain(|c| font.glyph_id(c).0 == 0);
        if before == missing.len() {
            continue;
        }
        let key = format!("CJK {index}");
        defs.font_data
            .insert(key.clone(), FontData::from_owned(bytes).into());
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            defs.families.entry(family).or_default().push(key.clone());
        }
        if missing.is_empty() {
            break;
        }
    }
    let bytes = fallback();
    if FontRef::try_from_slice(&bytes).is_ok() {
        defs.font_data
            .insert("Unifont".into(), FontData::from_owned(bytes).into());
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            defs.families
                .entry(family)
                .or_default()
                .push("Unifont".into());
        }
    }
    // Both weights inherit proportional, CJK and finally Unifont fallbacks.
    let mut regular = defs.families[&FontFamily::Proportional].clone();
    let mut bold = None;
    for [normal, heavy] in faces {
        if let Some(face) = load_face(&normal) {
            defs.font_data.insert("UI Sans".into(), face.into());
            regular.insert(0, "UI Sans".into());
            bold = load_face(&heavy);
            break;
        }
    }
    defs.families.insert(details(false), regular.clone());
    if let Some(face) = bold {
        defs.font_data.insert("UI Sans Bold".into(), face.into());
        regular.insert(0, "UI Sans Bold".into());
    }
    defs.families.insert(details(true), regular);
    defs
}

pub fn install(ctx: &Context) {
    ctx.set_fonts(definitions(candidates(), details_fonts()));
}

#[test]
fn cjk_in_both_families_with_and_without_system_fonts() {
    for (paths, faces) in [(Vec::new(), Vec::new()), (candidates(), details_fonts())] {
        let ctx = Context::default();
        let defs = definitions(paths, faces);
        for bold in [false, true] {
            assert!(
                defs.families[&details(bold)].ends_with(&defs.families[&FontFamily::Proportional])
            );
        }
        for (family, first) in [
            (FontFamily::Proportional, "Ubuntu-Light"),
            (FontFamily::Monospace, "Hack"),
        ] {
            assert_eq!(defs.families[&family][0], first);
            assert_eq!(defs.families[&family].last().unwrap(), "Unifont");
        }
        ctx.set_fonts(defs);
        let _ = ctx.run(Default::default(), |ctx| {
            ctx.fonts(|fonts| {
                for family in [
                    FontFamily::Proportional,
                    FontFamily::Monospace,
                    details(false),
                    details(true),
                ] {
                    assert!(fonts.has_glyphs(&eframe::egui::FontId::new(16., family), SAMPLE));
                }
            });
        });
    }
}
