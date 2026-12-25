"""Exercises the bridge in a real game and prints what it finds.

Run by game.sh. See android/unity_bridge_native/README.md.
"""
import collections
import glob
import random
import re
import sys
import time

from trainer import Trainer


def memory():
    """MB used by the largest process of this namespace, which is the game."""
    sizes = [0]
    for path in glob.glob("/proc/[0-9]*/status"):
        try:
            found = re.search(r"VmRSS:\s+(\d+)", open(path).read())
            sizes.append(int(found[1]) // 1024 if found else 0)
        except OSError:
            pass
    return max(sizes)


def show(rows, count):
    for r in random.sample(rows, min(count, len(rows))):
        print("  ", r["id"], "|", f'{r["owner"]}/{r["className"]}.{r["name"]}', "|", r["kind"], r["value"][:40].replace("\n", " "))


def path_of(row):
    return f'{row["owner"]}/{row["className"]}.{row["name"]}'


def fields(t):
    t.send("view", "field")
    t.send("scan")
    start = time.time()
    t.wait(lambda s: t.rows("field"), 60, "fields")
    seconds = time.time() - start
    t.wait()
    rows = t.rows("field")
    assert len({r["id"] for r in rows}) == len(rows), "ids are not unique"
    print(f"fields: {len(rows)} in {seconds:.2f} s, {t.size} bytes, classes {len({r['className'] for r in rows})}, "
          f"static {sum(r['owner'] == 'static' for r in rows)}, nested {sum('.' in r['name'] or '[' in r['name'] for r in rows)}, "
          f"{dict(collections.Counter(r['kind'] for r in rows))} {t.state['message']}")
    return rows


def numbers(t, exclude=("Bool", "Enum", "String")):
    return [r for r in t.rows("match") if r["kind"] not in exclude and not r.get("gone") and abs(float(r["value"])) < 1e6]


def edit(t):
    """Changes numbers that the game leaves alone."""
    done = failed = 0
    for row in random.sample(numbers(t), min(20, len(numbers(t)))):
        wanted = str(int(float(row["value"])) % 100 + 7)
        t.send("match", row["id"], row["kind"], wanted)
        t.wait()
        now = [r["value"] for r in t.rows("match") if r["id"] == row["id"]]
        done += now == [wanted]
        failed += now != [wanted]
        t.send("match", row["id"], row["kind"], row["value"])
    t.wait()
    print(f"edits: {done} read back, {failed} changed again by the game; {t.state['message']}")


def lock(t):
    """Locks numbers that the game changes all the time."""
    t.scan("first unknown")
    for _ in range(3):
        time.sleep(0.4)
        t.scan("next changed")
    rows = numbers(t)[:10]
    print("changing:", len(numbers(t)))
    show(rows, 5)
    for row in rows:
        t.send("match", row["id"], row["kind"], "42", op="lock")
    time.sleep(0.5)
    t.wait()
    held = collections.Counter()
    for _ in range(6):
        t.wait()
        for row in rows:
            now = [r["value"] for r in t.rows("match") if r["id"] == row["id"]]
            held[now == ["42"]] += 1
    for row in rows:
        t.send("match", row["id"], row["kind"], "42", op="unlock")
    t.wait()
    print(f"locks: {held[True]} samples held, {held[False]} not; {t.state['message']}")


def pins(t, rows):
    """Pins values by their path alone, as after a restart."""
    rows = random.sample(rows, min(40, len(rows)))
    for row in rows:
        t.send("track", path_of(row))
    start = time.time()
    try:
        t.wait(lambda s: len(t.rows("path")) >= len({path_of(r) for r in rows}), 15)
    except TimeoutError:
        pass
    found = {r["id"]: r for r in t.rows("path")}
    print(f"pins: {len(found)} of {len({path_of(r) for r in rows})} found after {time.time() - start:.2f} s")
    for row in rows:
        if path_of(row) not in found:
            print("   missing", path_of(row))
        t.send("untrack", path_of(row))
    t.wait(lambda s: not t.rows("path"), 10, "untrack")


def main():
    minutes = float(sys.argv[1]) if len(sys.argv) > 1 else 1
    random.seed(1)
    t = Trainer()
    t.accept(300)
    t.wait(timeout=60)
    print("connected", {k: v for k, v in t.state.items() if k != "rows"}, flush=True)
    end = time.time() + minutes * 60
    turn = 0
    while time.time() < end:
        turn += 1
        print(f"--- turn {turn}, {memory()} MB", flush=True)
        rows = fields(t)
        if turn == 1:
            show(rows, 25)
        t.send("view", "match")
        for scan in ("first unknown", "first exact 100", "first unknown kind=Enum", "first unknown kind=Text", "first exact 100 scope=object",
                     "first unknown object=static", "first exact 1"):
            matches, seconds = t.scan(scan)
            print(f"{scan}: {matches} in {seconds:.2f} s, {t.state['scan']}", flush=True)
            if turn == 1 or turn == 4:
                show(t.rows("match"), 12)
            matches, seconds = t.scan("next unchanged")
            print(f"  unchanged: {matches} in {seconds:.2f} s, {t.state['scan']['lost']} lost", flush=True)
        edit(t)
        lock(t)
        t.new_scan()
        pins(t, rows)
        t.raw({"cmd": "set_speed", "speed": 2})
        t.wait(lambda s: s["scale"] == 2, 10, "speed")
        if turn % 3 == 0:
            t.close()
            start = time.time()
            t.accept(30)
            t.wait(timeout=30)
            print(f"reconnected after {time.time() - start:.1f} s, speed {t.state['scale']}")
        else:
            t.raw({"cmd": "set_speed", "speed": 1})
            t.wait(lambda s: s["scale"] == 1, 10, "normal speed")
        sys.stdout.flush()
    print("snapshots", t.snapshots, "beats", t.beats, "memory", memory())


main()
