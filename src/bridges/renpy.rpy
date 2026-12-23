init 999 python:
    def _uc_start():
        import json, math, select, socket, threading
        import renpy

        try:
            texts, integers = (str, unicode), (int, long)
        except NameError:
            texts, integers = (str,), (int,)

        defaults = vars(renpy.defaultstore) if hasattr(renpy, "defaultstore") else {}
        closed = threading.Event()
        timing = {"speed": 1.0}
        saved = []

        def save_preferences(*args, **kwargs):
            # Preferences are part of persistent data, including on game exit.
            current = [(obj, attr, getattr(obj, attr)) for obj, attr, base in saved]
            try:
                for obj, attr, base in saved:
                    setattr(obj, attr, base)
                return timing["save"](*args, **kwargs)
            finally:
                for obj, attr, value in current:
                    setattr(obj, attr, value)

        def set_speed(value):
            if closed.is_set():
                value = 1.0
            if not 0.25 <= value <= 10 or value == timing["speed"]:
                return
            core = renpy.display.core
            if timing["speed"] == 1.0:
                prefs = renpy.game.preferences
                for obj, attr in ((renpy.config, "skip_delay"), (prefs, "text_cps"),
                                  (prefs, "afm_time")):
                    base = getattr(obj, attr, None)
                    if base:
                        saved.append((obj, attr, base))
                timing["mult"] = getattr(core, "time_mult", None)
                timing.setdefault("clock", core.get_time)
                if hasattr(renpy.persistent, "save"):
                    timing["save"] = renpy.persistent.save
                    renpy.persistent.save = save_preferences
            for obj, attr, base in saved:
                scaled = base * value if attr == "text_cps" else base / value
                if attr == "skip_delay":
                    scaled = max(1, int(round(scaled)))
                setattr(obj, attr, base if value == 1.0 else scaled)
            # Keep the display clock continuous across changes. Pauses and
            # ATL already use this clock, so don't also divide pause lengths.
            now = core.get_time()
            if timing["mult"] is not None and hasattr(core, "perf_base"):
                core.time_mult = timing["mult"] * value
                core.time_base += now - core.get_time()
            else:
                clock = timing["clock"]
                start = clock()
                # Older versions use wall time at 1x regardless of time_base.
                # Retain only the elapsed offset on reset, or running pauses
                # would stall until wall time caught up with fast-forward.
                core.get_time = lambda: now + (clock() - start) * value
            if value == 1.0:
                if getattr(renpy.persistent, "save", None) is save_preferences:
                    renpy.persistent.save = timing["save"]
                del saved[:]
            timing["speed"] = value

        def kind(value):
            if type(value) is bool:
                return "bool"
            if type(value) in integers and -(2**63) <= value < 2**63:
                return "int"
            if type(value) is float and not (math.isnan(value) or math.isinf(value)):
                return "float"
            if type(value) in texts and len(value) <= 256:
                return "str"

        def allowed(key, value):
            return (type(key) in texts and key and not key.startswith(("_", "renpy"))
                    and key not in defaults and kind(value) is not None)

        def apply(key, value):
            current = renpy.store.__dict__.get(key)
            if not closed.is_set() and allowed(key, current) and kind(current) == kind(value):
                setattr(renpy.store, key, value)

        # Only touched on the main thread.
        locks = {}

        def lock(op, key, value):
            if op == "lock":
                locks[key] = value
            else:
                locks.pop(key, None)
            hold()

        def hold():
            if closed.is_set():
                locks.clear()
                set_speed(1.0)
            if not locks or renpy.game.context().init_phase:
                return
            for key, value in locks.items():
                if renpy.store.__dict__.get(key) != value:
                    apply(key, value)

        # Runs about 20 times per second while the game is interacting.
        if hasattr(renpy.config, "periodic_callbacks"):
            renpy.config.periodic_callbacks.append(hold)
        else:
            previous = renpy.config.periodic_callback

            def periodic():
                if previous is not None:
                    previous()
                hold()

            renpy.config.periodic_callback = periodic

        def run():
            conn = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            try:
                conn.settimeout(3)
                conn.connect(("127.0.0.1", 18492))
                conn.sendall("__SESSION__\n".encode("ascii"))
                pending = b""
                while True:
                    if renpy.game.context().init_phase:
                        closed.wait(0.1)
                        continue
                    store = {k: v for k, v in renpy.store.__dict__.copy().items() if allowed(k, v)}
                    state = dict(speed=timing["speed"], store=store, gold=0, actors={}, items={}, switches={}, variables={})
                    frame = json.dumps(dict(type="snapshot", state=state), ensure_ascii=True)
                    conn.sendall((frame + "\n").encode("ascii"))
                    if not select.select([conn], [], [], 0.25)[0]:
                        continue
                    chunk = conn.recv(8192)
                    if not chunk:
                        return
                    pending += chunk
                    while b"\n" in pending:
                        line, pending = pending.split(b"\n", 1)
                        cmd = json.loads(line.decode("utf-8"))
                        if cmd.get("cmd") == "set_speed":
                            renpy.exports.invoke_in_main_thread(set_speed, float(cmd["speed"]))
                        elif cmd.get("op"):
                            renpy.exports.invoke_in_main_thread(lock, cmd["op"], cmd["key"], cmd["value"])
                        elif cmd.get("type") == "store":
                            renpy.exports.invoke_in_main_thread(apply, cmd["key"], cmd["value"])
                    if len(pending) > 65536:
                        return
            except (OSError, socket.error, ValueError):
                pass
            finally:
                closed.set()
                conn.close()
                if timing["speed"] != 1.0:
                    renpy.exports.invoke_in_main_thread(set_speed, 1.0)

        worker = threading.Thread(target=run, name="UniversalCheats")
        worker.daemon = True
        worker.start()

    _uc_start()
    del _uc_start
