# coding: utf-8
# Tests values.py and choices.py with a small stand-in for Ren'Py, in Python 2.7 and 3:
#   python3 src/bridges/renpy/values_test.py tests/scan_rules.txt
# Without the file, it answers commands like the bridge does, for the test in renpy.rs.
from __future__ import print_function, unicode_literals

import collections
import datetime
import functools
import io
import json
import os
import sys
import threading
import time
import types
import weakref

try:
    assert False
except AssertionError:
    pass
else:
    # As in the Python 2 of Ren'Py, where every test would seem to pass.
    sys.exit("This Python skips assert statements.")

here = os.path.dirname(os.path.abspath(__file__))
python = sys.modules.get("__builtin__") or sys.modules["builtins"]


def load(name):
    out = {"__name__": str(name), "__builtins__": python}
    with io.open(os.path.join(here, name + ".py"), encoding="utf-8") as f:
        source = f.read()
    types.FunctionType(compile(source, name + ".py", "exec", 0, True), out)()
    return out


values, choices = load("values"), load("choices")

ran = []  # Code of the game that a look at its values has run.


# ---- The stand-in ----

class Log(object):
    mutated = {}


def mutator(method):
    @functools.wraps(method, assigned=["__doc__"])
    def do_mutation(self, *args, **kwargs):
        if id(self) not in Log.mutated:
            Log.mutated[id(self)] = weakref.ref(self), self._clean()
        return method(self, *args, **kwargs)
    return do_mutation


class RevertableList(list):
    __setitem__ = mutator(list.__setitem__)

    def _clean(self):
        return [child for child in list.__iter__(self)]


class RevertableDict(dict):
    __setitem__ = mutator(dict.__setitem__)

    def _clean(self):
        return dict((key, child) for key, child in dict.items(self))


class RevertableSet(set):
    pass


class RevertableObject(object):
    def __setattr__(self, name, value):
        object.__setattr__(self, name, value)
    __setattr__ = mutator(__setattr__)

    def _clean(self):
        return self.__dict__.copy()


class StoreDict(dict):
    pass


class StoreModule(object):
    def __init__(self, d):
        object.__setattr__(self, "__dict__", d)

    def __setattr__(self, key, value):
        self.__dict__[key] = value


class Persistent(object):
    def __getattr__(self, name):
        ran.append("persistent " + name)


class ADVCharacter(object):
    pass


class Dissolve(object):
    def __init__(self):
        self.time = 0.5


for cls in (ADVCharacter, Dissolve, RevertableList, RevertableDict, RevertableObject):
    cls.__module__ = str("renpy.engine")


class Game(object):
    """A running game with the given variables."""

    def __init__(self, stores=None, persistent=None, definitions=(), screens=None, **default):
        r = self.renpy = types.ModuleType(str("renpy"))
        for name in ("python", "revertable", "game", "config", "character", "dump",
                     "defaultstore", "minstore", "persistent", "exports"):
            setattr(r, name, types.ModuleType(str("renpy." + name)))
        r.version_tuple = (8, 3, 7, 1)
        r.config.gamedir = "/games/story/game"
        for cls in (RevertableList, RevertableDict, RevertableObject, mutator):
            setattr(r.revertable, cls.__name__ if cls is not mutator else str("mutator"), cls)
        r.character.ADVCharacter = ADVCharacter
        r.defaultstore.eval = eval
        r.defaultstore.engine_flag = False
        r.defaultstore.narrator = ADVCharacter()
        r.dump.definitions = list(definitions)
        r.exports.restart_interaction = lambda: ran.append("restart")
        r.python.store_dicts, r.python.store_modules = {}, {}
        for name, inside in [("store", default)] + list((stores or {}).items()):
            d = r.python.store_dicts[name] = StoreDict(inside)
            r.python.store_modules[name] = StoreModule(d)
        self.store = r.store = r.python.store_modules["store"]
        self.store.__dict__.update(eval=eval, engine_flag=False)
        for name, module in r.python.store_modules.items():
            if name != "store":
                self.store.__dict__[name[6:]] = module
        self.persistent = r.game.persistent = self.store.__dict__["persistent"] = Persistent()
        self.persistent.__dict__.update(persistent or {})
        entry = types.ModuleType(str("entry"))
        scopes = screens or {}
        entries = []
        for name, scope in scopes.items():
            e = types.ModuleType(str("entry"))
            e.displayable = RevertableObject()
            e.displayable.__dict__.update(screen_name=(name,), scope=scope)
            entries.append(e)
        entry.scene_lists = types.ModuleType(str("lists"))
        entry.scene_lists.layers = {"screens": entries}
        r.game.context = lambda: entry
        self.v = values["Values"](r)

    def frame(self):
        return json.loads(self.v.frame(1.0))["state"]

    def tree(self, *opened, **options):
        """The open entries by path."""
        opened = [o if isinstance(o, tuple) else (o, 0) for o in opened]
        self.v.command(dict(cmd="view", tab="tree", open=opened, **options))
        tree = self.frame()["tree"]
        return tree, dict((b["path"], b) for b in tree["open"])

    def rows(self, path, **options):
        return dict((r["name"], r) for r in self.tree(path, **options)[1][path]["rows"])

    def finish(self):
        while self.v.work(1):
            pass

    def find(self, text, within="all", **options):
        self.v.command(dict(cmd="find", text=text, within=within, **options))
        self.finish()
        return self.results()

    def again(self, mode="exact", value="", **options):
        self.v.command(dict(cmd="again", step="next", mode=mode, value=value, **options))
        self.finish()
        return self.results()

    def results(self):
        return [values["join"](result[0].path, result[1]) for result in self.v.found]

    def scan(self, step, mode="exact", value="", **options):
        self.v.command(dict(cmd="scan", step=step, mode=mode, value=value, **options))
        self.finish()
        self.v.command(dict(cmd="view", tab="scan"))
        self.last = self.frame()["unity"]
        return dict((r["id"], r["value"]) for r in self.last["rows"])

    def refused(self, path, value, **options):
        try:
            self.v.change(path, value, **options)
        except values["Refused"] as e:
            return e.args[0]
        raise AssertionError(path + " was changed")


def of_game(cls):
    cls.__module__ = str("store")
    return cls


@of_game
class Plain(RevertableObject):
    def method(self):
        pass


def thing(**inside):
    out = Thing()
    out.__dict__.update(inside)
    return out


@of_game
class Thing(RevertableObject):
    pass


@of_game
class Rules(RevertableObject):
    limit = 9

    def method(self):
        pass


@of_game
class Trap(RevertableObject):
    """Runs code whenever someone looks."""
    shared = 7

    def _trap(name):
        def method(self, *args):
            ran.append(name)
            raise RuntimeError(name)
        return method

    for _name in ("__getattr__ __repr__ __str__ __unicode__ __len__ __iter__ __eq__ __ne__ "
                  "__hash__ __bool__ __nonzero__ __dir__ __contains__ __format__").split():
        locals()[str(_name)] = _trap(_name)
    total = property(_trap("property"))


@of_game
class TrapDict(RevertableDict):
    for _name in ("__iter__ __len__ __getitem__ __repr__ keys values items iteritems get "
                  "__contains__ __eq__ __missing__ __setitem__").split():
        locals()[str(_name)] = lambda self, *args, **_: ran.append("dict") or 1 / 0


@of_game
class TrapList(RevertableList):
    for _name in "__iter__ __len__ __getitem__ __repr__ __eq__ __setitem__".split():
        locals()[str(_name)] = lambda self, *args, **_: ran.append("list") or 1 / 0


@of_game
class Slotted(object):
    __slots__ = [str("hp"), str("empty")]

    def __init__(self):
        self.hp = 5


tests = []


def test(f):
    tests.append(f)
    return f


# ---- Finding variables ----

@test
def every_store_and_persistent_data_is_listed():
    game = Game(
        {"store.gui": dict(size=22), "store.stats": dict(gold=5), "store.stats.deep": dict(a=1),
         "store.audio": dict(theme="a.ogg", _tone=1), "store.updater": dict(x=1)},
        dict(endings=RevertableList([1]), _seen=3, chosen=None),
        [("audio.theme", "game/audio.rpy", 1), ("fade", "renpy/common/00definitions.rpy", 2),
         ("mine", "game/script.rpy", 3), ("af", "game/script.rpy", 4)],
        money=10, name="Eve", bag=RevertableList([1, 2]), nothing=None, _hidden=1,
        fade=Dissolve(), mine=Dissolve(), eve=ADVCharacter(), hero=thing(hp=3),
        flash=Dissolve(), func=lambda: 1, Hero=Plain, Rules=Rules, os=os, af=os, __doc__="x")
    tree, opened = game.tree("", "store.gui", "persistent")
    places = [(s["path"], s["size"]) for s in tree["stores"]]
    # Engine stores only appear with something of the game in them.
    assert places == [("", 8), ("store.audio", 1), ("store.gui", 1), ("store.stats", 1),
                      ("store.stats.deep", 1), ("persistent", 2), ("@screens", 0)], places
    names = [r["name"] for r in opened[""]["rows"]]
    assert names == ["bag", "eve", "hero", "mine", "money", "name", "nothing", "Rules"], names
    assert opened[""]["hidden"] > 5
    assert opened["store.gui"]["rows"] == [
        {"path": "store.gui.size", "name": "size", "kind": "int", "value": 22}]
    assert [r["name"] for r in opened["persistent"]["rows"]] == ["chosen", "endings"]
    # A class only if it has more than methods. Those values are shared and not saved.
    assert game.rows("Rules")["limit"]["fixed"] == "class"
    assert game.find("limit", depth=1) == ["Rules.limit"]
    # Ren'Py's own scripts share the store. What a game makes with them is its own.
    common = "class Gallery(object):\n    slots = 5\n    def show(self): pass\n"
    exec(compile(common, "renpy/common/00gallery.rpy", "exec"), game.store.__dict__)
    exec("class Mine(Gallery):\n    def show(self): pass\n", game.store.__dict__)
    game.store.Gallery.__module__ = game.store.Mine.__module__ = str("store")
    game.store.pictures = game.store.Gallery()
    game.store.pictures.page = 2
    found = game.rows("")
    assert "Gallery" not in found and "pictures" in found
    assert game.find("page", "name", depth=2) == ["pictures.page"]
    assert not game.find("slots", "name", depth=2)
    for name in ("Gallery", "Mine", "pictures"):
        del game.store.__dict__[name]
    # The rest is there on request.
    more = game.rows("", hidden=True)
    assert "_hidden" in more and "fade" not in more and "os" not in more
    more = game.rows("", hidden=True, engine=True)
    kinds = dict((name, more[name]["kind"]) for name in ("fade", "os", "func", "Hero"))
    assert kinds == dict(fade="object", os="module", func="function", Hero="class"), kinds
    # Stores and persistent data have a place of their own.
    assert "persistent" not in more and "gui" not in more
    assert more["engine_flag"]["value"] is False and "engine_flag" not in names
    game.store.engine_flag = True
    assert game.rows("")["engine_flag"]["value"] is True, "changed by the game"
    assert "_seen" in game.rows("persistent", hidden=True)
    # A name of the engine that the game's scripts define again.
    for file in "renpy/common/x.rpy", "game/script.rpy":
        game = Game(definitions=[("narrator", file, 1)], narrator=ADVCharacter())
        assert ("narrator" in game.rows("")) == file.startswith("game"), file


@test
def the_same_name_in_two_places_stays_apart():
    game = Game({"store.a": dict(x=1), "store.b": dict(x=2)}, dict(x=3), x=4, store=5)
    assert sorted(game.find("x", "name")) == ["store.a.x", "store.b.x", "x"]
    assert "persistent.x" in game.find("x", "name", persistent=True)
    for path, value in (("store.a.x", 11), ("x", 14), ("store.store", 15)):
        game.v.change(path, value)
    dicts = game.renpy.python.store_dicts
    assert dicts["store.a"]["x"] == 11 and dicts["store.b"]["x"] == 2
    assert game.store.x == 14 and game.store.__dict__["store"] == 15
    # As a script may write it.
    game.v.change("store.x", 16)
    assert game.store.x == 16


@test
def values_have_their_types():
    game = Game(
        yes=True, whole=5, huge=2 ** 70, real=1.5, nan=float("nan"), text="夏 \"x\"", none=None,
        long_text="a" * 300, pair=(1, "b"), some=RevertableSet([4]), frozen=frozenset([1]),
        table=RevertableDict(a=1), row=RevertableList([1, 2.5, True]), day=datetime.date(2020, 1, 2),
        queue=collections.deque([1]), slotted=Slotted(), named=thing(name="Eve", hp=1),
        half="\udcff")
    rows = game.rows("")
    expected = dict(
        yes=("bool", True, ""), whole=("int", 5, ""), huge=("int", None, "big"),
        real=("float", 1.5, ""), nan=("float", None, "odd"), text=("str", "夏 \"x\"", ""),
        none=("none", None, "none"), long_text=("str", None, "long"), pair=("tuple", None, ""),
        some=("set", None, ""), frozen=("set", None, ""), table=("dict", None, ""),
        row=("list", None, ""), queue=("list", None, ""),
        slotted=("object", None, ""), named=("object", None, ""), half=("str", None, "long"))
    for name, (kind, value, fixed) in expected.items():
        row = rows[name]
        found = row["kind"], row.get("value"), row.get("fixed", "")
        assert found == (kind, value, fixed), (name, found)
    texts = dict((name, rows[name].get("text")) for name in rows)
    assert texts["huge"] == str(2 ** 70) and texts["nan"] == "nan"
    assert texts["row"] == "1, 2.5, True" and texts["table"] == '"a": 1', texts
    assert texts["named"] == "Eve" and rows["named"]["class"] == "Thing"
    assert "2020" in game.rows("", engine=True)["day"]["text"]
    assert rows["row"]["size"] == 3 and rows["slotted"]["size"] == 1
    assert len(texts["long_text"]) < 200


@test
def enums_show_their_member():
    try:
        import enum
    except ImportError:
        return
    Mood = of_game(enum.Enum("Mood", "HAPPY SAD"))
    game = Game(mood=Mood.SAD)
    row = game.rows("")["mood"]
    assert (row["kind"], row["text"], row["fixed"]) == ("enum", "SAD = 2", "enum"), row
    assert game.find("mood", "type") == ["mood"]
    assert game.scan("first", value="sad") == {"mood": "SAD"}


# ---- Looking inside ----

@test
def entries_open_one_level_at_a_time():
    hero = thing(stats=RevertableDict({"str": 5, 3: "x", "ключ \"1\"": 1, (1, "a"): 2, None: 3}),
                 bag=RevertableList([thing(count=4)]), slots=Slotted())
    game = Game(hero=hero)
    _, opened = game.tree("hero", "hero.stats", "hero.bag[0]", "hero.slots", "hero.gone")
    assert sorted(r["path"] for r in opened["hero"]["rows"]) == [
        "hero.bag", "hero.slots", "hero.stats"]
    paths = sorted(r["path"] for r in opened["hero.stats"]["rows"])
    assert paths == ['hero.stats["str"]', 'hero.stats["ключ \\"1\\""]', 'hero.stats[(1,"a",)]',
                     "hero.stats[3]", "hero.stats[None]"], paths
    assert opened["hero.bag[0]"]["rows"][0]["path"] == "hero.bag[0].count"
    assert opened["hero.slots"]["rows"][0]["value"] == 5
    assert opened["hero.gone"] == {"path": "hero.gone", "gone": True}
    # Every path leads back to its value.
    for branch in opened.values():
        for row in branch.get("rows", ()):
            if "value" in row:
                assert game.v.resolve(row["path"])[0][-1] == row["value"], row
    for path in ("", "hero[", "hero.stats[x]", "hero..a", "hero.stats[#-1]", "9", 'hero["a',
                 "hero.stats[#1.5]", "hero.bag[\"0\"]", "persistent", "hero.bag[7]", "hero.stats["):
        if path not in ("", "persistent"):
            try:
                game.v.resolve(path)
            except values["Gone"]:
                continue
            raise AssertionError(path)


@test
def loops_and_shared_objects_are_marked():
    shared = RevertableList([1])
    a, b = thing(name="a", bag=shared), thing(name="b", bag=shared)
    a.friend, b.friend = b, a
    loop = RevertableList()
    loop.append(loop)
    game = Game(a=a, b=b, loop=loop)
    _, opened = game.tree("a", "a.friend", "b", "loop")
    rows = dict((r["path"], r) for branch in opened.values() for r in branch["rows"])
    assert rows["a.friend.friend"]["same"] == "a" and rows["a.friend.friend"]["loop"]
    assert rows["a.friend.bag"]["same"] == "a.bag" and "loop" not in rows["a.friend.bag"]
    assert rows["loop[0]"]["same"] == "loop"
    # A search ends and visits everything once, if possible not by a hidden name.
    game.store._a = a
    assert game.find("a", "value", depth=1, hidden=True)[0] == "a.name"
    found = game.find("", depth=30)
    assert len(found) == len(set(found)) and "a.friend" in found and "b.friend" in found
    assert "a.friend.friend" not in found
    assert game.find("1", "value", depth=30) == ["a.bag[0]"]


@test
def code_of_the_game_never_runs():
    del ran[:]
    trap = Trap()
    trap.__dict__["inside"] = 5
    table, row = TrapDict(), TrapList()
    dict.__setitem__(table, "x", 1)
    list.append(row, 2)
    game = Game(trap=trap, table=table, row=row, persistent_like=Persistent())
    _, opened = game.tree("", "trap", "table", "row", "persistent_like", engine=True, hidden=True)
    assert [r["path"] for r in opened["trap"]["rows"] if "value" in r] == ["trap.inside"]
    assert opened["trap"]["computed"] == ["total"]
    assert opened["table"]["rows"][0]["value"] == 1 and opened["row"]["rows"][0]["value"] == 2
    assert game.find("5", "value", depth=9, engine=True, hidden=True) == ["trap.inside"]
    game.scan("first", "unknown", reach=dict(depth=9, engine=True, hidden=True))
    game.scan("next", "changed")
    for path in ("trap.inside", 'table["x"]', "row[0]"):
        game.v.change(path, 50)
    assert (trap.__dict__["inside"], dict.get(table, "x"), list.__getitem__(row, 0)) == (50,) * 3
    assert ran == [], ran


@test
def large_collections_come_in_pages():
    game = Game(row=RevertableList(range(100000)), text="x" * 5000000,
                table=RevertableDict((n, n) for n in range(50000)))
    _, opened = game.tree(("row", 99950), ("table", 200), ("row", 0))
    assert len(json.dumps(opened)) < 60000
    _, opened = game.tree(("row", 99950))
    rows = opened["row"]["rows"]
    assert opened["row"]["total"] == 100000 and opened["row"]["from"] == 99950
    assert [rows[0]["value"], len(rows)] == [99950, 50]
    _, opened = game.tree(("row", 10 ** 9))
    assert opened["row"]["from"] == 99999
    # One frame has an end, too.
    game = Game(**dict(("t%d" % n, RevertableList(range(1000))) for n in range(60)))
    tree, opened = game.tree(*["t%d" % n for n in range(60)])
    assert tree["full"] and sum(len(b["rows"]) for b in opened.values()) == values["ROWS"]


@test
def an_unchanged_tree_is_sent_once():
    game = Game(money=1)
    game.tree("")
    assert "tree" not in game.frame()
    game.store.money = 2
    assert game.frame()["tree"]["open"][0]["rows"][0]["value"] == 2
    game.v.command(dict(cmd="view", tab="none"))
    game.store.money = 3
    assert "tree" not in game.frame() and game.frame()["store"]["money"] == 3


@test
def variables_of_open_screens_are_shown():
    scope = RevertableDict(page=2, _name="x")
    game = Game(screens={"shop": scope})
    assert [r["path"] for r in game.tree("@screens")[1]["@screens"]["rows"]] == ['@screens["shop"]']
    rows = game.rows('@screens["shop"]')
    assert rows['["page"]']["value"] == 2
    assert game.find("page", "name", screens=True) == ['@screens["shop"]["page"]']
    game.v.change('@screens["shop"]["page"]', 3)
    assert scope["page"] == 3 and ran.pop() == "restart"


# ---- Searching ----

@test
def searches_look_at_names_paths_types_and_values():
    game = Game({"store.gui": dict(gold=1)}, dict(gold=2, best=100),
                gold=100, price=99.6, flag=True, title="The Gold Ship", hundred="100",
                hero=thing(gold=3, bag=RevertableList([100, "gold"])), _gold=4, empty=None)
    find = game.find
    assert sorted(find("gold", "name", depth=2)) == ["gold", "hero.gold", "store.gui.gold"]
    assert sorted(find("gold", depth=2)) == [
        "gold", "hero.bag[1]", "hero.gold", "store.gui.gold", "title"]
    assert find("gold", "name", depth=0) == ["gold", "store.gui.gold"]
    assert sorted(find("hero.", "name", depth=2)) == [
        "hero.bag", "hero.bag[0]", "hero.bag[1]", "hero.gold"]
    assert sorted(find("gui.", "name")) == ["store.gui.gold"]
    assert "_gold" in find("gold", "name", hidden=True)
    assert "persistent.gold" in find("gold", "name", persistent=True)
    # A number finds what a game displays, and texts with it. Quotes only texts.
    assert sorted(find("100", "value", depth=2)) == ["gold", "hero.bag[0]", "hundred", "price"]
    assert find('"100"', "value", depth=2) == ["hundred"]
    assert find("true", "value") == ["flag"]
    assert sorted(find("1", "value")) == ["hundred", "store.gui.gold"]
    assert find("thing", "type") == ["hero"] and find("bool", "type") == ["flag"]
    assert "hero" not in find("", "all", editable=True) and "empty" not in find("", editable=True)
    # Results follow the game.
    find("gold", "name", depth=2)
    game.v.command(dict(cmd="view", tab="tree", open=[]))
    del game.store.__dict__["hero"]
    rows = dict((r["path"], r["kind"]) for r in game.frame()["tree"]["found"]["rows"])
    assert rows == {"gold": "int", "store.gui.gold": "int", "hero.gold": "gone"}, rows


@test
def results_are_searched_again_after_a_change():
    hero = thing(hp=100, bag=RevertableList([100, 7]), name="Eve")
    game = Game(gold=100, price=99.7, other=7, label="100", hero=hero, alive=False)

    def shown():
        game.v.command(dict(cmd="view", tab="tree", open=[]))
        found = game.frame()["tree"]["found"]
        return found, dict((r["path"], r.get("previous")) for r in found["rows"])
    first = ["gold", "hero.bag[0]", "hero.hp", "label", "price"]
    assert sorted(game.find("100", "value", depth=2)) == first
    found, rows = shown()
    assert found["searches"] == 1 and set(rows.values()) == {None}
    # The value from the search stays beside what the game has now.
    game.store.gold, game.store.price, hero.bag[0], hero.hp = 90, 50.5, 110, 90
    game.store.other = 90
    assert shown()[1]["gold"] == "100" and shown()[1]["label"] is None
    # Each search compares with the one before, and looks at nothing else.
    assert sorted(game.again("decreased")) == ["gold", "hero.hp", "price"]
    found, rows = shown()
    assert (found["searches"], found["visited"], rows["price"]) == (2, 5, "99.7")
    assert sorted(game.again("unchanged")) == ["gold", "hero.hp", "price"]
    assert set(shown()[1].values()) == {None}
    assert sorted(game.again("exact", "90")) == ["gold", "hero.hp"]
    game.store.gold = 95
    assert game.again("increased") == ["gold"]
    game.store.gold = 85
    assert game.again("decreased_by", "10") == ["gold"]
    assert shown()[0]["searches"] == 6
    assert game.again("changed") == [] and game.again("unchanged") == []
    # It also goes on from names. Only values can be compared, not what holds them.
    assert sorted(game.find("hero", "name")) == ["hero"] and game.again("unchanged") == []
    assert game.find("alive", "name") == ["alive"]
    game.store.alive = True
    assert game.again("increased") == ["alive"] and shown()[1] == {"alive": "false"}
    assert game.find("eve", "value", depth=1) == ["hero.name"]
    hero.name = "Lucy"
    assert game.again("exact", "lucy") == ["hero.name"]
    # The results stay with another object at the same place, but not without one.
    game.find("hp", "name", depth=1)
    game.store.hero = thing(hp=200)
    assert game.again("increased") == ["hero.hp"]
    del game.store.__dict__["hero"]
    assert game.again("changed") == []
    # A search that has not seen everything says so later as well.
    game.store.row = RevertableList(range(500))
    game.find("", "value", limit=100, depth=1)
    game.again("unchanged")
    assert game.v.finding.cut == "limit"
    # Without results there is nothing to go on with.
    game.v.command(dict(cmd="find"))
    assert game.again("unchanged") == [] and game.v.finding is None


# ---- The choices of a menu ----

def node(kind, **inside):
    """A statement of a script."""
    inside.setdefault("next", None)
    return type(str(kind), (object,), inside)()


def python_node(source):
    return node("Python", code=node("PyCode", source=source))


def jump(target):
    return node("Jump", target=target, expression=False)


def story_of(*block, **labels):
    lines = choices["story"](block, labels.get)
    return lines, ["  " * line.depth + line.text for line in lines]


@test
def a_choice_says_what_it_does():
    call = node("ArgumentInfo", arguments=[(None, '"night"'), ("loud", "True"), (None, "more")],
                starred_indexes=set([2]))
    cellar = node("Label", name="cellar", next=node("Scene", imspec=(("bg", "cellar"), None)))
    cellar.next.next = python_node("lamp = True")
    # What is in the block of an `if` is not reached by following the story.
    cellar.next.next.next = node("If", entries=[("dark", [python_node("fear += 1")])])
    cellar.next.next.next.next = node("Menu", items=[("Above", None, None), ("Up", "True", []),
                                                     ("Down", "lamp", [])])
    lines, text = story_of(
        node("Translate", block=[node("Say", who="l", what="Oh! {b}A ring{/b}\nfor me?")]),
        node("EndTranslate"), node("TranslateSay", who=None, what="Quiet."),
        python_node("\n    # A gift.\n    money -= 100\n    for i in bag:\n        i.age()\n    renpy.pause(1)"),
        node("If", entries=[("love > 5", [python_node("love += 2"), jump("home")]),
                            ("met", [node("Pass")]), ("True", [python_node("love = 0")])]),
        node("While", condition="day < 7", block=[python_node("day += 1")]),
        node("Call", label="station", expression=False, arguments=call),
        node("Call", label="places[0]", expression=True, arguments=None),
        node("Return", expression=None), node("With", expr="dissolve"),
        node("UserStatement", line="play music  theme"), node("Unheard"),
        jump("cellar"), cellar=cellar)
    assert text == [
        'l "Oh! {b}A ring{/b} for me?"', '"Quiet."', "money -= 100", "for i in bag:", "  i.age()",
        "renpy.pause(1)",
        "if love > 5:", "  love += 2", "  jump home", "elif met:", "  pass", "else:",
        "  love = 0", "while day < 7:", "  day += 1", 'call station("night", loud=True, *more)',
        "call expression places[0]", "return", "with dissolve", "play music theme",
        "jump cellar"], text
    assert choices["effects"](lines) == (
        "money -= 100\nfor i in bag:\ni.age()\n… and 3 more")
    assert choices["targets"](lines) == "home, station, cellar"
    # The first place that it goes to in any case is shown, too, until the next menu.
    lines, text = story_of(node("If", entries=[("a", [jump("home")])]), jump("cellar"),
                           cellar=cellar, home=cellar)
    assert text == ["if a:", "  jump home", "jump cellar", "label cellar:", "  scene bg cellar",
                    "  lamp = True", "  if dark:", "    fear += 1", '  menu: "Up", "Down"'], text
    assert choices["effects"](lines) == "lamp = True\nfear += 1 (if dark)"
    # A place that leads to itself, one that does not exist, and none.
    loop = node("Label", name="loop")
    loop.next = node("With", expr="fade")
    loop.next.next = loop.next
    assert len(story_of(jump("loop"), loop=loop)[1]) == choices["NODES"] + 2
    assert story_of(jump("gone"))[1] == ["jump gone"]
    lines, text = story_of(node("Pass"))
    assert (choices["effects"](lines), choices["targets"](lines)) == ("No changes", "N/A")
    # A menu inside of the choice.
    inner = node("Menu", items=[("Why?", None, None), ("Yes", "True", [python_node("a = 1")]),
                                ("No", "met", [node("Pass")])])
    lines, text = story_of(inner)
    assert text == ["menu:", '  "Yes":', "    a = 1", '  "No" if met:', "    pass"], text
    assert choices["effects"](lines) == 'a = 1 ("Yes")'


class ChoiceReturn(object):
    def __init__(self, label, value, location, sensitive=True):
        self.label, self.value, self.location = label, value, location
        self.sensitive = sensitive

    def __call__(self):
        return self.value


def panel_of(game, statement=None):
    """The panel in a game, at a statement of its script."""
    r = game.renpy
    r.ui = types.ModuleType(str("ui"))
    r.ui.ChoiceReturn = ChoiceReturn
    r.substitutions = types.ModuleType(str("substitutions"))
    r.substitutions.substitute = lambda text: (text.replace("[name]", game.store.name), True)
    r.text = types.ModuleType(str("text"))
    r.text.extras = types.ModuleType(str("extras"))
    r.text.extras.filter_text_tags = lambda text, allow: text.replace("{i}", "")
    r.game.script = types.ModuleType(str("script"))
    r.game.script.namemap = {"here": statement}
    r.game.context().current = "here"
    r.config.overlay_functions = []
    return choices["Panel"](r, game.v)


@test
def choices_that_are_not_offered_are_listed():
    block = [node("Pass")]
    menu = node("Menu", items=[
        ("What now?", None, None), ("Talk to {i}[name]", "True", block),
        ("Buy a {{ring}", " money >= 100 ", block), ("Wait", "money", block), ("Go", None, block)])
    on_screen = [("What now?", None), ("Talk", ChoiceReturn("Talk", 1, "here")),
                 ("Wait", ChoiceReturn("Wait", 3, "here", sensitive=False))]
    screens = dict(say=dict(who="Eve"), choice=dict(items=on_screen))
    game = Game(screens=screens, name="Eve", money=40)
    panel = panel_of(game, menu)
    assert panel.on_screen() is on_screen
    found = panel.read(on_screen)
    assert [(c.number, c.text, c.shown, c.condition) for c in found] == [
        (1, "Talk to Eve", True, None), (2, "Buy a {ring}", False, "money >= 100"),
        (3, "Wait", False, "money"), (4, "Go", False, None)]
    # Each leads to its place in the menu. Those of the game do it in its own way.
    assert found[0].action is on_screen[1][1]
    assert [c.action() for c in found] == [1, 2, 3, 4] and found[1].action.location == "here"
    # A screen may make a list of its own, and others use the same name.
    for scope, expected in [
        (dict(_kwargs=dict(items=on_screen), items=list(on_screen)), on_screen),
        (dict(_kwargs=dict(items=on_screen)), on_screen), (dict(items=["key"]), None),
        (dict(items=[("Exit", None)]), None), (dict(items=None), None),
    ]:
        panel = panel_of(Game(screens=dict(x=scope), name="Eve"), menu)
        assert panel.on_screen() is expected, scope
    # Without a menu in the script, there is only what is on screen.
    panel = panel_of(game, node("Python"))
    assert [(c.text, c.shown, c.block) for c in panel.read(on_screen)] == [
        ("Talk", True, None), ("Wait", False, None)]
    assert not ran, ran


@test
def conditions_show_the_present_values():
    hero = thing(love=3, bag=RevertableList(["map", "key"]), stats=RevertableDict(luck=4),
                 trap=Trap(), fun=lambda: ran.append("fun"))
    game = Game({"store.shop": dict(open=False)}, dict(best=5), money=40, met=True, name="Eve",
                nothing=None, hero=hero, used=set(["park"]))
    panel = panel_of(game)
    for condition, now in [
        ("money >= 100 and (met or not money)", "money = 40, met = True"),
        ("hero.love + 1 > 2 and name != 'Bob'", 'hero.love = 3, name = "Eve"'),
        ("'key' in hero.bag and hero.bag[0] == 'x'",
         'hero.bag = ["map", "key"], hero.bag[0] = "map"'),
        ("hero.stats['luck'] or 'park' in used", 'hero.stats["luck"] = 4, used = {"park"}'),
        ("shop.open and persistent.best is nothing",
         "shop.open = False, persistent.best = 5, nothing = None"),
        ("hero.fun() and hero.trap and hero.gone and gone and len(name)", 'name = "Eve"'),
        ("not valid", ""), ("a b", ""),
    ]:
        assert panel.now(condition) == now, (condition, panel.now(condition))
    assert not ran, ran


@test
def a_problem_with_the_panel_does_not_stop_the_game():
    on_screen = [("Talk", ChoiceReturn("Talk", 0, "here"))]
    game = Game(screens=dict(choice=dict(items=on_screen)))
    panel = panel_of(game)
    draw, = game.renpy.config.overlay_functions
    draw()
    assert not game.v.problems, "it is off"
    assert panel.show(True) and not panel.show(True)
    # The stand-in cannot draw anything.
    draw()
    draw()
    assert len(game.v.problems) == 1 and "Cannot show the choices" in game.v.problems[0]


@test
def searches_say_what_they_left_out():
    game = Game(row=RevertableList(range(5000)), deep=thing(a=thing(b=thing(c=1))))
    find = game.find
    assert len(find("", limit=100)) == 2 and game.v.finding.cut == ""
    assert len(find("", depth=1, limit=100)) == 100 and game.v.finding.cut == "limit"
    find("c", "name", depth=1)
    assert game.v.finding.deeper == 1 and not game.v.found
    assert find("c", "name", depth=3) == ["deep.a.b.c"] and game.v.finding.deeper == 0
    old = values["VISITS"], values["SECONDS"]
    try:
        values["VISITS"] = 1000
        find("", depth=1)
        assert game.v.finding.cut == "visits"
        values["VISITS"], values["SECONDS"] = old[0], 0
        game.v.command(dict(cmd="find", text="", depth=1))
        while game.v.work(0.0001):
            pass
        assert game.v.finding.cut == "time"
    finally:
        values["VISITS"], values["SECONDS"] = old


@test
def searches_can_be_ended_and_leave_the_game_time():
    game = Game(rows=RevertableList(RevertableList(range(100)) for _ in range(5000)))
    start = time.time()
    game.v.command(dict(cmd="find", text="7", depth=3))
    slices = []
    while game.v.work(0.004) and len(slices) < 5:
        now = time.time()
        slices.append(now - start)
        start = now
    assert sorted(slices)[2] < 0.05, slices
    game.v.command(dict(cmd="find", stop=True))
    assert not game.v.work(0.004) and game.v.found and game.v.finding.cut == "stop"
    # Stopping the next one keeps all results of the one before.
    found = game.find("", depth=3)
    game.v.command(dict(cmd="again", step="next", mode="changed"))
    assert game.v.work(0.004) and game.v.finding.number == 1
    game.v.command(dict(cmd="find", stop=True))
    assert not game.v.work(0.004) and game.v.finding.cut != "stop" and game.results() == found
    game.v.command(dict(cmd="find"))
    assert game.v.finding is None and not game.v.found
    game.v.command(dict(cmd="scan", step="first", mode="unknown", reach=dict(depth=3)))
    game.v.work(0.004)
    assert game.frame()["unity"]["searching"]
    game.v.command(dict(cmd="scan", step="stop"))
    unity = game.frame()["unity"]
    assert not unity["searching"] and unity["scan"]["generation"] == 0
    # A new connection starts with nothing.
    game.find("7", depth=3)
    game.v.reset()
    assert not (game.v.found or game.v.jobs or game.v.view or game.v.trusted)


@test
def a_search_survives_a_game_that_goes_on():
    table = RevertableDict((n, RevertableList([n])) for n in range(3000))
    game = Game(table=table)
    going = [True]

    def play():
        n = 3000
        while going:
            dict.__setitem__(table, n, RevertableList([n]))
            dict.pop(table, n - 3000, None)
            n += 1
    player = threading.Thread(target=play)
    player.start()
    try:
        for _ in range(20):
            game.find("", depth=3)
            assert game.v.finding.cut == "", game.v.finding.cut
            game.tree("", "table")
    finally:
        going.pop()
        player.join()


@test
def scans_narrow_down_the_candidates():
    hero = thing(hp=100, mp=50, name="Eve", alive=True)
    game = Game({"store.stats": dict(hp=100)}, dict(best=100), gold=100, price=99.7, other=7,
                hero=hero, label="100")
    reach = dict(depth=5)
    assert game.scan("first", value="100", reach=reach) == {
        "gold": "100", "price": "99.7", "hero.hp": "100", "store.stats.hp": "100"}
    everywhere = game.scan("first", value="100", reach=dict(depth=5, persistent=True))
    assert "persistent.best" in everywhere
    game.scan("first", value="100", reach=reach)
    game.store.gold = 90
    hero.hp = 90.5
    # Only these are read again, so a new match does not appear.
    game.store.other = 90
    assert game.scan("next", "decreased") == {"gold": "90", "hero.hp": "90.5"}
    assert [r["previous"] for r in self_rows(game, "gold")] == ["100"]
    assert game.scan("next", "unchanged") == {"gold": "90", "hero.hp": "90.5"}
    game.store.gold = 95
    assert game.scan("next", "increased_by", "5") == {"gold": "95"}
    game.store.gold = "gone"
    assert game.scan("next", "changed") == {} and game.last["scan"]["lost"] == 1
    assert game.last["scan"]["generation"] == 5
    game.scan("new")
    assert game.last["scan"]["generation"] == 0 and game.last["matches"] == 0
    # Names, texts and flags.
    assert game.scan("first", value="eve", kind="Text", reach=reach) == {"hero.name": "Eve"}
    assert game.scan("first", value="true", reach=reach) == {"hero.alive": "true"}
    named = dict(reach=reach, field="hp")
    assert set(game.scan("first", "unknown", **named)) == {"hero.hp", "store.stats.hp"}
    assert set(game.scan("next", "unknown", object="hero")) == {"hero.hp"}
    assert set(game.scan("first", "unknown", reach=reach, **{"class": "thing"})) == {
        "hero.hp", "hero.mp", "hero.alive"}
    game.scan("first", "unknown", reach=reach, limit=2)
    assert game.last["matches"] == 2 and game.last["scan"]["cut"]


def self_rows(game, path):
    return [r for r in game.last["rows"] if r["id"] == path]


# ---- After a load or a rollback ----

@test
def replaced_objects_are_found_by_path():
    game = Game(hero=thing(hp=10), other=1)
    game.scan("first", value="10", reach=dict(depth=2))
    old = game.store.hero
    game.store.hero = thing(hp=12)
    assert game.scan("next", "increased") == {"hero.hp": "12"}
    assert game.last["scan"]["replaced"] == 1
    game.v.apply("hero.hp", 20)
    assert (game.store.hero.hp, old.hp) == (20, 10), "the new one"
    # A value that the user has not seen in this object is not changed.
    game.tree("", "hero")
    game.store.hero = thing(hp=50)
    assert "another object" in game.refused("hero.hp", 20, seen=True)
    assert game.store.hero.hp == 50
    game.frame()
    game.v.change("hero.hp", 21, seen=True)
    # The same for a list whose entries have moved.
    game.store.row = RevertableList([1, 2, 3])
    game.tree("row")
    del game.store.row[0]
    assert "another object" in game.refused("row[1]", 9, seen=True)
    # Its place is gone.
    del game.store.__dict__["hero"]
    game.scan("next", "unknown")
    assert game.last["matches"] == 0 and game.last["scan"]["lost"] == 1
    assert "not there" in game.refused("hero.hp", 1)


# ---- Changing values ----

@test
def changes_keep_the_type_and_reach_the_rollback():
    hero = thing(hp=5, speed=1.5, alive=True, name="Eve", slots=Slotted(),
                 bag=RevertableList([1]), stats=RevertableDict(luck=1), plain={"a": 1},
                 queue=collections.deque([1]))
    game = Game({"store.stats": dict(hp=1)}, hero=hero, money=10)
    Log.mutated.clear()
    changes = [("money", 11), ("hero.hp", 6), ("hero.speed", 2), ("hero.alive", False),
               ("hero.name", "夏"), ("hero.slots.hp", 7), ("hero.bag[0]", 8),
               ('hero.stats["luck"]', 9), ('hero.plain["a"]', 10), ("hero.queue[0]", 3),
               ("store.stats.hp", 12)]
    for path, value in changes:
        game.v.change(path, value)
        now = game.v.resolve(path)[0][-1]
        assert now == value and type(now) is (float if path == "hero.speed" else type(value)), path
    clean = dict((id(ref()), old) for ref, old in Log.mutated.values())
    assert clean[id(hero)]["hp"] == 5 and clean[id(hero.bag)] == [1]
    assert clean[id(hero.stats)] == {"luck": 1}
    # The type stays.
    for path, value in (("money", 1.5), ("money", "x"), ("money", True), ("hero.alive", 1),
                        ("hero.name", 5), ("hero.speed", "x"), ("hero.name", "x" * 300),
                        ("hero.speed", float("nan")), ("money", 2 ** 70), ("money", None)):
        assert "another type" in game.refused(path, value), (path, value)


@test
def what_cannot_be_changed_says_so():
    game = Game(pair=(1, 2), some=RevertableSet([1]), none=None, bag=RevertableList(), Hero=Thing,
                trap=Trap(), big=2 ** 70)
    rows = game.rows("pair")
    assert rows["[0]"]["fixed"] == "tuple"
    assert game.rows("some")["[#0]"]["fixed"] == "set"
    for path in ("pair[0]", "some[#0]", "none", "bag", "big"):
        assert "cannot be changed" in game.refused(path, 5), path
    assert "not there" in game.refused("trap.total", 5) and "not there" in game.refused("new", 5)
    assert "not a value" in game.refused("", 5)
    game.v.apply("new", 5)
    assert "not there" in game.v.problems.pop() and "new" not in game.store.__dict__


@test
def persistent_data_needs_a_permission():
    game = Game(persistent=dict(best=5, seen=RevertableDict(a=True)))
    for path, value in (("persistent.best", 6), ('persistent.seen["a"]', False)):
        assert "all saves share" in game.refused(path, value), path
    assert "all saves share" in game.v.hold("persistent.best", 6)
    game.v.command(dict(cmd="trust", on=True))
    game.v.change("persistent.best", 6)
    game.v.change('persistent.seen["a"]', False)
    assert game.persistent.best == 6 and game.persistent.seen["a"] is False
    assert game.v.hold("persistent.best", 7) is None and game.persistent.best == 7


@test
def pinned_and_locked_values_are_followed():
    game = Game({"store.gui": dict(size=5)}, dict(best=1), hero=thing(hp=3), money=1)
    game.v.command(dict(cmd="follow", paths=["hero.hp", "store.gui.size", "persistent.best",
                                             "hero.gone", "hero", "money"]))
    assert game.frame()["deep"] == {
        "hero.hp": 3, "store.gui.size": 5, "persistent.best": 1, "money": 1}
    game.store.hero = thing(hp=1)
    assert game.v.hold("hero.hp", 9) is None and game.store.hero.hp == 9
    game.store.hero.hp = "dead"
    assert "another type" in game.v.hold("hero.hp", 9)


@test
def unknown_commands_are_reported():
    game = Game()
    assert not game.v.command(dict(cmd="something")) and not game.v.command({})


# ---- The rules of all bridges ----

@test
def scans_keep_what_the_other_bridges_keep():
    def read(kind, text):
        if not text:
            return None
        group = values["CLASS"][kind]
        if group == "Enum":
            number, _, name = text.partition(":")
            return int(number), name
        if group == "Text":
            return text
        if group == "Bool":
            return text == "true"
        return float(text) if group == "Decimal" else int(text)

    count = 0
    with io.open(sys.argv[1], encoding="utf-8") as f:
        for line in f:
            line = line.rstrip("\n")
            if not line or line.startswith("#"):
                continue
            mode, value, tolerance, types_, step, kind, last, now, kept = line.split("|")
            goal = values["Goal"](dict(mode=mode, value=value, tolerance=tolerance, kind=types_,
                                       step=step))
            keeps = goal.keeps(kind, read(kind, now), read(kind, last))
            assert keeps == (kept == "yes"), line
            count += 1
    assert count > 80, count


def answer():
    """One command per line comes in, one snapshot goes out."""
    game = Game({"store.gui": dict(size=22)}, dict(best=900), day=1, flag=True,
                hero=thing(name="夏", hp=72.5, bag=RevertableList(["key", None])))
    game.store.hero.friend = game.store.hero
    for line in iter(sys.stdin.readline, ""):
        command = json.loads(line)
        if command.get("type") == "store":
            game.v.apply(command["key"], command["value"])
        else:
            game.v.command(command)
        game.finish()
        state = json.loads(game.v.frame(1.0))
        state["problems"] = list(game.v.problems)
        game.v.problems.clear()
        print(json.dumps(state))
        sys.stdout.flush()


if __name__ == "__main__" and len(sys.argv) < 2:
    answer()
elif __name__ == "__main__":
    failed = 0
    for t in tests:
        del ran[:]
        try:
            t()
        except Exception:
            import traceback
            failed += 1
            print("FAILED", t.__name__)
            traceback.print_exc()
    print(len(tests) - failed, "of", len(tests), "passed in Python", sys.version.split()[0])
    sys.exit(bool(failed))
