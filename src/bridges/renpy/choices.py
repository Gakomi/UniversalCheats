# Shows the choices of an open menu inside of a running Ren'Py game: which ones the
# game offers, why not, and what each one does. A small button opens the panel.
#
# Everything here runs on the main thread, for Python 2.7 and 3, and in a namespace
# of its own like values.py. It draws on the overlay layer, which Ren'Py clears before
# it saves. Nothing of it may get into a save.
from __future__ import absolute_import, division, unicode_literals

import ast
import collections
import json
import sys
import textwrap

NODES = 200     # statements that are followed after a jump
LINES = 80      # of code below one choice
EFFECTS = 3     # in the row of a choice
LONGEST = 160   # characters of one line

# What a line of the script is: it changes something, goes to another place, asks for
# a condition, or is only for the eyes and ears.
DO, GO, IF, SHOW = "do", "go", "if", "show"

BACK, HEAD, STRIPE, EDGE = "#0d1126f2", "#3b2f73f2", "#ffffff0f", "#8b7bd8"
BRIGHT, DIM, YES, NO = "#ffffff", "#a9b0cc", "#1f8a4c", "#a83232"
CODE = {DO: "#8fe3a8", GO: "#8cc8ff", IF: "#ffd27a", SHOW: DIM}


# A line of the script. `when` has the conditions around it, and `to` the label that a
# jump or call goes to.
Line = collections.namedtuple("Line", "depth kind text when to")
# A choice. `shown` is whether the game offers it, and `action` chooses it anyway.
Choice = collections.namedtuple("Choice", "number text shown condition block action")


def short(text, longest=LONGEST):
    text = " ".join(text.split())
    return text if len(text) <= longest else text[:longest] + "…"


def offered(action):
    """Whether a choice on screen can be clicked. Ren'Py 6 shows no others."""
    return action is not None and bool(getattr(action, "sensitive", True))


def quoted(text):
    return '"{0}"'.format(short(text or ""))


def arguments(info):
    """The arguments of a call, as in the script."""
    if info is None:
        return ""
    stars = getattr(info, "starred_indexes", None) or ()
    double = getattr(info, "doublestarred_indexes", None) or ()
    out = []
    for number, (name, value) in enumerate(getattr(info, "arguments", None) or ()):
        before = name + "=" if name else "*" if number in stars else "**" if number in double else ""
        out.append(before + (value or ""))
    return "({0})".format(", ".join(out))


def read(nodes, depth=0, when=()):
    """The statements of a block as lines."""
    for node in nodes or ():
        what = type(node).__name__

        def line(kind, text, to=None):
            return Line(depth, kind, text, when, to)

        if what.startswith("Translate") and what != "TranslateSay" or what == "Label":
            if what == "Label":
                yield line(GO, "label {0}:".format(node.name))
            for inner in read(getattr(node, "block", None), depth, when):
                yield inner
        elif what in ("Say", "TranslateSay"):
            yield line(SHOW, " ".join(filter(None, (node.who, quoted(node.what)))))
        elif what in ("Python", "EarlyPython"):
            source = textwrap.dedent(node.code.source).strip("\n")
            for text in source.split("\n"):
                if text.strip() and not text.lstrip().startswith("#"):
                    inside = (len(text) - len(text.lstrip())) // 4
                    # A pause, music and the like.
                    kind = SHOW if text.lstrip().startswith("renpy.") else DO
                    yield Line(depth + inside, kind, short(text), when, None)
        elif what in ("Jump", "Call"):
            name = node.target if what == "Jump" else node.label
            text = "{0} {1}{2}{3}".format(what.lower(), "expression " if node.expression else "",
                                          name, arguments(getattr(node, "arguments", None)))
            yield line(GO, text, None if node.expression else name)
        elif what == "Return":
            yield line(GO, "return {0}".format(node.expression or "").strip())
        elif what == "If":
            for number, (condition, block) in enumerate(node.entries):
                last = number and condition.strip() == "True"
                text = "else" if last else "{0} {1}".format("elif" if number else "if",
                                                            short(condition))
                yield line(IF, text + ":")
                for inner in read(block, depth + 1, when + (text,)):
                    yield inner
        elif what == "While":
            yield line(IF, "while {0}:".format(short(node.condition)))
            for inner in read(node.block, depth + 1, when + ("repeated",)):
                yield inner
        elif what == "Menu":
            yield line(GO, "menu:")
            for label, condition, block in node.items:
                if block is None:
                    continue
                text = quoted(label)
                if (condition or "True").strip() != "True":
                    text += " if {0}".format(short(condition))
                yield Line(depth + 1, IF, text + ":", when, None)
                for inner in read(block, depth + 2, when + (quoted(label),)):
                    yield inner
        elif what in ("Show", "Scene", "Hide"):
            name = " ".join(node.imspec[0]) if node.imspec else ""
            yield line(SHOW, "{0} {1}".format(what.lower(), name).strip())
        elif what == "With":
            yield line(SHOW, "with {0}".format(node.expr))
        elif what == "UserStatement":
            yield line(SHOW, short(node.line))
        elif what == "Pass":
            yield line(SHOW, "pass")


def after(label):
    """The lines from a label on, until the story goes elsewhere or asks again."""
    nodes, node = [], label.next
    while node is not None and len(nodes) < NODES:
        what = type(node).__name__
        if what in ("Label", "Menu"):
            break
        # Those in a block come one after the other, too.
        if not what.startswith("Translate") or what == "TranslateSay":
            nodes.append(node)
        if what in ("Jump", "Return"):
            break
        node = node.next
    lines = list(read(nodes, 1))
    if type(node).__name__ == "Menu":
        names = [quoted(name) for name, _, block in node.items if block is not None]
        lines.append(Line(1, GO, short("menu: " + ", ".join(names)), (), None))
    return lines


def story(block, find):
    """What a choice does. If it goes to a label right away, also what is there."""
    lines = list(read(block))
    for line in lines:
        if line.to and not line.when:
            label = find(line.to)
            if type(label).__name__ == "Label":
                lines.append(Line(0, GO, "label {0}:".format(line.to), (), None))
                lines.extend(after(label))
            break
    return lines


def effects(lines):
    """The changes in a few words."""
    out = []
    for line in lines:
        if line.kind == DO:
            text = line.text + (" ({0})".format(short(line.when[-1], 40)) if line.when else "")
            if text not in out:
                out.append(text)
    if out:
        more = len(out) - EFFECTS
        return "\n".join(short(text, 90) for text in out[:EFFECTS]) + (
            "\n… and {0} more".format(more) if more > 0 else "")
    return "No changes"


def targets(lines):
    """The labels that a choice itself goes to."""
    out = []
    for line in lines:
        if line.to and line.to not in out:
            out.append(line.to)
    return short(", ".join(out), 60) or "N/A"


class Panel(object):
    def __init__(self, renpy, values):
        self.renpy, self.values = renpy, values
        self.on = self.open = False
        # What the game shows, to notice another menu.
        self.items = None
        self.choices = []
        # The number of the choice with its code below it.
        self.row = None
        self.scroll = None
        renpy.config.overlay_functions.append(self.draw)

    def show(self, on):
        """Whether to show anything at all. True if that has changed."""
        changed, self.on = self.on != on, on
        return changed

    # -- Reading --

    def on_screen(self):
        """What the open menu has on screen."""
        for scope in self.values.screens().values():
            # What the screen was called with. It may make another list from it each time.
            for items in ((scope.get("_kwargs") or {}).get("items"), scope.get("items")):
                if isinstance(items, (list, tuple)):
                    for item in items:
                        if isinstance(item, tuple) and len(item) > 1 and isinstance(
                                item[1], self.renpy.ui.ChoiceReturn):
                            return items
        return None

    def wording(self, label):
        """The text of a choice as the game shows it, without its tags."""
        try:
            label = self.renpy.substitutions.substitute(label)[0]
            label = self.renpy.text.extras.filter_text_tags(label, allow=())
        except Exception:
            # A name in it may only exist once the choice is possible.
            pass
        return short(label.replace("{{", "{"))

    def read(self, items):
        context = self.renpy.game.context()
        menu = self.renpy.game.script.namemap.get(context.current)
        actions = [item[1] for item in items if isinstance(item[1], self.renpy.ui.ChoiceReturn)]
        if type(menu).__name__ != "Menu":
            # A script in Python has asked. There is no code to be found for it.
            return [Choice(n, self.wording(a.label), offered(a), None, None, a)
                    for n, a in enumerate(actions, 1)]
        actions = dict((action.value, action) for action in actions)
        out = []
        for value, (label, condition, block) in enumerate(menu.items):
            # Without a block it is a line above the choices.
            if block is None:
                continue
            action = actions.get(value)
            condition = (condition or "True").strip()
            out.append(Choice(
                len(out) + 1, self.wording(label), offered(action),
                None if condition == "True" else condition, block,
                action or self.renpy.ui.ChoiceReturn(label, value, context.current)))
        return out

    def now(self, code):
        """The variables in a condition with their present values."""
        found = collections.OrderedDict()

        def path(node):
            if isinstance(node, ast.Name):
                return node.id
            if isinstance(node, ast.Attribute):
                before = path(node.value)
                return before and "{0}.{1}".format(before, node.attr)
            if isinstance(node, ast.Subscript):
                before, key = path(node.value), node.slice
                if type(key).__name__ == "Index":
                    key = key.value
                # What holds a number or text also depends on the version of Python.
                for name in ("value", "s", "n"):
                    if type(getattr(key, name, None)) in (int, bytes, type("")):
                        return before and "{0}[{1}]".format(before, json.dumps(getattr(key, name)))
            return None

        def visit(node):
            name = path(node)
            if name:
                try:
                    text = self.values.about(self.values.resolve(name)[0][-1])
                except Exception:
                    text = None
                if text is not None:
                    found[name] = text
                    return
            for child in ast.iter_child_nodes(node):
                visit(child)

        try:
            visit(ast.parse(code, mode="eval"))
        except Exception:
            return ""
        return ", ".join("{0} = {1}".format(name, short(value, 40)) for name, value in found.items())

    # -- Drawing --

    def draw(self):
        """Ren'Py calls this at the start of every interaction."""
        try:
            items = self.on_screen() if self.on else None
            if items is None:
                self.items, self.choices = None, []
                return
            if items is not self.items:
                self.items, self.open, self.row = items, False, None
                self.choices = self.read(items)
                self.scroll = self.renpy.display.behavior.Adjustment()
            widget = self.widget()
        except Exception as e:
            # The game must go on, whatever is in its script.
            self.on = False
            self.values.problems.append(
                "Cannot show the choices in the game: {0} {1}".format(type(e).__name__, e))
            return
        self.renpy.ui.add(widget)

    def again(self):
        self.renpy.exports.restart_interaction()

    def toggle(self):
        self.open = not self.open
        self.again()

    def expand(self, number):
        self.row = None if self.row == number else number
        self.again()

    def pick(self, choice):
        self.open = False
        return choice.action()

    def text(self, text, color=BRIGHT, size=1.0, own=False, **more):
        """A text exactly as it is. `own` is for one of the game, in its own font, as
        only that is sure to have its letters."""
        config = self.renpy.config
        text = text.replace("{", "{{")
        if getattr(config, "lenticular_bracket_ruby", False):
            text = text.replace("【", "【【")
        style = dict(
            size=max(8, int(round(self.unit * 23 * size))), color=color, bold=False, italic=False,
            underline=False, strikethrough=False, kerning=0.0, drop_shadow=None, outlines=[],
            text_align=0.0, justify=False, line_spacing=0, line_leading=0, first_indent=0,
            rest_indent=0, layout="tex", xpos=0, ypos=0, xanchor=0, yanchor=0, xoffset=0,
            yoffset=0)
        if not own:
            style["font"] = "DejaVuSans.ttf"
        style.update(more)
        return self.renpy.text.text.Text(text, style="default", substitute=False, **style)

    def box(self, layout, children, **style):
        box = self.renpy.display.layout.MultiBox(layout=layout, style="default", **style)
        for child in children:
            box.add(child)
        return box

    def frame(self, child, width=None, color=None, x=0, y=0, cls=None, **style):
        style = dict(dict(xpos=0, ypos=0, xanchor=0, yanchor=0), **style)
        if width is not None:
            style.update(xminimum=int(width), xmaximum=int(width))
        if color is not None:
            style["background"] = self.renpy.display.imagelike.Solid(color)
        cls = cls or self.renpy.display.layout.Window
        return cls(child, style="default", xpadding=int(x * self.unit),
                   ypadding=int(y * self.unit), **style)

    def button(self, text, clicked, color, hover="#5a4bb0", size=1.0, center=False, **style):
        solid = self.renpy.display.imagelike.Solid
        middle = dict(xpos=.5, xanchor=.5) if center else {}
        return self.renpy.display.behavior.Button(
            self.text(text, size=size, **middle), style="default", clicked=clicked,
            background=solid(color), hover_background=solid(hover),
            xpadding=int(10 * self.unit), ypadding=int(4 * self.unit),
            **dict(dict(xpos=0, ypos=0, xanchor=0, yanchor=0), **style))

    def widget(self):
        renpy = self.renpy
        wide, high = renpy.config.screen_width, renpy.config.screen_height
        small = renpy.exports.variant("small")
        self.unit = high / 1080 * (1.35 if small else 1.0)
        hidden = len([c for c in self.choices if not c.shown])
        title = "≡ Choices detected" + (" ({0} hidden)".format(hidden) if hidden else "")
        keys = {str("alt_K_c"): self.toggle}
        parts = [self.button(title, self.toggle, "#232a5ce0", xpos=0, ypos=int(high * .045))]
        if self.open:
            parts.append(self.panel(int(wide * (.96 if small else .76)), int(high * .1), high))
            for choice in self.choices[:9]:
                keys[str("alt_K_{0}".format(choice.number))] = \
                    lambda choice=choice: self.pick(choice)
        parts.append(renpy.display.behavior.Keymap(**keys))
        return self.box("fixed", parts)

    def panel(self, width, top, high):
        unit, border = self.unit, max(1, int(round(2 * self.unit)))
        inner = width - 2 * border
        edge = int(48 * unit)
        close = self.button("X", self.toggle, "#b00020", hover="#e0304a", center=True,
                            xminimum=edge, xmaximum=edge)
        head = self.frame(self.box("horizontal", [
            self.frame(self.text("≡ Choices"), inner - edge, x=12, y=4), close]), inner, HEAD)
        hint = self.frame(self.text(
            "Alt+C opens and closes this. Alt+1 to Alt+9 choose right away, also what is hidden.",
            DIM, .8), inner, x=14, y=8)
        # The scroll bar needs some room.
        room = inner - 40 * unit
        self.widths = [room * part for part in (.04, .24, .11, .29, .10, .12, .10)]
        titles = ("#", "Choice", "Visible", "What it does", "Code", "Next label", "")
        titles = self.line([self.text(title, bold=True) for title in titles], None)
        rows = []
        for choice in self.choices:
            rows.extend(self.rows(choice, room))
        view = self.renpy.display.viewport.Viewport(
            self.box("vertical", rows), style="viewport", mousewheel=True, draggable=True,
            yadjustment=self.scroll, xfill=False, yfill=False, xmaximum=int(room),
            ymaximum=int(high * .62))
        solid = self.renpy.display.imagelike.Solid
        bar = self.renpy.display.behavior.Bar(
            adjustment=self.scroll, style="default", bar_vertical=True, bar_invert=True,
            xminimum=int(8 * unit), xmaximum=int(8 * unit),
            fore_bar=solid("#ffffff20"), aft_bar=solid("#ffffff20"), thumb=solid(EDGE),
            unscrollable="hide")
        # The bar gets the height of the list.
        side = self.renpy.display.layout.Side("c r", style="default", spacing=int(8 * unit))
        side.add(view)
        side.add(bar)
        body = self.frame(self.box("vertical", [titles, side]), inner, x=12, y=6)
        # A phone has no keys.
        parts = [head, body] if self.renpy.exports.variant("mobile") else [head, hint, body]
        whole = self.frame(self.box("vertical", parts), inner, BACK)
        x = (self.renpy.config.screen_width - width) // 2
        return self.frame(whole, width, EDGE, cls=self.sheet(), xpos=x, ypos=top,
                          left_padding=border, right_padding=border, top_padding=border,
                          bottom_padding=border)

    def sheet(self):
        """A window that keeps clicks from the game behind it."""
        display, pygame = self.renpy.display, sys.modules.get("pygame_sdl2") or sys.modules["pygame"]
        base = display.layout.Window

        class Sheet(base):
            def render(self, *args):
                rv = base.render(self, *args)
                rv.add_focus(self, None, 0, 0, rv.width, rv.height)
                return rv

            def event(self, ev, x, y, st):
                rv = base.event(self, ev, x, y, st)
                if rv is None and ev.type in (pygame.MOUSEBUTTONDOWN, pygame.MOUSEBUTTONUP):
                    wide, high = self.window_size
                    if 0 <= x < wide and 0 <= y < high:
                        raise display.core.IgnoreEvent()
                return rv
        return Sheet

    def line(self, cells, color):
        cells = [self.frame(cell, width, x=5, y=5) for cell, width in zip(cells, self.widths)]
        return self.frame(self.box("horizontal", cells), sum(self.widths), color)

    def rows(self, choice, room):
        number, opened = choice.number, self.row == choice.number
        find = self.renpy.game.script.namemap.get
        lines = story(choice.block, find)
        expand = lambda: self.expand(number)
        known = bool(choice.block)
        yes = self.button("True" if choice.shown else "False", expand if known else None,
                          YES if choice.shown else NO, size=.9)
        code = self.button("Hide" if opened else "Show", expand, "#2d3670", size=.9) \
            if known else self.text("Not found", DIM)
        yield self.line([
            self.text("{0}".format(number), DIM), self.text(choice.text, own=True), yes,
            self.text(effects(lines) if known else "Unknown", CODE[DO], .85), code,
            self.text(targets(list(read(choice.block))), CODE[GO], .85),
            self.button("Select", lambda: self.pick(choice), "#2d3670", size=.9),
        ], STRIPE if number % 2 else None)
        if not opened:
            return
        if choice.condition:
            now = self.now(choice.condition)
            text = "Only if: {0}".format(short(choice.condition, 400))
            below = [self.text(text + ("\nNow: " + now if now else ""), CODE[IF], .9)]
        elif not choice.shown:
            below = [self.text("The game has offered this before, and does so only once.", DIM, .9)]
        else:
            below = [self.text("Always visible", DIM, .9)]
        for line in lines[:LINES]:
            below.append(self.text(line.text, CODE[line.kind], .85, own=line.kind == SHOW,
                                   xoffset=int(line.depth * 24 * self.unit)))
        if len(lines) > LINES:
            below.append(self.text("… and {0} more lines".format(len(lines) - LINES), DIM, .85))
        yield self.frame(self.box("vertical", below, spacing=int(3 * self.unit)), room, "#00000059",
                         x=40, y=10)
