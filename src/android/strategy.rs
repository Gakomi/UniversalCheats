//! Which Unreal games are on a phone, and how each one can be reached. Without
//! root, Android protects every app from all others, so this depends on how the
//! game was built and installed.
use super::{
    adb::{Device, quoted, valid_package},
    inspector::{self, Kind, Unreal},
};
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, String>;

/// Attaching a library to a running app came with Android 8.
const ATTACH: u32 = 26;
/// The shell of older versions lacks what is used here.
const OLDEST: u32 = 24;

/// The ways into a game, the best one first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strategy {
    /// A copy that contains the bridge.
    Patched,
    /// Android loads the bridge into a game that its developer left debuggable.
    Attach,
    /// The same without the bridge: a helper with the rights of the game.
    RunAs,
    /// A helper with the rights of root.
    Root,
}

impl Strategy {
    pub const ALL: [Self; 4] = [Self::Patched, Self::Attach, Self::RunAs, Self::Root];

    pub fn label(self) -> &'static str {
        match self {
            Self::Patched => "Patched copy",
            Self::Attach => "Library loaded by Android",
            Self::RunAs => "Helper with the game's own rights",
            Self::Root => "Helper with root",
        }
    }

    /// Whether the trainer gets into the game itself, on its own thread.
    pub fn inside(self) -> bool {
        matches!(self, Self::Patched | Self::Attach)
    }

    pub fn abilities(self) -> &'static str {
        if self.inside() {
            "Values, locks, search, world inspector, game speed · changes between two frames · functions (experimental)"
        } else {
            "Values, locks, search, world inspector, game speed · no functions, changes at any moment of a frame"
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Root {
    #[default]
    None,
    /// `su` exists. Whether it answers is only known once it is asked.
    Su,
    /// adb itself runs as root, as in emulators.
    Shell,
}

/// What Android tells about a phone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Phone {
    pub name: String,
    pub release: String,
    pub sdk: u32,
    pub abis: Vec<String>,
    pub root: Root,
}

impl Phone {
    pub fn read(device: &Device) -> Result<Self> {
        let out = device.shell(
            "for p in ro.product.manufacturer ro.product.model ro.build.version.release \
             ro.build.version.sdk ro.product.cpu.abilist; do echo \"=$(getprop $p)\"; done; \
             echo \"=$(id -u)\"; echo \"=$(command -v su)\"",
        )?;
        Self::parse(&out).ok_or_else(|| "The phone gave an unexpected answer.".into())
    }

    fn parse(text: &str) -> Option<Self> {
        let values: Vec<&str> = text
            .lines()
            .filter_map(|line| line.trim_end().strip_prefix('='))
            .collect();
        let [maker, model, release, sdk, abis, user, su] = values[..] else {
            return None;
        };
        let name = if model.to_lowercase().starts_with(&maker.to_lowercase()) {
            model.to_owned()
        } else {
            format!("{maker} {model}")
        };
        Some(Self {
            name,
            release: release.into(),
            sdk: sdk.parse().ok()?,
            abis: abis
                .split(',')
                .filter(|abi| !abi.is_empty())
                .map(str::to_owned)
                .collect(),
            root: match (user, su) {
                ("0", _) => Root::Shell,
                (_, "") => Root::None,
                _ => Root::Su,
            },
        })
    }

    pub fn label(&self) -> String {
        let root = match self.root {
            Root::None => "not rooted",
            Root::Su => "su found",
            Root::Shell => "root shell",
        };
        let abis = self.abis.join(", ");
        format!("{} · Android {} · {abis} · {root}", self.name, self.release)
    }
}

/// An installed Unreal game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub package: String,
    pub version: String,
    /// On the phone, the base APK first.
    pub apks: Vec<String>,
    /// What Android runs it as.
    pub abi: String,
    pub running: bool,
    /// Or why it is left alone.
    pub unreal: Result<Unreal>,
}

/// Prints the package and one APK of every game with an Unreal library. All other
/// apps are left out here, as only their list of files is looked at.
const SEARCH: &str = r#"pm list packages -3 -f | while IFS= read -r line; do
line=${line#package:}; base=${line%=*}; app=${line##*=}; dir=${base%/*}
set -- "$base"
for part in "$dir"/split_*.apk; do case $part in *arm*|*x86*) set -- "$@" "$part";; esac; done
for part; do
if unzip -l "$part" 2>/dev/null | grep -qE '/lib(UE4|Unreal)\.so'; then echo "$app"; break; fi
done
done"#;

/// Calls `found` with the package of each Unreal game until it returns false.
pub fn search(device: &Device, mut found: impl FnMut(&str) -> bool) -> Result<()> {
    device.lines(SEARCH, |line| !valid_package(line) || found(line))
}

/// Files of one app in the order in which `patch` and `inspect` want them.
fn sorted(paths: &str) -> Vec<String> {
    let lines = paths
        .lines()
        .filter_map(|line| line.trim().strip_prefix("package:"));
    let mut paths: Vec<String> = lines.map(str::to_owned).collect();
    paths.sort_by_key(|path| !path.ends_with("/base.apk"));
    paths
}

pub fn inspect(device: &Device, phone: &Phone, package: &str) -> Result<Installed> {
    if !valid_package(package) {
        return Err("Unsupported package name.".into());
    }
    let apks = sorted(&device.shell(&format!("pm path {package} || true"))?);
    if apks.is_empty() {
        return Err("This game is no longer installed.".into());
    }
    let facts = device.shell(&format!(
        "dumpsys package {package} | grep -E 'primaryCpuAbi=|versionName=' | head -n 4; \
         echo \"running=$(pidof {package})\""
    ))?;
    let fact = |name: &str| {
        let mut values = facts
            .lines()
            .filter_map(|line| line.trim().strip_prefix(name));
        values
            .next()
            .map(str::trim)
            .filter(|value| !value.is_empty() && *value != "null")
    };
    let abi = fact("primaryCpuAbi=").or(phone.abis.first().map(|abi| abi.as_str()));
    let paths: Vec<PathBuf> = apks.iter().map(PathBuf::from).collect();
    let open = |path: &Path| {
        let path = path.to_str().ok_or("Unsupported file name.")?;
        inspector::archive(device.open(path)?)
    };
    let unreal = match inspector::inspect_with(&paths, &open) {
        Ok(report) => match (report.kind, report.unreal) {
            (Kind::Mixed, _) => Err("This game contains several engines.".into()),
            (_, unreal) => unreal.ok_or_else(|| "This is no Unreal game.".into()),
        },
        Err(reason) => Err(reason),
    };
    Ok(Installed {
        package: package.into(),
        version: fact("versionName=").unwrap_or_default().into(),
        abi: abi.unwrap_or_default().into(),
        running: fact("running=").is_some(),
        apks,
        unreal,
    })
}

/// For each way, whether it is open, or what is missing.
pub type Ways = Vec<(Strategy, Result<()>)>;

/// `known` tells whether the trainer has the token of this patched copy.
pub fn ways(phone: &Phone, game: &Installed, known: bool) -> Ways {
    let unreal = match &game.unreal {
        Ok(unreal) => unreal,
        Err(reason) => {
            return Strategy::ALL.map(|way| (way, Err(reason.clone()))).into();
        }
    };
    let check = |way| {
        if phone.sdk < OLDEST {
            return Err("Android 7 or newer is needed.");
        }
        if !unreal.abis.contains(&game.abi) {
            return Err("Android runs this game as another architecture than its engine library.");
        }
        match way {
            Strategy::Patched if !unreal.patched => Err("The installed game is the original."),
            Strategy::Patched if !known => Err(
                "This copy was patched elsewhere. Connect from there, or patch the original again.",
            ),
            Strategy::Patched => Ok(()),
            // Two bridges would disturb each other.
            _ if unreal.patched => Err("The game already contains the bridge."),
            Strategy::Attach | Strategy::RunAs if !unreal.debuggable => {
                Err("Its developer did not leave it debuggable, as usual for released games.")
            }
            Strategy::Attach if phone.sdk < ATTACH => Err("Android 8 or newer is needed."),
            Strategy::Root if phone.root == Root::None => Err("The phone is not rooted."),
            _ => Ok(()),
        }
    };
    let all = Strategy::ALL.into_iter();
    all.map(|way| (way, check(way).map_err(str::to_owned)))
        .collect()
}

/// Those that can be tried, the best one first.
pub fn usable(ways: &Ways) -> Vec<Strategy> {
    ways.iter()
        .filter(|(_, open)| open.is_ok())
        .map(|(way, _)| *way)
        .collect()
}

/// Whether a copy with the bridge can be made, for games that nothing else opens.
pub fn patchable(phone: &Phone, game: &Installed) -> Result<()> {
    let unreal = game.unreal.as_ref().map_err(String::clone)?;
    if unreal.patched {
        return Err("This game is already patched.".into());
    }
    if phone.sdk < OLDEST {
        return Err("Android 7 or newer is needed.".into());
    }
    if !game.abi.starts_with("arm") {
        return Err("Only the ARM versions of games can be patched.".into());
    }
    Ok(())
}

/// Files that Android deletes together with an app, although it needs them.
pub fn obb(device: &Device, package: &str) -> Vec<String> {
    let folder = format!("/sdcard/Android/obb/{package}");
    let list = device.shell(&format!("ls -1 {} 2>/dev/null; true", quoted(&folder)));
    let list = list.unwrap_or_default();
    let names = list
        .lines()
        .filter(|name| name.ends_with(".obb") && !name.contains('/'));
    names.map(|name| format!("{folder}/{name}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(change: impl FnOnce(&mut Installed, &mut Unreal)) -> Installed {
        let mut unreal = Unreal {
            major: Some(5),
            abis: vec!["arm64-v8a".into()],
            ..Default::default()
        };
        let mut game = Installed {
            package: "com.example.game".into(),
            version: "1.0".into(),
            apks: vec!["/data/app/x/base.apk".into()],
            abi: "arm64-v8a".into(),
            running: false,
            unreal: Err(String::new()),
        };
        change(&mut game, &mut unreal);
        if game.unreal == Err(String::new()) {
            game.unreal = Ok(unreal);
        }
        game
    }

    fn phone(sdk: u32, root: Root) -> Phone {
        Phone {
            sdk,
            root,
            abis: vec!["arm64-v8a".into()],
            ..Default::default()
        }
    }

    #[test]
    fn every_kind_of_game_has_its_way() {
        use Strategy::{Attach, Patched, RunAs};
        let usable = |phone: &Phone, game: &Installed, known| usable(&ways(phone, game, known));
        let released = game(|_, _| ());
        let debuggable = game(|_, unreal| unreal.debuggable = true);
        let patched = game(|_, unreal| (unreal.patched, unreal.debuggable) = (true, true));
        let plain = phone(36, Root::None);
        // A released game on a normal phone: only a patched copy helps.
        assert_eq!(usable(&plain, &released, false), []);
        assert_eq!(patchable(&plain, &released), Ok(()));
        assert_eq!(usable(&plain, &debuggable, false), [Attach, RunAs]);
        assert_eq!(usable(&phone(25, Root::None), &debuggable, false), [RunAs]);
        assert_eq!(usable(&phone(23, Root::Su), &debuggable, false), []);
        assert_eq!(
            usable(&phone(36, Root::Su), &released, false),
            [Strategy::Root]
        );
        assert_eq!(
            usable(&phone(30, Root::Shell), &debuggable, false),
            [Attach, RunAs, Strategy::Root]
        );
        // Never a second bridge, also not with root.
        assert_eq!(usable(&phone(36, Root::Su), &patched, true), [Patched]);
        assert_eq!(usable(&phone(36, Root::Su), &patched, false), []);
        assert!(patchable(&plain, &patched).is_err());
        let blocked = game(|game, _| game.unreal = Err(inspector::BLOCKED.into()));
        assert_eq!(usable(&phone(36, Root::Su), &blocked, true), []);
        assert_eq!(patchable(&plain, &blocked), Err(inspector::BLOCKED.into()));
        let other = game(|game, _| game.abi = "x86_64".into());
        assert_eq!(usable(&phone(36, Root::Su), &other, false), []);
        assert!(patchable(&plain, &other).is_err());
    }

    #[test]
    fn answers_of_the_phone_are_read() {
        let text = "=Google\n=Pixel 8\r\n=16\n=36\n=arm64-v8a\n=2000\n=\n";
        let phone = Phone::parse(text).unwrap();
        assert_eq!(
            phone.label(),
            "Google Pixel 8 · Android 16 · arm64-v8a · not rooted"
        );
        assert_eq!(phone.sdk, 36);
        let rooted =
            Phone::parse("=Google\n=Google X\n=11\n=30\n=x86_64,arm64-v8a\n=2000\n=/bin/su");
        let rooted = rooted.unwrap();
        assert_eq!((rooted.root, rooted.abis.len()), (Root::Su, 2));
        assert!(rooted.label().starts_with("Google X"));
        assert_eq!(Phone::parse("error"), None);
        assert_eq!(
            sorted("package:/a/split_config.arm64_v8a.apk\r\npackage:/a/base.apk\n"),
            ["/a/base.apk", "/a/split_config.arm64_v8a.apk"]
        );
    }
}
