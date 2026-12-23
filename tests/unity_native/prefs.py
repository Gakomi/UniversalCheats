"""Reads and changes a preference that every game has. Used as PROBE=prefs.py."""
import sys

from trainer import Trainer

KEY = "Screenmanager Resolution Width"


def read(t):
    return next((r["value"] for r in t.rows("pref") if r["id"] == KEY), None)


def main():
    t = Trainer()
    t.accept(300)
    t.wait(timeout=60)
    t.send("view", "pref")
    t.send("lookup", "no such key")
    t.wait(lambda s: s["message"] == "PlayerPrefs key not found", 20, "refusal")
    t.send("lookup", KEY)
    t.wait(lambda s: read(t), 10, KEY)
    before = read(t)
    t.send("pref", KEY, "Int", "801")
    t.wait(lambda s: read(t) == "801", 10, "edit")
    t.send("pref", KEY, "Int", "802", op="lock")
    t.wait(lambda s: read(t) == "802", 10, "lock")
    t.send("pref", KEY, op="unlock")
    t.send("pref", KEY, "Int", before)
    t.wait(lambda s: read(t) == before, 10, "restore")
    print("preferences work:", KEY, before, t.state["message"])


sys.exit(main())
