# Finds, reads and changes the variables of a running Ren'Py game, in Python 2.7
# and 3. It runs in a namespace of its own, because `dict`, `list` and even `[]`
# mean something else in a Ren'Py script: those are tracked for rollback.
#
# Reading happens on the thread of the bridge and must never run code of the game.
# Properties, `__getattr__`, `__repr__`, `__iter__`, `__len__` and `__eq__` can
# change something, wait or fail. So everything goes through the types that Python
# itself has, such as `dict.items(value)` instead of `value.items()`.
#
# A value is known by its path, which reads like the game's own scripts:
# `hero.stats["str"]`, `store.gui.text_size`, `persistent.endings[2]`. It is looked
# up again every time, so it still fits after a load or a rollback.
from __future__ import absolute_import, division, unicode_literals

import collections
import datetime
import itertools
import json
import math
import re
import sys
import time
import types

if sys.version_info[0] == 2:
    TEXTS, INTS, CLASSES = (bytes, unicode), (int, long), (type, types.ClassType)
    char, pairs = unichr, dict.iteritems
else:
    TEXTS, INTS, CLASSES = (str,), (int,), (type,)
    char, pairs = chr, dict.items

NUMBERS = INTS + (float,)
PLAIN = TEXTS + NUMBERS + (bool, type(None))
SEQUENCES = (list, tuple, collections.deque)
SETS = (set, frozenset)
# What Python describes without asking an object.
SIMPLE = (complex, bytes, bytearray, datetime.date, datetime.timedelta)
CODE = (types.FunctionType, types.BuiltinFunctionType, types.MethodType,
        types.GeneratorType, types.CodeType, type(len), type(dict.items),
        type(str.__add__), staticmethod, classmethod)

# Everything has an end: a frame, a search and what one thing may contribute.
PAGE = 100          # children of one open entry
ROWS = 1500         # rows of one frame
OPEN = 64           # entries that can be open at once
RESULTS = 500       # results of a scan with a row
CHUNK = 2000        # children that are copied at once
VISITS = 3000000    # values that one search may look at
SECONDS = 60.0      # of work for one search
LIMIT = 500000      # results of one search
DEPTH = 30
LONGEST = 256       # characters of a text that can be edited
PREVIEW = 120
HUGE = 2 ** 1000     # Larger whole numbers have no float.

MISSING = object()

# Stores of the engine. Those of a newer version count as the game's own.
ENGINE_STORES = frozenset(
    "store." + _name for _name in (
        "_console _errorhandling _gamepad _renpysteam _sync _warper achievement audio "
        "bubble build director iap icon layeredimage textshader updater").split())
# What the engine's scripts put into the default store without a trace.
ENGINE_NAMES = frozenset((
    "save_name preferences extend name_only nvl_list nvl_variant nvl nvl_narrator "
    "adv_narrator centered vcentered narrator layout theme define main_menu style "
    "suppress_overlay config renpy default_mouse mouse_visible block_rollback").split())

# Half of a surrogate pair is not valid JSON. Ren'Py also decodes broken byte
# strings to these, and Ren'Py 7 crashes if a script contains one.
BROKEN = re.compile("[{0}-{1}](?![{2}-{3}])|(?<![{0}-{1}])[{2}-{3}]".format(
    *[char(n) for n in (0xD800, 0xDBFF, 0xDC00, 0xDFFF)]))
NAME = re.compile(r"[^\W\d]\w*", re.UNICODE)
NUMBER = re.compile(r"-?\d+(\.\d+)?([eE][-+]?\d+)?")


class Gone(Exception):
    """There is nothing at this path any more."""


class Refused(Exception):
    """Why a value was not changed, for the user."""


# ---- Looking at objects without running their code ----

mro_of = type.__dict__["__mro__"].__get__
body_of = type.__dict__["__dict__"].__get__
name_of = type.__dict__["__name__"].__get__
module_of = type.__dict__["__module__"].__get__
ACCESSORS = (type(type.__dict__["__dict__"]), types.MemberDescriptorType)


def bases(cls):
    return mro_of(cls) if issubclass(type(cls), type) else (cls,)


def body(cls):
    """What is written inside of a class."""
    return body_of(cls) if issubclass(type(cls), type) else cls.__dict__


def fields(value):
    """The `__dict__` of an object, unless its class makes one up."""
    cls = type(value)
    if cls is getattr(types, "InstanceType", MISSING):
        return value.__dict__
    for base in bases(cls):
        entry = body(base).get("__dict__")
        if entry is not None:
            found = entry.__get__(value) if type(entry) in ACCESSORS else None
            return found if issubclass(type(found), dict) else None
    return None


def slots(value):
    """The attributes that a class keeps outside of `__dict__`."""
    for base in bases(type(value)):
        inside = body(base)
        if "__slots__" in inside:
            for name, entry in list(inside.items()):
                if type(entry) is types.MemberDescriptorType:
                    yield name, entry


def text_of(value):
    """A text as Unicode, or None if it is not valid."""
    if type(value) is bytes:
        try:
            value = value.decode("utf-8")
        except UnicodeDecodeError:
            return None
    return None if BROKEN.search(value) else value


def head(value, count):
    """The start of a text, as whole characters. None if it is not valid."""
    if type(value) is bytes and len(value) > count:
        return text_of(value[:count].decode("utf-8", "ignore"))
    return text_of(value[:count])


def class_name(cls):
    if cls is getattr(types, "InstanceType", MISSING):
        return "instance"
    name = name_of(cls) if issubclass(type(cls), type) else cls.__name__
    return text_of(name) or "?"


def plain(value):
    """The type of a value that can be edited, or None."""
    cls = type(value)
    if cls is bool:
        return "bool"
    if cls in INTS:
        return "int" if -(2 ** 63) <= value < 2 ** 63 else None
    if cls is float:
        return None if math.isnan(value) or math.isinf(value) else "float"
    if cls in TEXTS and len(value) <= LONGEST:
        return None if text_of(value) is None else "str"
    return None


def enum_parts(value):
    """Name and value of an enum's member."""
    enum = sys.modules.get("enum")
    if enum is None or not issubclass(type(type(value)), getattr(enum, "EnumMeta", ())):
        return None
    inside = fields(value) or {}
    name = inside.get("_name_")
    return (text_of(name), inside.get("_value_")) if type(name) in TEXTS else None


def kind(value):
    cls = type(value)
    if value is None:
        return "none"
    if cls is bool:
        return "bool"
    if cls in INTS:
        return "int"
    if cls is float:
        return "float"
    if cls in TEXTS:
        return "str"
    if issubclass(cls, dict):
        return "dict"
    if issubclass(cls, tuple):
        return "tuple"
    if issubclass(cls, SEQUENCES):
        return "list"
    if issubclass(cls, SETS):
        return "set"
    if issubclass(cls, CLASSES):
        return "class"
    if issubclass(cls, types.ModuleType):
        return "module"
    if cls in CODE:
        return "function"
    if enum_parts(value):
        return "enum"
    if fields(value) is not None or next(slots(value), None):
        return "object"
    return "other"


def size(value):
    """How many entries a collection has, without its attributes."""
    cls = type(value)
    for base in (dict,) + SEQUENCES + SETS:
        if issubclass(cls, base):
            return base.__len__(value)
    return 0


def part(make, start, count):
    """Some of what an iterator yields. Another thread can change a collection
    between two steps, but not within the last one."""
    for _ in range(4):
        try:
            return list(itertools.islice(make(), start, start + count))
        except RuntimeError:
            pass
    return []


def addressable(key):
    """Whether a key can be written down and found again."""
    cls = type(key)
    if cls is bytes:
        # A text that is not ASCII is another key in Python 2.
        return sys.version_info[0] == 2 and all(ord(c) < 128 for c in key)
    if cls is tuple:
        return len(key) <= 8 and all(addressable(k) for k in key)
    if cls is float:
        return not (math.isnan(key) or math.isinf(key))
    return cls in PLAIN and (cls not in TEXTS or not BROKEN.search(key))


def entries(value, start=0, count=None):
    """The entries of a collection as (step, child), from one place on. A step
    is `a` for an attribute, `k` for a key, `i` for an index, and `n` for the
    n-th entry of something that has neither."""
    cls = type(value)
    end = size(value) if count is None else min(size(value), start + count)
    # Every part counts from the start again. And many new objects at once make
    # Python look through all of them for garbage, which stops the game.
    most = max(CHUNK, end // 50)
    while start < end:
        some = min(most, end - start)
        if issubclass(cls, dict):
            found = part(lambda: iter(pairs(value)), start, some)
            for n, (key, child) in enumerate(found, start):
                yield (("k", key) if addressable(key) else ("n", n)), child
        elif issubclass(cls, SETS):
            base = set if issubclass(cls, set) else frozenset
            for n, child in enumerate(part(lambda: base.__iter__(value), start, some), start):
                yield ("n", n), child
        else:
            base = next(b for b in SEQUENCES if issubclass(cls, b))
            for n, child in enumerate(part(lambda: base.__iter__(value), start, some), start):
                yield ("i", n), child
        start += some


def attributes(value):
    """The attributes of an object, also of a list or dictionary with some."""
    if issubclass(type(value), CLASSES):
        return [(("a", name), child) for name, child in list(body(value).items())
                if type(name) in TEXTS and not dunder(name)
                and not any("__get__" in body(b) for b in bases(type(child)))]
    inside = fields(value)
    out = []
    if inside is not None:
        out = [(("a", k), v) for k, v in list(dict.items(inside)) if type(k) in TEXTS]
    for name, member in slots(value):
        try:
            out.append((("a", name), member.__get__(value)))
        except AttributeError:
            pass
    return out


def properties(value):
    """Names of the values that only the game's code could work out."""
    names = []
    for base in bases(type(value)):
        for name, entry in list(body(base).items()):
            if type(entry) is property and not dunder(name) and name not in names:
                names.append(name)
    return sorted(names)


def get(holder, step):
    """One child of a value, or MISSING."""
    what, key = step
    cls = type(holder)
    if what == "a":
        inside = fields(holder)
        if key == "__dict__":
            return MISSING if inside is None else inside
        if inside is not None:
            found = dict.get(inside, key, MISSING)
            if found is not MISSING:
                return found
        for name, member in slots(holder):
            if name == key:
                try:
                    return member.__get__(holder)
                except AttributeError:
                    return MISSING
        return body(holder).get(key, MISSING) if issubclass(cls, CLASSES) else MISSING
    if what == "k":
        return dict.get(holder, key, MISSING) if issubclass(cls, dict) else MISSING
    if what == "i":
        for base in SEQUENCES:
            if issubclass(cls, base):
                try:
                    return base.__getitem__(holder, key) if key >= 0 else MISSING
                except IndexError:
                    return MISSING
        return MISSING
    return next((child for _, child in entries(holder, key, 1)), MISSING)


def dunder(name):
    return name[:2] == "__" and name[-2:] == "__"


# ---- Paths ----

def key_text(key):
    if type(key) in TEXTS:
        return json.dumps(text_of(key), ensure_ascii=False)
    if type(key) is tuple:
        return "(" + "".join(key_text(k) + "," for k in key) + ")"
    if type(key) in INTS:
        return "{0:d}".format(key)
    return "{0!r}".format(key)


def step_text(step):
    """A step as it is written behind a path, apart from the dot."""
    what, key = step
    if what == "a":
        name = text_of(key) or "?"
        whole = NAME.match(name)
        if whole and whole.end() == len(name):
            return name
        return "__dict__[" + key_text(key) + "]"
    return "[" + ("#" if what == "n" else "") + key_text(key) + "]"


def join(path, step):
    text = step_text(step)
    if step[0] != "a":
        return path + text
    if path:
        return path + "." + text
    # The default store has no name. `store.` in front of one is left out, so a
    # variable with this name has it twice.
    return "store.store" if text == "store" else text


def read_key(path, at):
    """A key that starts at a place of a path, and where it ends."""
    if path[at:at + 1] == '"':
        return json.JSONDecoder().raw_decode(path, at)
    if path[at:at + 1] == "(":
        keys, at = [], at + 1
        while path[at:at + 1] != ")":
            key, at = read_key(path, at)
            if path[at:at + 1] != ",":
                raise ValueError(path)
            keys.append(key)
            at += 1
        return tuple(keys), at + 1
    for word, value in (("True", True), ("False", False), ("None", None)):
        if path.startswith(word, at):
            return value, at + len(word)
    found = NUMBER.match(path, at)
    if not found:
        raise ValueError(path)
    number = found.group()
    return (float(number) if found.group(1) or found.group(2) else int(number)), found.end()


def read_steps(path, at):
    steps = []
    while at < len(path):
        if path[at] == "[":
            what = "n" if path[at + 1:at + 2] == "#" else None
            key, at = read_key(path, at + (2 if what else 1))
            if path[at:at + 1] != "]" or what and not (type(key) in INTS and key >= 0):
                raise ValueError(path)
            at += 1
            if what is None:
                what = "k"
            steps.append((what, key))
        else:
            if steps or path[at] == ".":
                if path[at] != ".":
                    raise ValueError(path)
                at += 1
            name = NAME.match(path, at)
            if not name:
                raise ValueError(path)
            steps.append(("a", name.group()))
            at = name.end()
    return steps


class Node(object):
    """A place on the way to values which a search has found."""
    __slots__ = (str("up"), str("step"), str("path"))

    def __init__(self, up, step, path):
        self.up, self.step, self.path = up, step, path


# ---- What a scan keeps, as in src/scan.rs ----

def read_number(text):
    """The whole number, the number and its last digit, or None."""
    word = text.lstrip("+-").lower()
    if not re.match(r"[-+.\deE]+$", text) and word not in ("nan", "inf", "infinity"):
        return None
    try:
        real = float(text)
    except ValueError:
        return None
    whole = None
    if re.match(r"[-+]?\d+$", text):
        whole = int(text)
    elif not math.isnan(real) and abs(real) < 2 ** 53 and real == math.floor(real):
        whole = int(real)
    decimals = min(15, len(text.partition(".")[2]))
    return whole, real, 0.1 ** decimals


def near(a, b, by):
    return a == b or (a != a and b != b) or abs(a - b) <= by


CLASS = dict(SByte="Whole", Byte="Whole", Short="Whole", UShort="Whole", Int="Whole",
             UInt="Whole", Long="Whole", Float="Decimal", Double="Decimal", Bool="Bool",
             Enum="Enum", String="Text", Name="Text")
RELATIVE = ("changed", "unchanged", "increased", "decreased", "increased_by", "decreased_by")


class Goal(object):
    def __init__(self, request):
        self.mode = request.get("mode") or "exact"
        self.type = request.get("kind") or ""
        self.first = request.get("step") == "first"
        text = (request.get("value") or "").strip()
        tolerance = (request.get("tolerance") or "").strip()
        self.tolerance = float(tolerance) if tolerance else None
        self.flag = self.text = self.number = None
        self.any = self.mode in ("unknown",) + RELATIVE[:4]
        wanted = CLASS.get(self.type, self.type)
        if self.any:
            return
        flag = {"true": True, "false": False}.get(text.lower())
        if wanted == "Text":
            self.text = request.get("value").lower()
        elif wanted == "Bool":
            self.flag = {"1": True, "0": False}.get(text, flag)
        else:
            self.number = read_number(text)
            if self.number is None and flag is not None and wanted != "Enum":
                self.flag = flag
            elif self.number is None:
                self.text = text.lower()

    def covers(self, kind):
        """Whether values of a type are compared at all."""
        group = CLASS.get(kind)
        if self.type == "":
            fits = group != "Text" or not self.first or self.text is not None
        elif self.type == "Number":
            fits = group in ("Whole", "Decimal")
        elif self.type in ("Whole", "Decimal", "Text"):
            fits = group == self.type
        else:
            fits = kind == self.type
        if not fits or self.any:
            return fits
        if self.flag is not None:
            return group == "Bool"
        if self.text is not None:
            return group in ("Text", "Enum")
        return group in ("Whole", "Decimal") or (group == "Enum" and self.type == "Enum")

    def keeps(self, kind, now, last=None):
        """`now` of an enum is its number and its name."""
        if not self.covers(kind):
            return False
        group = CLASS[kind]
        if group == "Enum":
            now, name = now
            last = last and last[0]
            if self.text is not None:
                return name.lower() == self.text
        if self.mode not in RELATIVE:
            if self.any:
                return True
            if self.flag is not None:
                return bool(now) == self.flag
            if self.text is not None:
                return text_of(now).lower() == self.text
            whole, real, unit = self.number
            if self.mode == "exact":
                if group == "Decimal":
                    by = unit / 2 if self.tolerance is None else self.tolerance
                    return near(now, real, by)
                return now == whole
            other = real if whole is None or group == "Decimal" else whole
            return now > other if self.mode == "greater" else now < other
        if group == "Decimal":
            by = self.tolerance or 0.0
            if self.mode == "changed":
                return not near(now, last, by)
            if self.mode == "unchanged":
                return near(now, last, by)
            if self.mode == "increased":
                return now > last and now - last > by
            if self.mode == "decreased":
                return now < last and last - now > by
            whole, real, unit = self.number or (None, float("nan"), 0)
            by = unit if self.tolerance is None else self.tolerance
            up = now - last if self.mode == "increased_by" else last - now
            return up > 0 and abs(up - real) <= by
        if self.mode in ("changed", "unchanged"):
            return (now != last) == (self.mode == "changed")
        if group == "Text":
            return False
        if self.mode == "increased":
            return now > last
        if self.mode == "decreased":
            return now < last
        up = now - last if self.mode == "increased_by" else last - now
        return self.number is not None and up == self.number[0]


# ---- The game ----

class Search(object):
    """A walk through everything that can be reached, the nearest first."""

    def __init__(self, request):
        reach = request.get("reach") or request
        self.engine = bool(reach.get("engine"))
        self.hidden = bool(reach.get("hidden"))
        self.persistent = bool(reach.get("persistent"))
        self.screens = bool(reach.get("screens"))
        self.depth = max(0, min(DEPTH, int(reach.get("depth") or 0)))
        self.limit = max(1, min(LIMIT, int(request.get("limit") or LIMIT)))
        self.visited = self.waiting = self.deeper = 0
        self.lost = self.replaced = 0
        self.number = 1
        self.spent = 0.0
        self.cut = ""


class Values(object):
    def __init__(self, renpy):
        self.renpy = renpy
        self.tracked = getattr(renpy, "revertable", None) or renpy.python
        base = {}
        for module in ("minstore", "defaultstore"):
            base.update(fields(getattr(renpy, module, None)) or {})
        self.base = base
        dump = getattr(renpy, "dump", None)
        # Whether a name was defined by the engine's own scripts.
        self.defined = dict(
            (d[0], "renpy/common/" in (text_of(d[1]) or ""))
            for d in getattr(dump, "definitions", None) or ())
        self.modules, self.classes = {}, {}
        self.run = "{0:x}".format(int(time.time() * 1000) & 0xFFFFFFFF)
        # Written by the main thread, and sent by the other one.
        self.problems = collections.deque(maxlen=8)
        self.reset()

    def reset(self):
        """Forgets a session."""
        self.view = {}
        self.places = None
        self.follow = []
        self.seen = {}
        self.sent = None
        self.trusted = False
        self.jobs = {}
        self.finding = None
        self.found = []
        self.forget()

    def runtime(self):
        version = getattr(self.renpy, "version_tuple", None) or ()
        python = ".".join(str(n) for n in sys.version_info[:2])
        return "Ren'Py {0} · Python {1}".format(
            ".".join(str(n) for n in list(version)[:3]) or "?", python)

    # -- Places --

    def stores(self):
        return getattr(self.renpy.python, "store_dicts", None) or {}

    def store(self, name):
        modules = getattr(self.renpy.python, "store_modules", None) or sys.modules
        return modules.get(name, MISSING)

    def persistent(self):
        return self.renpy.game.persistent

    def screens(self):
        """The variables of the screens that are open, by name."""
        found = {}
        try:
            for layer in list(self.renpy.game.context().scene_lists.layers.values()):
                for entry in list(layer):
                    inside = fields(getattr(entry, "displayable", None)) or {}
                    name, scope = inside.get("screen_name"), inside.get("scope")
                    if type(name) is tuple and name and issubclass(type(scope), dict):
                        found[name[0]] = scope
        except Exception:
            pass
        return found

    def root(self, name):
        if name == "persistent":
            return self.persistent()
        if name == "@screens":
            return self.screens()
        found = self.store(name or "store")
        if found is MISSING:
            raise Gone(name)
        return found

    def read(self, path):
        """The root and the steps of a path. Nothing in it is evaluated."""
        if path.startswith("@screens"):
            return "@screens", read_steps(path, 8)
        name = ""
        if path.startswith("store."):
            known, at = self.stores(), 5
            while at >= 0:
                word = NAME.match(path, at + 1)
                if not word or path[:word.end()] not in known:
                    break
                name = path[:word.end()]
                at = word.end() if path[word.end():word.end() + 1] == "." else -1
            path = path[len(name) if name else 6:]
        steps = read_steps(path, 0)
        if not name and steps and steps[0] == ("a", "persistent"):
            return "persistent", steps[1:]
        return name, steps

    def resolve(self, path):
        """Everything on the way to a value, and the value at the end."""
        try:
            root, steps = self.read(path)
        except (ValueError, IndexError):
            raise Gone(path)
        way = [self.root(root)]
        for step in steps:
            if step[0] == "k" and type(step[1]) in INTS and issubclass(type(way[-1]), SEQUENCES):
                step = ("i", step[1])
            child = get(way[-1], step)
            if child is MISSING:
                raise Gone(path)
            way.append(child)
        last = steps[-1] if steps else None
        if last and last[0] == "k" and not issubclass(type(way[-2]), dict):
            last = ("i", last[1])
        return way, last

    def at(self, node, known):
        """The value of a node now. Those on the way are only read once."""
        found = known.get(node)
        if found is None:
            if node.up is None:
                found = self.root(node.path)
            else:
                up = self.at(node.up, known)
                found = get(up, node.step) if up is not MISSING else MISSING
            known[node] = found
        return found

    # -- Whose is it? --

    def ours(self, cls):
        """Whether a class was written for this game."""
        module = module_of(cls) if issubclass(type(cls), type) else cls.__module__
        if type(module) not in TEXTS:
            return False
        known = self.modules.get(module)
        if known is None:
            known = module == "store" or module.startswith("store.")
            if not known and not module.startswith("renpy"):
                known = self.in_game(sys.modules.get(module))
            self.modules[module] = known
        return known

    def written(self, cls):
        """The same without the classes of Ren'Py's own scripts, which share the
        store with those of the game. Their functions tell where they are from."""
        if not self.ours(cls):
            return False
        for base in bases(cls):
            for member in body(base).copy().values():
                if type(member) in (staticmethod, classmethod):
                    member = member.__get__(None, cls)
                    member = getattr(member, "__func__", member)
                if type(member) is types.FunctionType:
                    file = text_of(member.__code__.co_filename) or ""
                    return "renpy/common/" not in file.replace("\\", "/")
        return True

    def in_game(self, module):
        """Whether a Python module comes with the game's scripts."""
        file = (fields(module) or {}).get("__file__") if module is not None else None
        folder = getattr(self.renpy.config, "gamedir", None)
        return (type(file) in TEXTS and type(folder) in TEXTS
                and text_of(file) is not None
                and text_of(file).replace("\\", "/").startswith(
                    (text_of(folder) or "?").replace("\\", "/").rstrip("/") + "/"))

    def engine(self, store, name, value):
        """Whether a name in a store belongs to Ren'Py or Python. This is a good
        guess: the engine does not note who has created a variable."""
        if dunder(name):
            return True
        defined = self.defined.get(name if store == "store" else store[6:] + "." + name)
        if defined is False:
            return False
        if name in self.base:
            old = self.base[name]
            return (type(value) not in PLAIN or value is old
                    or type(value) is type(old) and value == old)
        if defined or store in ENGINE_STORES or store == "store" and name in ENGINE_NAMES:
            return True
        cls = type(value)
        if cls in PLAIN:
            return False
        if cls is types.FunctionType:
            file = text_of(value.__code__.co_filename) or ""
            return "renpy/" in file.replace("\\", "/")
        if issubclass(cls, CLASSES):
            return not self.written(value)
        if issubclass(cls, types.ModuleType):
            return not self.in_game(value)
        if issubclass(cls, (dict,) + SEQUENCES + SETS):
            return False
        return self.foreign(value)

    def foreign(self, value):
        """An object of the engine or of a library, such as a transition. The
        characters of a story are the exception."""
        cls = type(value)
        if cls in PLAIN or issubclass(cls, (dict,) + SEQUENCES + SETS) or self.ours(cls):
            return False
        if cls is self.tracked.RevertableObject:
            return False
        character = getattr(getattr(self.renpy, "character", None), "ADVCharacter", None)
        return character is None or not issubclass(cls, character)

    def useless(self, value):
        """A function, a class without values of its own, or a module of others."""
        what = kind(value)
        if what == "class":
            # It is kept, as another one could get the same number.
            known = self.classes.get(id(value))
            if known is None:
                known = self.classes[id(value)] = value, not attributes(value)
            return known[1]
        return what == "function" or what == "module" and not self.in_game(value)

    def names(self, root, options):
        """The variables of a store or of persistent data, and how many of them
        are left out."""
        value = self.root(root)
        store = root or "store"
        here = persistent = self.persistent()
        modules = getattr(self.renpy.python, "store_modules", None) or {}
        out, left = [], 0
        for step, child in attributes(value):
            name = text_of(step[1])
            if name is None:
                continue
            if root != "persistent":
                # They have a place of their own.
                if child is persistent and here is not value:
                    continue
                if type(child) is type(value) and any(child is m for m in modules.values()):
                    continue
            hide = name.startswith("_") and not options.hidden
            if not hide and not options.engine:
                hide = (self.engine(store, name, child) if root != "persistent" else dunder(name))
                hide = hide or self.useless(child)
            if hide:
                left += 1
            else:
                out.append((name.lower(), step, child))
        out.sort(key=lambda row: row[0])
        return [(step, child) for _, step, child in out], left

    # -- Rows --

    def preview(self, value, what):
        """A few words about a value, from nothing but its own data."""
        def short(text):
            text = " ".join(text.split())
            return text if len(text) <= PREVIEW else text[:PREVIEW] + "…"

        def word(child):
            if type(child) in TEXTS:
                text = head(child, 40)
                return "?" if text is None else json.dumps(text, ensure_ascii=False)
            return repr(child) if type(child) in PLAIN else "…"

        if what == "str":
            text = head(value, 4 * PREVIEW)
            return short(text) if text is not None else "Not a valid text"
        if what in ("int", "float"):
            if what == "int" and not -(10 ** 100) < value < 10 ** 100:
                return "A number of {0} bits".format(value.bit_length())
            return "{0!r}".format(value).rstrip("L")
        if what == "enum":
            name, number = enum_parts(value)
            return short("{0} = {1}".format(name, word(number)))
        if what in ("list", "tuple", "set"):
            some = ", ".join(word(child) for _, child in entries(value, 0, 6))
            return short(some + (", …" if size(value) > 6 else ""))
        if what == "dict":
            some = ", ".join(
                "{0}: {1}".format(key_text(step[1]) if step[0] == "k" else "…", word(child))
                for step, child in entries(value, 0, 4))
            return short(some + (", …" if size(value) > 4 else ""))
        if what == "object":
            inside = fields(value) or {}
            for name in ("name", "title", "id"):
                text = inside.get(name)
                if type(text) in TEXTS and 0 < len(text) <= 60 and text_of(text):
                    return short(text_of(text))
        if what in ("class", "function", "module"):
            if what == "class":
                name = class_name(value)
            elif type(value) is types.FunctionType:
                name = value.__name__
            else:
                name = (fields(value) or {}).get("__name__")
            return short(text_of(name) or "") if type(name) in TEXTS else ""
        # Numbers and texts with a type of their own, such as a position.
        for base in NUMBERS + TEXTS:
            if issubclass(type(value), base):
                return short(text_of(base.__repr__(value[:PREVIEW] if base in TEXTS else value)))
        if type(value) in SIMPLE or type(value) in (datetime.datetime, datetime.time) \
                and value.tzinfo is None:
            return short(repr(value[:PREVIEW] if type(value) in (bytes, bytearray) else value))
        return ""

    def about(self, value):
        """A value as it would be in the script. None if it is not plain data."""
        what = kind(value)
        if what in ("none", "bool", "int", "float", "str", "list", "tuple", "set", "dict"):
            text = "{0}".format(value) if what in ("none", "bool") else self.preview(value, what)
            around = {"str": '""', "list": "[]", "tuple": "()", "set": "{}", "dict": "{}"}
            return text.join(around.get(what) or ("", ""))
        return None

    def fixed(self, holder, step, value, what):
        """Why a value cannot be edited, as a word that the trainer explains."""
        if what in ("none", "enum"):
            return what
        if what not in ("bool", "int", "float", "str"):
            return ""
        if plain(value) is None:
            return {"int": "big", "str": "long"}.get(what, "odd")
        cls = type(holder)
        if step[0] == "n" or issubclass(cls, SETS):
            return "set"
        if issubclass(cls, tuple):
            return "tuple"
        if issubclass(cls, CLASSES):
            return "class"
        if step[0] == "a" and dunder(step[1]):
            return "internal"
        return ""

    def children(self, value, options):
        """How many children a value has, and a function for some of them."""
        def some(start, count):
            out = list(entries(value, start, count))
            if start + count > whole:
                first = max(0, start - whole)
                out += extra[first:first + count - len(out)]
            return out

        whole = size(value)
        extra = [(step, child) for step, child in attributes(value)
                 if options.hidden or not dunder(step[1])]
        return whole + len(extra), some

    @staticmethod
    def opens(what):
        return what in ("dict", "list", "tuple", "set", "object", "class", "module")

    def row(self, path, holder, step, value, options, way=(), first=None):
        what = kind(value)
        row = {"path": path, "name": step_text(step), "kind": what}
        if plain(value) is not None:
            row["value"] = text_of(value) if what == "str" else value
        else:
            row["text"] = self.preview(value, what)
        if type(value) not in PLAIN:
            row["class"] = class_name(type(value))
        fixed = self.fixed(holder, step, value, what)
        if fixed:
            row["fixed"] = fixed
        if self.opens(what):
            row["size"] = self.children(value, options)[0]
            for name, other in way:
                if other is value:
                    row["same"], row["loop"] = name, True
                    return row
            if first is not None:
                other = first.setdefault(id(value), path)
                if other != path:
                    row["same"] = other
        return row

    def branch(self, path, start, options, room, seen, first):
        """The children of an open entry."""
        way, _ = self.resolve(path)
        value, left = way[-1], 0
        at, steps = self.read(path)
        above = []
        for step, holder in zip(steps + [None], way):
            above.append((at or "store", holder))
            at = step and join(at, step)
        root = path if path in ("", "persistent") or path in self.stores() else None
        if root is not None:
            all_names, left = self.names(root, options)
            total = len(all_names)
            some = all_names[start:start + min(PAGE, room)]
        else:
            total, pick = self.children(value, options)
            start = max(0, min(start, total - 1))
            some = pick(start, min(PAGE, room))
        rows = []
        for step, child in some:
            where = join(path, step)
            seen[where] = value, size(value)
            rows.append(self.row(where, value, step, child, options, above, first))
        out = {"path": path, "from": start, "total": total, "hidden": left, "rows": rows}
        if root is None and kind(value) == "object":
            out["computed"] = properties(value)[:PAGE]
        return out

    def tree(self, seen):
        view = self.view
        options = Search(view)
        if self.places is None:
            # Looking into every store takes a while, and new ones are rare.
            self.places = []
            for name in ["store"] + sorted(set(self.stores()) - set(["store"])):
                path = "" if name == "store" else name
                count = len(self.names(path, options)[0])
                if count:
                    self.places.append(
                        {"path": path, "engine": name in ENGINE_STORES, "size": count})
        stores = self.places + [
            {"path": "persistent", "engine": False,
             "size": len(self.names("persistent", options)[0])},
            {"path": "@screens", "engine": False, "size": len(self.screens())}]
        opened, first, room = [], {}, ROWS
        for path, start in view.get("open", ())[:OPEN]:
            if room <= 0:
                break
            try:
                branch = self.branch(path, start, options, room, seen, first)
            except Gone:
                branch = {"path": path, "gone": True}
            room -= len(branch.get("rows", ()))
            opened.append(branch)
        return {"runtime": self.runtime(), "run": self.run, "stores": stores,
                "open": opened, "found": self.finding and self.results(seen, options),
                "trusted": self.trusted, "full": room <= 0}

    def results(self, seen, options):
        search = self.finding
        start = max(0, int(self.view.get("from") or 0))
        rows, known = [], {}
        for result in self.found[start:start + PAGE * 2]:
            node, step = result[:2]
            path = join(node.path, step)
            holder = self.at(node, known)
            child = get(holder, step) if holder is not MISSING else MISSING
            if child is MISSING:
                rows.append({"path": path, "name": step_text(step), "kind": "gone"})
                continue
            seen[path] = holder, size(holder)
            row = self.row(path, holder, step, child, options)
            before = self.shown((0, self.before_last(result))) if result[2] else ""
            if before and before != self.shown(self.sample(child)):
                row["previous"] = before
            rows.append(row)
        return {"rows": rows, "from": start, "total": len(self.found), "cut": search.cut,
                "running": "find" in self.jobs, "visited": search.visited,
                "deeper": search.deeper, "searches": search.number}

    def flat(self):
        """The plain variables of the default store, by name."""
        base, out = self.base, {}
        for key, value in fields(self.renpy.store).copy().items():
            if (type(key) in TEXTS and key and not key.startswith(("_", "renpy"))
                    and key not in base):
                what = plain(value)
                if what:
                    out[key] = text_of(value) if what == "str" else value
        return out

    def frame(self, speed):
        """Everything the trainer gets several times per second."""
        seen, deep = {}, {}
        for path in self.follow:
            try:
                value = self.resolve(path)[0][-1]
            except Gone:
                continue
            what = plain(value)
            if what:
                deep[path] = text_of(value) if what == "str" else value
        state = dict(speed=speed, store=self.flat(), deep=deep, gold=0, actors={},
                     items={}, switches={}, variables={})
        tab = self.view.get("tab")
        state["unity"] = dict(self.scanned(seen if tab == "scan" else None),
                              scale=speed, message="")
        if tab == "tree":
            tree = self.tree(seen)
            # Most of the time nothing has changed.
            if tree != self.sent:
                state["tree"] = self.sent = tree
        self.seen = seen
        return json.dumps(dict(type="snapshot", state=state), ensure_ascii=True, allow_nan=False)

    # -- Searching --

    def walk(self, search):
        """Everything within reach, as (node, step, its holder, value)."""
        roots = [name if name != "store" else "" for name in sorted(self.stores())]
        roots += ["persistent"] * search.persistent + ["@screens"] * search.screens
        # The objects are kept, or another one could get the same number.
        seen, queue = {}, collections.deque()
        for name in roots:
            value = self.root(name)
            seen[id(value)] = value
            # The variables of a screen are no deeper than those of a store.
            queue.append((Node(None, None, name), value, -1 if name == "@screens" else 0))
        for name in self.stores():
            seen[id(self.store(name))] = self.store(name)
        seen[id(self.persistent())] = self.persistent()
        while queue:
            node, holder, depth = queue.popleft()
            if node.up is None and node.path != "@screens":
                # An object with two names is found under the one without underscore.
                children = sorted(self.names(node.path, search)[0],
                                  key=lambda child: text_of(child[0][1])[:1] == "_")
            else:
                children = itertools.chain(entries(holder), attributes(holder))
            for step, child in children:
                search.visited += 1
                if search.visited > VISITS:
                    search.cut = "visits"
                    return
                if step[0] == "a" and node.up is not None and dunder(step[1]):
                    continue
                search.waiting = len(queue)
                yield node, step, holder, child
                if type(child) in PLAIN or id(child) in seen:
                    continue
                what = kind(child)
                if not self.opens(what) or what == "module" and not self.in_game(child) \
                        or what == "class" and not self.written(child) \
                        or what == "object" and not search.engine and self.foreign(child):
                    continue
                if depth >= search.depth:
                    search.deeper += 1
                    continue
                seen[id(child)] = child
                queue.append((Node(node, step, join(node.path, step)), child, depth + 1))

    def work(self, budget):
        """Goes on with the running searches for a moment. Returns whether there
        is more to do."""
        for name, (job, search) in list(self.jobs.items()):
            start = time.time()
            try:
                while time.time() - start < budget:
                    next(job)
                search.spent += time.time() - start
                if search.spent > SECONDS:
                    search.cut = "time"
                    job.close()
                    self.done(name, search)
            except StopIteration:
                self.done(name, search)
            except Exception as e:
                # Something that no other game has done so far.
                search.cut = "error"
                self.problems.append("The search has ended: {0}".format(type(e).__name__))
                self.done(name, search)
        return bool(self.jobs)

    def done(self, name, search):
        self.jobs.pop(name, None)
        if name == "scan":
            self.scan_done(search)
        elif search is not self.finding:
            self.finding, self.found = search, search.fresh

    def find(self, request):
        text = request.get("text")
        running = self.jobs.pop("find", None)
        if text is None:
            # Ends the search, or closes its results.
            if not request.get("stop"):
                self.finding, self.found = None, []
            elif running and running[1] is self.finding:
                self.finding.cut = "stop"
            return
        search = self.finding = Search(request)
        self.found = []
        self.jobs["find"] = self.finder(search, request, text.strip()), search

    def again(self, request):
        """Reads the results of a search again and keeps those that fit now. Until
        it is done, and if it is stopped, they stay as they were."""
        last = self.finding
        if last is None or "find" in self.jobs:
            return
        try:
            goal = Goal(request)
        except ValueError:
            return
        search = Search(request)
        # What the first one has missed is still missing.
        search.number, search.cut, search.deeper = last.number + 1, last.cut, last.deeper
        search.fresh = []
        job = self.next(search, goal, ("", "", ""), self.found, search.fresh)
        self.jobs["find"] = job, search

    def finder(self, search, request, text):
        found, where = self.found, request.get("within") or "all"
        needle, quoted = text.lower(), len(text) > 1 and text[0] == text[-1] == '"'
        inside = needle[1:-1] if quoted else needle
        names, values = where in ("all", "name"), where in ("all", "value")
        # A dot or bracket is a piece of a path. A name alone would also match
        # everything inside of what has that name.
        whole = not quoted and any(c in text for c in ".[")
        number = read_number(text) if text and not quoted else None
        flag = None if quoted else {"true": True, "false": False}.get(needle)
        half = number and number[2] / 2

        def fits(node, step, child):
            if not needle:
                return True
            if names:
                name = join(node.path, step) if whole else step_text(step)
                if needle in name.lower():
                    return True
            cls = type(child)
            if values:
                if cls in TEXTS:
                    own = head(child, 100000)
                    if own is not None and inside in own.lower():
                        return True
                elif cls is bool:
                    if flag is child:
                        return True
                elif cls in INTS:
                    if number and child == number[0]:
                        return True
                elif cls is float:
                    if number and near(child, number[1], half):
                        return True
            if where == "type":
                return needle in class_name(cls).lower() or needle == kind(child)
            return False

        editable, count = request.get("editable"), 0
        for node, step, holder, child in self.walk(search):
            count += 1
            if not count & 63:
                yield
            if fits(node, step, child):
                if editable and (plain(child) is None
                                 or self.fixed(holder, step, child, kind(child))):
                    continue
                if len(found) >= search.limit:
                    search.cut = "limit"
                    return
                found.append((node, step) + (self.sample(child) or ("", None)) + (id(holder),))

    # -- First Scan and Next Scan --

    def forget(self):
        self.undo = None
        self.candidates = []
        self.fresh = []
        self.before = []
        self.report = dict(generation=0)

    def scan(self, request):
        if request.get("step") == "back":
            if "scan" not in self.jobs and self.undo is not None:
                self.candidates, self.before, self.report = self.undo
                self.undo = None
            return
        self.jobs.pop("scan", None)
        step = request.get("step")
        if step == "new":
            self.forget()
        if step not in ("first", "next"):
            return
        search = Search(request)
        search.mode = request.get("mode")
        try:
            goal = Goal(request)
        except ValueError:
            return
        self.fresh = []
        names = [(request.get(part) or "").strip().lower() for part in ("object", "class", "field")]
        if step == "first":
            self.forget()
            job = self.first(search, goal, names)
        else:
            job = self.next(search, goal, names, self.candidates, self.fresh)
        self.jobs["scan"] = job, search

    @staticmethod
    def sample(value):
        """Type and value for a comparison, or None."""
        cls = type(value)
        if cls is bool:
            return "Bool", value
        if cls in INTS:
            return ("Long", value) if -HUGE < value < HUGE else None
        if cls is float:
            return "Double", value
        if cls in TEXTS:
            return None if text_of(value) is None else ("String", value)
        parts = cls not in PLAIN and enum_parts(value)
        if parts:
            return "Enum", (parts[1] if type(parts[1]) in INTS else None, parts[0])
        return None

    @staticmethod
    def named(names, node, step, holder):
        place, cls, name = names
        return ((not place or place in (node.path or "default store").lower())
                and (not cls or cls in class_name(type(holder)).lower())
                and (not name or name in step_text(step).lower()))

    def first(self, search, goal, names):
        fresh, count = self.fresh, 0
        every = not any(names)
        for node, step, holder, child in self.walk(search):
            count += 1
            if not count & 63:
                yield
            sample = self.sample(child)
            if sample and goal.keeps(*sample) and (every or self.named(names, node, step, holder)):
                if len(fresh) >= search.limit:
                    search.cut = "limit"
                    return
                fresh.append((node, step, sample[0], sample[1], id(holder)))

    def next(self, search, goal, names, old, fresh):
        """Reads the old candidates again, and nothing else."""
        known, every = {}, not any(names)
        search.total = len(old)
        for candidate in old:
            node, step, kind_then, last, owner = candidate[:5]
            search.visited += 1
            if not search.visited & 63:
                yield
            holder = self.at(node, known)
            child = get(holder, step) if holder is not MISSING else MISSING
            sample = self.sample(child) if child is not MISSING else None
            if sample and sample[0] != kind_then:
                # A game can turn 5 into 5.5, and that is still the same number.
                if set((sample[0], kind_then)) == set(("Long", "Double")):
                    sample, last = ("Double", float(sample[1])), float(last)
                else:
                    sample = None
            if sample is None:
                search.lost += 1
                continue
            search.replaced += id(holder) != owner
            if goal.keeps(sample[0], sample[1], last) and (
                    every or self.named(names, node, step, holder)):
                kept = self.sample(child)
                fresh.append((node, step, kept[0], kept[1], id(holder), last))

    @staticmethod
    def before_last(candidate):
        """What a result had before the last scan, for the list."""
        return candidate[5] if len(candidate) > 5 else candidate[3]

    def scan_done(self, search):
        if self.report["generation"]:
            self.undo = self.candidates, self.before, self.report
        self.candidates = [c[:5] for c in self.fresh]
        self.before = [self.before_last(c) for c in self.fresh[:RESULTS]]
        self.fresh = []
        self.report = dict(
            generation=self.report["generation"] + 1, time=int(time.time()), mode=search.mode,
            objects=len(set(id(c[0]) for c in self.candidates)), lost=search.lost,
            replaced=search.replaced, cut=bool(search.cut))

    def scanned(self, seen):
        """The results of the scans, with rows if someone looks at them."""
        job = self.jobs.get("scan")
        report = dict(self.report, engine=self.runtime(), run=self.run)
        if job:
            search = job[1]
            report["done"] = search.visited
            report["total"] = getattr(search, "total", search.visited + 200 * search.waiting + 1)
        rows, known = [], {}
        for n, (node, step, _, last, _) in enumerate(
                self.candidates[:RESULTS] if seen is not None else ()):
            path = join(node.path, step)
            holder = self.at(node, known)
            child = get(holder, step) if holder is not MISSING else MISSING
            sample = self.sample(child) if child is not MISSING else None
            row = dict(id=path, group="match", owner=node.path or "Default store",
                       className=class_name(type(holder)) if holder is not MISSING else "",
                       instance=0, name=step_text(step), kind=sample[0] if sample else "",
                       value=self.shown(sample), previous=self.shown((0, self.before[n])),
                       gone=sample is None)
            if sample:
                seen[path] = holder, size(holder)
                fixed = self.fixed(holder, step, child, kind(child))
                if fixed:
                    row["fixed"] = fixed
            rows.append(row)
        return dict(rows=rows, matches=len(self.candidates), searching=bool(job), scan=report,
                    can_back=self.undo is not None)

    @staticmethod
    def shown(sample):
        if not sample:
            return ""
        value = sample[1]
        if type(value) is tuple:
            return value[1]
        if type(value) in TEXTS:
            text = text_of(value) or ""
            return text if len(text) <= LONGEST else text[:LONGEST] + "…"
        if type(value) is bool:
            return "true" if value else "false"
        return "{0!r}".format(value).rstrip("L")

    # -- Changing values, on the main thread --

    def command(self, request):
        """What the trainer asks for, apart from changes."""
        what = request.get("cmd")
        if what == "view":
            opened = [(path, int(start)) for path, start in request.get("open") or ()
                      if type(path) in TEXTS]
            self.view = dict(request, open=opened)
            self.places = self.sent = None
        elif what == "follow":
            self.follow = [p for p in request.get("paths") or () if type(p) in TEXTS][:2000]
        elif what == "find":
            self.find(request)
        elif what == "again":
            self.again(request)
        elif what == "scan":
            self.scan(request)
        elif what == "trust":
            self.trusted = bool(request.get("on"))
        else:
            return False
        return True

    def change(self, path, value, seen=False):
        """Sets a value that has the same type. `seen` is for a value from a
        list: it must still belong to the object that the user has looked at."""
        try:
            way, step = self.resolve(path)
        except Gone:
            raise Refused("{0} is not there any more.".format(path))
        if step is None:
            raise Refused("{0} is not a value.".format(path))
        holder, now = way[-2], way[-1]
        looked = self.seen.get(path) if seen else None
        if looked and (looked[0] is not holder
                       or step[0] == "i" and looked[1] != size(holder)):
            raise Refused("{0} is part of another object or list now. Check its value and "
                          "try again.".format(path))
        what = plain(now)
        if what == "float" and type(value) in INTS:
            value = float(value)
        if self.fixed(holder, step, now, kind(now)) or what is None:
            raise Refused("{0} cannot be changed here.".format(path))
        if plain(value) != what:
            raise Refused("{0} is of another type now: {1}.".format(path, what))
        if not self.trusted and self.guarded(way):
            raise Refused("{0} is persistent data, which all saves share. Allow changes under "
                          "All Variables first.".format(path))
        if type(now) is type(value) and now == value:
            return
        if type(now) is bytes and type(value) is not bytes and all(ord(c) < 128 for c in value):
            value = value.encode("ascii")
        self.put(holder, step, value)
        kept = get(holder, step)
        if type(kept) is not type(value) or kept != value:
            raise Refused("The game did not keep the new value of {0}.".format(path))
        if path.startswith("@screens"):
            self.renpy.exports.restart_interaction()

    def guarded(self, way):
        kept = getattr(self.renpy, "persistent", None)
        several = getattr(kept, "_MultiPersistent", None)
        owner = self.persistent()
        return any(w is owner or several is not None and issubclass(type(w), several)
                   for w in way)

    def put(self, holder, step, value):
        """Writes a value where it is stored. The setters of a class would run
        code of the game, and are left out. Rollback still knows of it."""
        what, key = step
        cls, tracked = type(holder), self.tracked
        if what == "a":
            inside = fields(holder)
            if inside is None or not dict.__contains__(inside, key):
                next(member for name, member in slots(holder) if name == key).__set__(holder, value)
                return

            def write(_):
                dict.__setitem__(inside, key, value)
            if issubclass(cls, tracked.RevertableObject):
                tracked.mutator(write)(holder)
            else:
                write(holder)
            return
        for own, base in ((tracked.RevertableDict, dict), (tracked.RevertableList, list),
                          (collections.deque, collections.deque)):
            if issubclass(cls, base):
                (own if issubclass(cls, own) else base).__setitem__(holder, key, value)
                return
        raise Refused("This kind of collection cannot be changed.")

    def apply(self, path, value, seen=True):
        """The same for the trainer, which hears of a problem later."""
        try:
            self.change(path, value, seen)
        except Refused as e:
            self.problems.append(e.args[0])

    def hold(self, path, value):
        """Puts a locked value back. Returns what is in the way, or nothing."""
        try:
            self.change(path, value)
        except Refused as e:
            return e.args[0]
