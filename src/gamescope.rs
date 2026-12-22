//! Steam Deck Gaming Mode. Steam names the app to show and Gamescope shows the
//! most recently mapped window with that app's ID. Releases up to 3.17.0 ignore
//! minimizing, and none reorder windows when one is raised. So the trainer has
//! to unmap its window, and the game's window needs the ID Steam expects.
use std::fs;
use x11rb::{
    connection::Connection,
    protocol::{
        res::{ClientIdMask, ClientIdSpec, ConnectionExt as _},
        xproto::{Atom, AtomEnum, ConnectionExt as _, MapState, PropMode, WindowClass},
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

const STEAM_UI: u32 = 769;

pub struct Windows {
    connection: RustConnection,
    root: u32,
    tag: Atom,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Window {
    id: u32,
    own: bool,
    shown: bool,
    /// App whose Steam process started this window's program.
    app: Option<u32>,
    /// `STEAM_GAME`, which Steam's overlay sets from `SteamGameId`.
    tag: Option<u32>,
}

impl Windows {
    pub fn connect() -> Option<Self> {
        let (connection, screen) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        let tag = connection.intern_atom(false, b"STEAM_GAME").ok()?;
        let tag = tag.reply().ok()?.atom;
        Some(Self {
            connection,
            root,
            tag,
        })
    }

    /// Puts trainer and game under the app Steam is running. Returns whether
    /// the game has a window that can take the trainer's place.
    pub fn align(&self, connected: bool) -> bool {
        let (changes, game) = plan(app_id(std::process::id()), connected, &self.list());
        for (window, app) in changes {
            let _ = self.connection.change_property32(
                PropMode::REPLACE,
                window,
                self.tag,
                AtomEnum::CARDINAL,
                &[app],
            );
        }
        let _ = self.connection.flush();
        game
    }

    fn list(&self) -> Vec<Window> {
        let tree = self.connection.query_tree(self.root).ok();
        let Some(tree) = tree.and_then(|t| t.reply().ok()) else {
            return vec![];
        };
        // A window may close at any time, which is no failure.
        tree.children
            .into_iter()
            .filter_map(|id| self.window(id))
            .collect()
    }

    fn window(&self, id: u32) -> Option<Window> {
        let c = &self.connection;
        let attributes = c.get_window_attributes(id).ok()?;
        let size = c.get_geometry(id).ok()?;
        let tag = c
            .get_property(false, id, self.tag, AtomEnum::CARDINAL, 0, 1)
            .ok()?;
        let mask = ClientIdMask::LOCAL_CLIENT_PID;
        let pid = c
            .res_query_client_ids(&[ClientIdSpec { client: id, mask }])
            .ok()?;
        let attributes = attributes.reply().ok()?;
        let size = size.reply().ok()?;
        let tag = tag.reply().ok()?.value32().and_then(|mut v| v.next());
        let pid = pid.reply().ok()?;
        let pid = *pid.ids.iter().find_map(|id| id.value.first())?;
        if attributes.class != WindowClass::INPUT_OUTPUT
            || attributes.override_redirect
            || size.width.max(size.height) <= 1
        {
            return None;
        }
        Some(Window {
            id,
            own: pid == std::process::id(),
            shown: attributes.map_state == MapState::VIEWABLE,
            app: app_id(pid),
            tag: tag.filter(|n| *n != 0),
        })
    }
}

/// The windows to tag, and whether the game has one.
fn plan(own: Option<u32>, connected: bool, windows: &[Window]) -> (Vec<(u32, u32)>, bool) {
    let games = || {
        windows.iter().filter(|w| {
            !w.own && w.shown && w.tag != Some(STEAM_UI) && (w.app.is_some() || own.is_none())
        })
    };
    let game = games().next().is_some();
    let Some(own) = own else {
        return (vec![], game);
    };
    // The trainer starts Steam games with their own ID, which the overlay puts
    // on the window. Steam however runs both as the trainer's shortcut.
    let mut changes: Vec<_> = games()
        .filter(|w| w.app == Some(own) && w.tag.is_some_and(|tag| tag != own))
        .map(|w| (w.id, own))
        .collect();
    // A game launched by Steam is an app of its own, so join that instead.
    let steam = games().filter_map(|w| w.app).next_back();
    let target = steam
        .filter(|_| connected && !games().any(|w| w.app == Some(own)))
        .unwrap_or(own);
    changes.extend(
        windows
            .iter()
            .filter(|w| w.own && w.tag.unwrap_or(own) != target)
            .map(|w| (w.id, target)),
    );
    (changes, game)
}

/// Finds the Steam app of a process the way Gamescope does.
fn app_id(pid: u32) -> Option<u32> {
    if let Ok(groups) = fs::read_to_string(format!("/proc/{pid}/cgroup"))
        && let Some(app) = groups.lines().find_map(scope_app)
    {
        return Some(app);
    }
    let (mut found, mut next) = (None, pid);
    while next != 0 {
        let Ok(stat) = fs::read(format!("/proc/{next}/stat")) else {
            break;
        };
        let Some((name, parent)) = parse_stat(&String::from_utf8_lossy(&stat)) else {
            break;
        };
        if name == "reaper" {
            let line = fs::read(format!("/proc/{next}/cmdline")).unwrap_or_default();
            found = reaper_app(&line).or(found);
        }
        next = parent;
    }
    found
}

fn scope_app(line: &str) -> Option<u32> {
    let scope = line.rsplit('/').next()?.strip_suffix(".scope")?;
    let (app, _) = scope.strip_prefix("app-steam-app")?.split_once('-')?;
    app.parse().ok().filter(|app| *app != 0)
}

fn parse_stat(stat: &str) -> Option<(String, u32)> {
    let (head, tail) = stat.rsplit_once(')')?;
    let parent = tail.split_whitespace().nth(1)?.parse().ok()?;
    Some((head.split_once('(')?.1.to_owned(), parent))
}

fn reaper_app(line: &[u8]) -> Option<u32> {
    line.split(|b| *b == 0)
        .map(String::from_utf8_lossy)
        .skip_while(|arg| arg != "SteamLaunch")
        .take_while(|arg| arg != "--")
        .find_map(|arg| arg.strip_prefix("AppId=")?.parse().ok())
        .filter(|app| *app != 0)
}

#[test]
fn steam_apps_are_read_like_gamescope_does() {
    let scope = "0::/user.slice/app.slice/app-steam-app3000000001-4711.scope";
    assert_eq!(scope_app(scope), Some(3_000_000_001));
    assert_eq!(scope_app("0::/app.slice/app-steam@88e1.service"), None);
    assert_eq!(
        parse_stat("42 (My (odd) game) S 7 42 42 0"),
        Some(("My (odd) game".into(), 7))
    );
    let line = b"/x/reaper\0SteamLaunch\0AppId=2222\0--\0game\0AppId=5\0";
    assert_eq!(reaper_app(line), Some(2222));
    assert_eq!(reaper_app(b"/x/reaper\0--\0AppId=5\0"), None);
}

#[test]
fn windows_follow_the_app_steam_runs() {
    let trainer = Window {
        id: 1,
        own: true,
        app: Some(30),
        ..Default::default()
    };
    let window = |app, tag| Window {
        id: 2,
        shown: true,
        app,
        tag,
        ..Default::default()
    };
    let run = |own, connected, trainer: &Window, game: &Window| {
        plan(own, connected, &[trainer.clone(), game.clone()])
    };
    // Started by the trainer: the game's window joins the shortcut.
    let direct = window(Some(30), Some(22));
    assert_eq!(
        run(Some(30), false, &trainer, &direct),
        (vec![(2, 30)], true)
    );
    let done = window(Some(30), Some(30));
    assert_eq!(run(Some(30), true, &trainer, &done), (vec![], true));
    // Started by Steam: the trainer joins the game, and leaves it afterwards.
    let steam = window(Some(22), Some(22));
    assert_eq!(run(Some(30), false, &trainer, &steam), (vec![], true));
    assert_eq!(run(Some(30), true, &trainer, &steam), (vec![(1, 22)], true));
    let joined = Window {
        tag: Some(22),
        ..trainer.clone()
    };
    assert_eq!(run(Some(30), true, &joined, &steam), (vec![], true));
    assert_eq!(
        plan(Some(30), false, std::slice::from_ref(&joined)),
        (vec![(1, 30)], false)
    );
    // Neither Steam's own windows nor hidden ones can replace the trainer.
    let ui = window(None, Some(STEAM_UI));
    assert!(!run(None, true, &trainer, &ui).1);
    assert!(!run(Some(30), true, &trainer, &window(None, None)).1);
    let hidden = Window {
        shown: false,
        ..direct
    };
    assert_eq!(run(Some(30), true, &trainer, &hidden), (vec![], false));
    // Outside Steam there is no app to correct.
    assert_eq!(
        run(None, true, &trainer, &window(None, Some(22))),
        (vec![], true)
    );
}
