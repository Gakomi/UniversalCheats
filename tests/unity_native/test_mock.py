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
STRIPPED = MONO = False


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


def refused(t, text, wanted):
    t.ask(text)
    message(t, wanted)


def connect(t):
    t.accept(20)
    t.wait()
    assert set(t.state) == {"scale", "speed_available", "rows", "message", "matches", "searching", "can_back", "scan"}, t.state.keys()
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
    "state": ("Enum", "Falling"),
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
    # Vectors would fill the list, so they need a name.
    t.send("class", "Hero")
    t.wait(lambda s: HERO + "position.z" in fields(t), 5, "a vector")
    assert fields(t)[HERO + "position.z"]["value"] == "9.25"
    t.send("class")
    t.wait(lambda s: len(fields(t)) > 20 and HERO + "position.z" not in fields(t))


def test_edits(t):
    rows = fields(t)
    new = {"health": "-7", "speed": "0.1", "score": "1e-05", "alive": "True", "gold": "-9000000000000000000", "huge": "9000000000000000000",
           "tiny": "127", "title": 'new "ß" \\ 🐉\n', "Level": "9", "ammo[2]": "34", "stats.inner.deep": "-44", "items[1].count": "63",
           "state": "Running", 'counts["wood"]': "2147483647"}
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
    state = rows[HERO + "state"]["id"]
    t.send("field", state, "Enum", "Flying")
    message(t, "This choice does not exist. Enter one of its names.")
    t.send("field", state, "Enum", " idle ")
    t.wait(lambda s: value(t, "field", state) == "Idle")
    t.send("field", "1:2:3.4", "Int", "1")
    message(t, "This value disappeared. Scan again.")
    assert value(t, "field", health) == "-7"
    for name, (kind, text) in HEALTHY.items():
        t.send("field", rows[HERO + name]["id"], kind, text)
    t.wait(lambda s: value(t, "field", health) == "100")


def test_scans(t):
    t.send("view", "match")
    refused(t, "next exact 100", "Start with First Scan.")
    assert t.scan("first exact 100")[0] == 2 and matches(t) == {HERO + "health", HERO + "speed"}, matches(t)
    report = t.state["scan"]
    assert (report["engine"], report["generation"], report["objects"], report["lost"]) == ("Unity Mono" if MONO else "Unity IL2CPP", 1, 1, 0), report
    assert abs(report["time"] - time.time()) < 5 and report["done"] == report["total"] > 0 and not report["cut"], report
    # 100, then 90, then 80: every scan compares with the one before.
    act(t, 1)
    assert t.scan("next decreased")[0] == 1
    row = t.rows("match", "health")[0]
    assert (row["previous"], row["value"]) == ("90", "90"), row
    act(t, 1)
    t.wait(lambda s: t.rows("match", "health")[0]["value"] == "80")
    assert t.rows("match", "health")[0]["previous"] == "90"
    assert t.scan("next decreased_by 10")[0] == 1
    assert t.scan("next unchanged")[0] == 1
    assert t.scan("next exact 80")[0] == 1
    assert t.state["scan"]["generation"] == 5
    refused(t, "next less x", "Enter a number.")
    assert t.scan("next increased")[0] == 0
    assert t.state["can_back"]
    t.ask("back")
    t.wait(lambda s: s["scan"]["generation"] == 5 and not s["can_back"])
    assert matches(t) == {HERO + "health"}
    assert t.scan("next increased")[0] == 0
    # Nothing is left, and nothing comes back.
    assert t.scan("next unknown")[0] == 0
    t.new_scan()
    refused(t, "next exact 80", "Start with First Scan.")
    refused(t, "first changed", "This needs an earlier scan to compare with.")
    assert t.scan("first exact 80")[0] == 1

    assert t.scan("first exact 99.5")[0] == 0 and t.scan("first exact 101.6")[0] == 1 and matches(t) == {HERO + "speed"}
    assert t.scan("first exact 101 tolerance=1")[0] == 1
    assert t.scan("first exact 5000000001")[0] == 1
    # A number that is not known, as with a health bar.
    everything = t.scan("first unknown")[0]
    assert everything > 28, everything
    act(t, 1)
    t.scan("next changed")
    changed = matches(t)
    assert {HERO + "health", HERO + "speed", HERO + "clock", HERO + "falling", CONTROL + "done"} <= changed and HERO + "score" not in changed, changed
    act(t, 1)
    t.scan("next increased_by 1 field=speed")
    assert matches(t) == {HERO + "speed"}, matches(t)
    t.scan("first unknown")
    act(t, 1)
    t.scan("next unchanged")
    assert HERO + "score" in matches(t) and HERO + "health" not in matches(t)
    # Changing a match, and one that is gone.
    t.scan("first exact 1234.5")
    id = t.rows("match")[0]["id"]
    t.send("match", id, "Double", "1")
    t.wait(lambda s: value(t, "match", id) == "1")
    act(t, 2)
    t.wait(lambda s: t.rows("match")[0].get("gone"), 5, "dead match")
    assert t.rows("match")[0]["previous"] == "1234.5" and t.rows("match")[0]["name"] == "score"
    t.send("match", id, "Double", "2")
    message(t, "This value disappeared. Scan again.")
    assert t.scan("next unknown")[0] == 0 and t.state["scan"]["lost"] == 1


def test_types(t):
    assert t.scan("first exact falling")[0] == 1 and matches(t) == {HERO + "state"}
    act(t, 1)
    assert t.scan("next changed")[0] == 1
    row = t.rows("match")[0]
    assert (row["kind"], row["previous"], row["value"]) == ("Enum", "Running", "Running"), row
    assert t.scan("next exact 2")[0] == 0 and t.scan("first exact 2 kind=Enum")[0] == 1
    assert t.scan("first exact BAG")[0] == 1 and matches(t) == {HERO + "bag.label"}
    row = t.rows("match")[0]
    t.send("match", row["id"], "String", "pouch")
    t.wait(lambda s: t.rows("match")[0]["value"] == "pouch")
    assert t.rows("match")[0]["previous"] == "bag"
    assert t.scan("next changed")[0] == 1 and t.scan("next exact pouch")[0] == 1
    assert t.scan("first unknown kind=Text")[0] == 4, matches(t)
    assert t.scan("first exact false")[0] == 1 and matches(t) == {HERO + "alive"}
    assert t.scan("first exact 9.25")[0] == 1 and matches(t) == {HERO + "position.z"}
    assert t.scan("first greater 7.25 kind=Decimal field=position")[0] == 2
    # Neither smaller nor larger than anything, but still there.
    t.scan("first unknown kind=Float field=speed")
    act(t, 12)
    t.wait(lambda s: t.rows("match")[0]["value"] == "NaN")
    assert t.scan("next changed")[0] == 1 and t.scan("next unchanged")[0] == 1 and t.scan("next exact nan")[0] == 1
    assert t.scan("next greater 0")[0] == 0
    act(t, 2)


def test_names(t):
    # Names as they are shown, in any case.
    assert t.scan("first unknown class=enemy")[0] == 2 and matches(t) == {"Enemy/Game.Enemy.health"}
    assert t.scan("first unknown object=label")[0] == 1 and matches(t) == {"Label/UnityEngine.UI.Text.m_FontSize"}
    assert t.scan("first unknown field=ITEMS[1]")[0] == 1 and matches(t) == {HERO + "items[1].count"}
    assert t.scan("first exact 24")[0] == 0, "engine classes only if they are looked for"
    t.scan("first unknown kind=Int")
    assert t.scan("next unknown class=player field=items")[0] == 2
    assert t.scan("next unknown object=enemy")[0] == 0, "a next scan never looks for more"


def test_objects(t):
    assert t.scan("first exact 100 scope=object")[0] > 20
    # Only the hits are shown, and the enemies are gone.
    assert matches(t) == {HERO + "health", HERO + "speed"} and t.state["scan"]["objects"] == 1, matches(t)
    count = t.state["matches"]
    assert t.scan("next exact 62 scope=object")[0] == count and matches(t) == {HERO + "items[1].count"}, matches(t)
    assert t.scan("next exact 1234.5 scope=object field=score")[0] == count
    assert t.scan("next exact 62")[0] == 1
    # From single values to whole objects.
    assert t.scan("first unknown kind=Int")[0] > 10 and t.state["scan"]["objects"] == 4, t.state["scan"]
    count = t.scan("next exact 82 scope=object")[0]
    assert count == 1 and matches(t) == {"Enemy/Game.Enemy.health"} and t.state["scan"]["objects"] == 1
    assert t.scan("first exact 987654 scope=object")[0] == 0 and t.state["scan"]["objects"] == 0


def test_limits(t):
    act(t, 8)
    assert t.scan("first exact 777")[0] == 200000 and len(t.rows("match")) == 500 and t.state["scan"]["cut"]
    assert t.scan("first exact 777 limit=1000")[0] == 1000
    assert t.scan("next unknown")[0] == 1000 and not t.state["scan"]["cut"]
    assert t.scan("first exact 777 scope=object limit=3000")[0] == 3000
    assert t.scan("first exact 776 scope=object limit=3000")[0] == 0 and t.state["scan"]["cut"]
    assert t.scan("first unknown limit=9999999")[0] == 500000 and len(t.rows("match")) == 500
    # Stopped, the candidates of the last scan are still there.
    report = t.state["scan"]
    t.ask("next exact 777", "stop")
    t.wait()
    assert not t.state["searching"]
    assert t.state["matches"] == 500000 and t.state["scan"] == report, t.state["scan"]
    t.ask("next unknown", "next unknown")
    message(t, "The previous scan is still running.")
    t.wait(lambda s: s["scan"]["generation"] == 2, 20, "the first of two")
    t.new_scan()
    t.ask("first unknown limit=500000", "stop")
    t.wait()
    assert not t.state["searching"]
    assert t.state["matches"] == 0 and t.state["scan"]["generation"] == 0, t.state["scan"]
    # Another scene while a first scan runs: it starts over.
    done = int(value(t, "path", CONTROL + "done"))
    t.send("path", CONTROL + "action", "Int", "3")
    t.ask("first unknown limit=500000")
    expect(t, CONTROL + "done", str(done + 1))
    t.wait(lambda s: s["scan"]["generation"] == 1, 30, "a scan of the new scene")
    assert t.scan("next unknown")[0] == 500000 and t.state["scan"]["lost"] == 0, t.state["scan"]
    # The game frees the memory while a scan runs.
    t.ask("next unchanged")
    act(t, 9)
    t.wait(lambda s: not s["searching"], 20)
    time.sleep(0.5)
    assert t.scan("next unchanged")[0] < 100
    t.scan("first unknown")
    t.new_scan()
    # Another scene afterwards: its objects are others.
    t.scan("first exact 100")
    act(t, 3)
    t.wait(lambda s: all(r.get("gone") for r in t.rows("match")), 5, "gone")
    assert t.scan("next exact 100")[0] == 0 and t.state["scan"]["lost"] == 2
    assert t.scan("first exact 100")[0] == 2


def test_locks(t):
    pin(t, HERO + "falling", HERO + "clock")
    t.scan("first unknown")
    act(t, 1)
    t.scan("next decreased")
    row = t.rows("match", "falling")[0]
    t.send("match", row["id"], "Int", "5", op="lock")
    time.sleep(0.3)
    t.wait()
    # The game counts down in between.
    for _ in range(4):
        t.wait()
        assert value(t, "path", HERO + "falling") in ("5", "4"), value(t, "path", HERO + "falling")
    # It stays locked when the results are replaced.
    t.scan("first exact 123456")
    assert value(t, "path", HERO + "falling") in ("5", "4") and value(t, "match", row["id"]) in ("5", "4")
    t.send("match", row["id"], "Float", "5", op="lock")
    message(t, "Value changed type")
    t.send("match", row["id"], op="unlock")
    t.wait(lambda s: value(t, "path", HERO + "falling") not in ("5", "4", None))
    # The name of an enum's number
    pin(t, HERO + "state")
    t.send("path", HERO + "state", "Enum", "Idle", op="lock")
    expect(t, HERO + "state", "Idle")
    act(t, 1)
    time.sleep(0.4)
    expect(t, HERO + "state", "Idle")
    t.send("path", HERO + "state", op="unlock")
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
        t.ask("new")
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
    t.scan("first unknown")
    run = t.state["scan"]["run"]
    t.close()
    start = time.time()
    connect(t)
    assert time.time() - start < 6
    assert not [r for r in t.rows("path") if not r["id"].startswith(CONTROL)] and not t.rows("match")
    # Candidates belong to a connection.
    scan = t.state["scan"]
    assert scan["run"] and scan["run"] != run and scan["generation"] == 0 and t.state["matches"] == 0, scan
    refused(t, "next unchanged", "Start with First Scan.")
    # Nothing of the previous connection is left in the game.
    time.sleep(0.5)
    t.wait()
    t.ask("new")
    t.wait(lambda s: int(value(t, "path", CONTROL + "handles")) < 60, 10, "handles left " + value(t, "path", CONTROL + "handles"))


def main():
    global STRIPPED, MONO
    folder, mode = pathlib.Path(sys.argv[1]).resolve(), sys.argv[2]
    STRIPPED, MONO = mode == "stripped", mode == "mono"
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
