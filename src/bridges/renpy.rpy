init 999 python:
    def _uc_start():
        import json, select, socket, sys, threading, time, types
        import renpy

        # Everything about variables is in renpy/values.py, and the choices are in
        # renpy/choices.py. Ren'Py has an `eval` of its own, and `exec` is written
        # differently in Python 2.
        def load(name, source):
            python = sys.modules.get("__builtin__") or sys.modules["builtins"]
            module = {"__name__": str("universal_cheats_" + name), "__builtins__": python}
            code = compile(source, "universal_cheats_" + name + ".py", "exec", 0, True)
            types.FunctionType(code, module)()
            return module

        values = load("values", __VALUES__)["Values"](renpy)
        panel = load("choices", __CHOICES__)["Panel"](renpy, values)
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

        def apply(key, value):
            if not closed.is_set():
                values.apply(key, value)

        # Only touched on the main thread. The second one has the locks that cannot
        # be held, and why.
        locks, failed = {}, {}

        def lock(op, key, value):
            failed.pop(key, None)
            if op == "lock":
                locks[key] = value
            else:
                locks.pop(key, None)
            hold()

        # Ren'Py 7.4 and older cannot call functions on the main thread, so
        # the periodic callback runs them instead.
        waiting = []
        call = getattr(renpy.exports, "invoke_in_main_thread", None)
        if call is None:
            def call(*job):
                waiting.append(job)

        def hold():
            while waiting:
                job = waiting.pop(0)
                job[0](*job[1:])
            if closed.is_set():
                locks.clear()
                set_speed(1.0)
            if not locks or renpy.game.context().init_phase:
                return
            for key, value in locks.items():
                problem = values.hold(key, value)
                if problem and failed.get(key) != problem:
                    values.problems.append(problem)
                failed[key] = problem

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

        def show_choices(on):
            if panel.show(on):
                call(renpy.exports.restart_interaction)

        def obey(cmd):
            if cmd.get("cmd") == "set_speed":
                call(set_speed, float(cmd["speed"]))
            elif cmd.get("op"):
                call(lock, cmd["op"], cmd["key"], cmd["value"])
            elif cmd.get("type") == "store":
                call(apply, cmd["key"], cmd["value"])
            else:
                values.command(cmd)
                if cmd.get("cmd") == "view":
                    show_choices(bool(cmd.get("choices")))

        def run():
            conn = socket.socket(socket.AF_INET, socket.SOCK_STREAM)

            def say(line):
                conn.sendall((line + "\n").encode("ascii"))

            try:
                conn.settimeout(3)
                conn.connect(("127.0.0.1", 18492))
                say("__SESSION__")
                pending = b""
                due = 0
                while True:
                    if renpy.game.context().init_phase:
                        closed.wait(0.1)
                        continue
                    now = time.time()
                    if not now < due <= now + 1:
                        due = now + 0.25
                        try:
                            say(values.frame(timing["speed"]))
                        except (OSError, socket.error):
                            raise
                        except Exception as e:
                            # One strange object must not end the connection.
                            due = now + 1
                            values.problems.append("Cannot read this: " + type(e).__name__)
                        while values.problems:
                            say(json.dumps(dict(type="error", message=values.problems.popleft())))
                    # Searches take turns with the game, which needs the same lock
                    # of Python for every step.
                    busy = values.work(0.004)
                    wait = 0.006 if busy else max(0, min(0.25, due - time.time()))
                    if not select.select([conn], [], [], wait)[0]:
                        continue
                    chunk = conn.recv(65536)
                    if not chunk:
                        return
                    pending += chunk
                    while b"\n" in pending:
                        line, pending = pending.split(b"\n", 1)
                        try:
                            obey(json.loads(line.decode("utf-8")))
                        except (ValueError, KeyError, TypeError, AttributeError):
                            values.problems.append("The game did not understand a command.")
                    if len(pending) > 4194304:
                        return
                    # The answer should not take long.
                    due = min(due, time.time() + 0.03)
            except (OSError, socket.error):
                pass
            finally:
                closed.set()
                conn.close()
                values.reset()
                show_choices(False)
                if timing["speed"] != 1.0:
                    call(set_speed, 1.0)

        def serve():
            run()
            # A patched Android app stays patched, so wait for the next session.
            while __PERMANENT__:
                time.sleep(2)
                closed.clear()
                run()

        worker = threading.Thread(target=serve, name="UniversalCheats")
        worker.daemon = True
        worker.start()

    _uc_start()
    del _uc_start
