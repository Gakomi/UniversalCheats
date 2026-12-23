"""Tests the bridge with the runtime and game of mock_runtime.cpp.

    python3 test_mock.py FOLDER MODE     see run.sh, which builds the folder

MODE is il2cpp, stripped (without managed methods of the engine), mono, or
hidden (a runtime without exports).
"""
import os
import pathlib
import re
import subprocess
import sys
import time

from trainer import TOKEN, Trainer

CONTROL = "static/Game.Control."
HERO = "Hero/Game.Player."
STRIPPED = False


class Game:
    def __init__(self, folder, mode, bridge="bridge.so", token=TOKEN):
        runtime = folder / ("libmonobdwgc-2.0.so" if mode == "mono" else "hidden/GameAssembly.so" if mode == "hidden" else "GameAssembly.so")
        env = {**os.environ, "ASAN_OPTIONS": "detect_leaks=0", "UNIVERSALCHEATS_PREFS": str(folder / "prefs.xml")}
        env.pop("UNIVERSALCHEATS_SESSION", None)
        if token:
            env["UNIVERSALCHEATS_SESSION"] = token
        if mode == "stripped":
            env["MOCK_STRIPPED"] = "1"
        self.process = subprocess.Popen([folder / "player", runtime, folder / "UnityPlayer.so", folder / bridge], env=env)

    def __enter__(self):
        return self

    def __exit__(self, *error):
        ended = self.process.poll()
        self.process.kill()
        self.process.wait()
        if ended is not None:
            raise RuntimeError(f"the game crashed with {ended}")


def value(t, group, id):
    return next((r["value"] for r in t.state["rows"] if (r["group"], r["id"]) == (group, id)), None)


def pin(t, *paths):
    for path in paths:
        t.send("track", path)
    t.wait(lambda s: all(value(t, "path", p) is not None for p in paths), 20, f"{paths}")


def expect(t, path, wanted, timeout=15):
    t.wait(lambda s: value(t, "path", path) == wanted, timeout, f"{path} = {wanted}, now {value(t, 'path', path)}")


def message(t, wanted, timeout=5):
    t.wait(lambda s: s["message"] == wanted, timeout, f"message {wanted!r}")


def act(t, action):
    done = int(value(t, "path", CONTROL + "done"))
    t.send("path", CONTROL + "action", "Int", str(action))
    expect(t, CONTROL + "done", str(done + 1))


def fields(t, owner=None):
    return {f'{r["owner"]}/{r["className"]}.{r["name"]}': r for r in t.rows("field") if owner in (None, r["owner"])}


def matches(t):
    return {f'{r["owner"]}/{r["className"]}.{r["name"]}' for r in t.rows("match")}


def connect(t):
    t.accept(20)
    t.wait()
    assert set(t.state) == {"scale", "speed_available", "rows", "message", "matches", "searching"}, t.state.keys()
    assert t.state["scale"] == 1 and t.state["speed_available"] and t.state["message"] == ""
    pin(t, *(CONTROL + name for name in ("action", "done", "saves", "handles")))


# --- Tests, which run in this order in one game --------------------------------


def test_prefs(t):
    t.send("view", "pref")
    t.wait()
    found = {r["name"]: (r["kind"], r["value"]) for r in t.rows("pref")}
    wanted = {"coins": ("Int", "12"), "volume": ("Float", "0.5")}
    if not STRIPPED:
        wanted["name"] = ("String", "Ané & Co")
    assert found == wanted, found
    t.send("lookup", "no such key")
    message(t, "PlayerPrefs key not found")
    t.send("lookup", "hidden")
    t.wait(lambda s: value(t, "pref", "hidden") == "5")
    assert t.state["message"] == ""
    saves = int(value(t, "path", CONTROL + "saves"))
    t.send("pref", "coins", "Int", "20")
    t.send("pref", "volume", "Float", "0.75")
    t.wait(lambda s: value(t, "pref", "coins") == "20" and value(t, "pref", "volume") == "0.75")
    expect(t, CONTROL + "saves", str(saves + 2))
    pin(t, "PlayerPrefs/coins")
    t.send("path", "PlayerPrefs/coins", "Int", "21")
    expect(t, "PlayerPrefs/coins", "21")
    t.send("pref", "coins", "Int", "33", op="lock")
    expect(t, "PlayerPrefs/coins", "33")
    t.send("pref", "coins", op="unlock")
    t.send("untrack", "PlayerPrefs/coins")
    t.wait(lambda s: value(t, "path", "PlayerPrefs/coins") is None)


HEALTHY = {
    "health": ("Int", "100"), "speed": ("Float", "99.6"), "score": ("Double", "1234.5"), "alive": ("Bool", "False"),
    "gold": ("Long", "5000000001"), "huge": ("Long", "3000000000"), "tiny": ("SByte", "-5"), "title": ("String", 'Héro "😀"'),
    "Level": ("Int", "3"), "ammo[0]": ("Int", "31"), "ammo[1]": ("Int", "32"), "ammo[2]": ("Int", "33"),
    "stats.hp": ("Int", "41"), "stats.mana": ("Float", "42.5"), "stats.inner.deep": ("Long", "43"),
    "bag.count": ("Int", "51"), "bag.label": ("String", "bag"),
    "items[0].count": ("Int", "61"), "items[0].label": ("String", "sword"),
    "items[1].count": ("Int", "62"), "items[1].label": ("String", "potion"),
    'counts["wood"]': ("Int", "71"), 'counts["stone/raw"]': ("Int", "73"),
}


def test_inspector(t):
    t.send("view", "field")
    t.wait(lambda s: t.rows("field"), 10, "fields")
    found = fields(t)
    hero = {k.removeprefix(HERO): (r["kind"], r["value"]) for k, r in found.items() if r["owner"] == "Hero"}
    # The time always runs.
    assert hero.pop("clock")[0] == "Float" and hero.pop("falling")[0] == "Int"
    assert hero == HEALTHY, {k: (hero.get(k), HEALTHY.get(k)) for k in hero.keys() | HEALTHY.keys() if hero.get(k) != HEALTHY.get(k)}
    # Everything else: no constants, no engine classes, nothing inactive or unused.
    others = {k for k, r in found.items() if r["owner"] != "Hero"}
    assert others == {"Enemy/Game.Enemy.health"} | {CONTROL + n for n in ("action", "done", "saves", "handles")}, others
    assert sorted(r["value"] for r in t.rows("field") if r["owner"] == "Enemy") == ["81", "82"]
    ids = {r["id"] for r in t.rows("field")}
    assert len(ids) == len(t.rows("field")) and max(map(len, ids)) <= 200
    assert all(set(r) - {"previous"} == {"id", "group", "owner", "className", "instance", "name", "kind", "value"} for r in t.state["rows"])
    t.send("scan")
    time.sleep(0.5)
    t.wait()
    assert {r["id"] for r in t.rows("field")} == ids, "ids changed after another scan"


def test_filter(t):
    for text, wanted in (("ui.TEXT", {"Label/UnityEngine.UI.Text.m_FontSize"}), ("enemy", {"Enemy/Game.Enemy.health"})):
        t.send("class", text)
        t.wait(lambda s: set(fields(t)) == wanted, 5, f"class {text}, now {set(fields(t))}")
    t.send("class")
    t.wait(lambda s: len(fields(t)) > 20)


def test_edits(t):
    rows = fields(t)
    new = {"health": "-7", "speed": "0.1", "score": "1e-05", "alive": "True", "gold": "-9000000000000000000", "huge": "9000000000000000000",
           "tiny": "127", "title": 'new "ß" \\ 🐉\n', "Level": "9", "ammo[2]": "34", "stats.inner.deep": "-44", "items[1].count": "63",
           'counts["wood"]': "2147483647"}
    for name, text in new.items():
        t.send("field", rows[HERO + name]["id"], rows[HERO + name]["kind"], text)
    ids = {name: rows[HERO + name]["id"] for name in new}
    t.wait(lambda s: all(value(t, "field", ids[n]) == v for n, v in new.items()), 5, "edits")
    assert t.state["message"] == ""
    health = ids["health"]
    for kind, text, wanted in (("Int", "2147483648", "Invalid value"), ("Int", "1.5", "Invalid value"), ("Int", "", "Invalid value"),
                               ("Float", "1", "Value disappeared or changed type. Refresh the inspector.")):
        t.send("field", health, kind, text)
        message(t, wanted)
        t.send("view", "field")
    t.send("field", "1:2:3.4", "Int", "1")
    message(t, "This value disappeared. Scan again.")
    assert value(t, "field", health) == "-7"
    for name, (kind, text) in HEALTHY.items():
        t.send("field", rows[HERO + name]["id"], kind, text)
    t.wait(lambda s: value(t, "field", health) == "100")


def test_scans(t):
    t.send("view", "match")
    assert t.search("find", value="100")[0] == 2 and matches(t) == {HERO + "health", HERO + "speed"}, matches(t)
    assert t.search("find", value="99.6")[0] == 1 and matches(t) == {HERO + "speed"}
    assert t.search("find", value="99.5")[0] == 0
    assert t.search("find", value="5000000001")[0] == 1
    t.send("find", value="many")
    message(t, "Enter a number")
    # A number that is not known, as with a health bar.
    everything = t.search("find", value="")[0]
    assert everything > 25, everything
    act(t, 1)
    t.search("filter", "decreased")
    assert matches(t) == {HERO + "health", HERO + "falling"}, matches(t)
    row = t.rows("match", "health")[0]
    assert (row["previous"], row["value"]) == ("90", "90"), row
    act(t, 1)
    t.wait(lambda s: t.rows("match", "health")[0]["value"] == "80")
    assert t.rows("match", "health")[0]["previous"] == "90"
    assert t.search("filter", value="80")[0] == 1
    assert t.search("filter", "increased")[0] == 0
    t.search("find", value="")
    act(t, 1)
    t.search("filter", "changed")
    changed = matches(t)
    assert {HERO + "health", HERO + "speed", HERO + "clock", HERO + "falling", CONTROL + "done"} <= changed and HERO + "score" not in changed, changed
    t.search("find", value="")
    act(t, 1)
    t.search("filter", "unchanged")
    assert HERO + "score" in matches(t) and HERO + "health" not in matches(t)
    # Changing a match, and one that is gone.
    t.search("find", value="1234.5")
    id = t.rows("match")[0]["id"]
    t.send("match", id, "Double", "1")
    t.wait(lambda s: value(t, "match", id) == "1")
    act(t, 2)
    t.wait(lambda s: not t.rows("match"), 5, "dead match")
    t.send("match", id, "Double", "2")
    message(t, "This value disappeared. Scan again.")
    assert t.search("filter", "unchanged")[0] == 0


def test_limits(t):
    act(t, 8)
    assert t.search("find", value="777")[0] == 50000 and len(t.rows("match")) == 500
    assert t.state["message"] == "Too many matches. Change the value in game and scan again."
    assert t.search("find", value="")[0] == 500000 and len(t.rows("match")) == 500
    assert t.state["message"] == "Only the first 500000 values were recorded, so the right one may be missing."
    # The game frees the memory while a scan runs.
    t.send("filter", "unchanged")
    act(t, 9)
    t.wait(lambda s: not s["searching"], 20)
    time.sleep(0.5)
    assert t.search("filter", "unchanged")[0] < 100
    t.search("find", value="")
    t.send("clear")
    t.wait(lambda s: s["matches"] == 0 and not t.rows("match"))


def test_locks(t):
    pin(t, HERO + "falling", HERO + "clock")
    t.search("find", value="")
    act(t, 1)
    t.search("filter", "decreased")
    row = t.rows("match", "falling")[0]
    t.send("match", row["id"], "Int", "5", op="lock")
    time.sleep(0.3)
    t.wait()
    # The game counts down in between.
    for _ in range(4):
        t.wait()
        assert value(t, "path", HERO + "falling") in ("5", "4"), value(t, "path", HERO + "falling")
    # It stays locked when the results are replaced.
    t.search("find", value="123456")
    assert value(t, "path", HERO + "falling") in ("5", "4") and value(t, "match", row["id"]) in ("5", "4")
    t.send("match", row["id"], "Float", "5", op="lock")
    message(t, "Value changed type")
    t.send("match", row["id"], op="unlock")
    t.wait(lambda s: value(t, "path", HERO + "falling") not in ("5", "4", None))
    t.send("match", "1:2:3.4", "Int", "5", op="lock")
    message(t, "This value disappeared. Scan again.")


def test_paths(t):
    paths = {
        HERO + "bag.count": "51", HERO + "items[1].count": "62", HERO + 'counts["stone/raw"]': "73", "hero/player.HEALTH": "100",
        "Hero/Game.Creature.health": "100", HERO + "<Level>k__BackingField": "3", "Player.stats.inner.deep": "43",
        "Enemy/Game.Enemy.health": "81", "Enemy/Game.Enemy.health [2]": "82",
    }
    act(t, 2)
    pin(t, *paths)
    for path, wanted in paths.items():
        assert value(t, "path", path) == wanted, (path, value(t, "path", path))
    for path in ("nothing", ".x", "Player."):
        t.send("track", path)
        message(t, "Enter a path such as PlayerStats.hp")
        t.send("clear")
        message(t, "")
    # The game puts another object in the place of the bag.
    t.send("path", HERO + "bag.count", "Int", "55")
    expect(t, HERO + "bag.count", "55")
    act(t, 4)
    expect(t, HERO + "bag.count", "52", 3)
    # The potion moves to another place in its list, which gets a new array.
    act(t, 5)
    act(t, 5)
    time.sleep(1)
    t.wait()
    assert value(t, "path", HERO + "items[1].count") == "62", [r for r in t.rows("path") if "items" in r["id"]]
    t.send("path", HERO + "items[1].count", "Int", "1")
    expect(t, HERO + "items[1].count", "1")
    # Pinned from a list: the second enemy, although its path fits the first.
    t.send("view", "field")
    t.send("scan")
    t.wait(lambda s: len(t.rows("field", "health")) == 3)
    enemy = next(r for r in t.rows("field", "health") if r["value"] == "82")
    t.send("track", "Enemy/Enemy.health", "field", enemy["id"])
    expect(t, "Enemy/Enemy.health", "82", 2)
    t.send("untrack", "Enemy/Enemy.health")
    # Locked by path, before and after the hero is replaced.
    t.send("path", "Hero/Game.Creature.health", "Int", "4242", op="lock")
    expect(t, "hero/player.HEALTH", "4242", 3)
    act(t, 2)
    expect(t, "hero/player.HEALTH", "4242")
    expect(t, HERO + "bag.count", "51")
    # Gone for a while.
    act(t, 10)
    t.wait(lambda s: value(t, "path", HERO + "bag.count") is None, 3, "dead pin")
    act(t, 11)
    expect(t, "hero/player.HEALTH", "4242", 12)
    # Another scene.
    act(t, 3)
    for path, wanted in {**paths, "hero/player.HEALTH": "4242", "Hero/Game.Creature.health": "4242"}.items():
        expect(t, path, wanted)
    t.send("path", "Hero/Game.Creature.health", op="unlock")
    for path in paths:
        t.send("untrack", path)
    t.wait(lambda s: value(t, "path", "Player.stats.inner.deep") is None)
    # A lock that was saved for something which does not exist yet.
    act(t, 10)
    t.send("path", HERO + "health", "Int", "9", op="lock")
    act(t, 11)
    expect(t, HERO + "health", "9", 12)
    t.send("path", HERO + "health", op="unlock")


def test_speed(t):
    t.raw({"cmd": "set_speed", "speed": 1.5})
    t.wait(lambda s: s["scale"] == 1.5)
    t.raw({"cmd": "set_speed", "speed": 1})
    t.wait(lambda s: s["scale"] == 1)
    t.send("scale", value="3")
    t.wait(lambda s: s["scale"] == 3)
    t.send("scale", value="11")
    message(t, "Expected 0–10")
    t.send("scale", "", "Float", "2.5", op="lock")
    t.wait(lambda s: s["scale"] == 2.5)


def test_pause(t):
    beats = t.beats
    act_at = time.time()
    t.send("path", CONTROL + "action", "Int", "6")
    while t.beats < beats + 2:
        t.poll()
        assert time.time() < act_at + 5, "no beat while the game hangs"
    t.wait(timeout=5)


def test_exception(t):
    act(t, 7)
    clock = float(value(t, "path", HERO + "clock"))
    t.wait(lambda s: float(value(t, "path", HERO + "clock")) > clock)


def test_flood(t):
    # As after starting the trainer with many saved values.
    paths = [f"Nobody{i}/Game.Player.health" for i in range(900)]
    t.raw(*({"type": "unity", "action": "track", "id": p, "kind": "", "value": ""} for p in paths))
    act(t, 1)
    t.raw(*({"type": "unity", "action": "untrack", "id": p, "kind": "", "value": ""} for p in paths))
    # Unknown and broken messages are ignored.
    t.raw({"type": "unity", "action": "dance"}, {"cmd": "set_speed", "speed": 99}, [], {"type": "other", "more": {"a": [1, None, True]}})
    t.socket.sendall(b"not json\n{\n\n")
    act(t, 1)


def test_reconnect(t):
    t.search("find", value="")
    t.close()
    start = time.time()
    connect(t)
    assert time.time() - start < 6
    assert not [r for r in t.rows("path") if not r["id"].startswith(CONTROL)] and not t.rows("match")
    # Nothing of the previous connection is left in the game.
    time.sleep(0.5)
    t.wait()
    t.send("clear")
    t.wait(lambda s: int(value(t, "path", CONTROL + "handles")) < 60, 10, "handles left " + value(t, "path", CONTROL + "handles"))


def main():
    global STRIPPED
    folder, mode = pathlib.Path(sys.argv[1]).resolve(), sys.argv[2]
    STRIPPED = mode == "stripped"
    (folder / "prefs.xml").write_text(
        '<?xml version="1.0" encoding="utf-8" standalone="yes" ?>\n<map>\n    <int name="coins" value="12" />\n'
        '    <float name="volume" value="0.5" />\n    <string name="name">An&#233;%20%26%20Co</string>\n'
        '    <int name="__UNITY_PLAYERPREFS_VERSION__" value="1" />\n    <int name="deleted" value="1" />\n</map>\n')
    t = Trainer()
    if mode == "hidden":
        with Game(folder, mode):
            t.accept(20)
            message(t, "This game hides its IL2CPP functions, so its values cannot be read.", 10)
        return
    if mode == "il2cpp":
        # The token as the patcher writes it, and none at all.
        data = (folder / "bridge.so").read_bytes()
        assert len(re.findall(rb"/@{48}\0", data)) == 1
        (folder / "patched.so").write_bytes(data.replace(b"/" + b"@" * 48, TOKEN.encode()))
        with Game(folder, mode, "patched.so", token=None):
            t.accept(20)
        with Game(folder, mode, token=None):
            try:
                t.accept(4)
                raise AssertionError("connected without a token")
            except TimeoutError:
                pass
    with Game(folder, mode):
        connect(t)
        for name, test in list(globals().items()):
            if name.startswith("test_"):
                start = time.time()
                test(t)
                print(f"  {mode} {name[5:]} {time.time() - start:.1f} s", flush=True)


main()
