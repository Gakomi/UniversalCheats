/*:
 * @target MV MZ
 * @plugindesc Temporary local RpgmCheats session.
 */
(function () {
    "use strict";
    var socket = new WebSocket("__BRIDGE_URL__");
    var timer, last = "", locks = {}, toggle = { codes: [33] };
    var speed = 1, speedAccum = 0, original;

    function updateMain() {
        // MZ's PIXI ticker already accounts for elapsed time and renders.
        var mz = typeof this.determineRepeatNumber === "function";
        var elapsed = 1;
        if (!mz && this._deltaTime && typeof this._currentTime === "number") {
            var now = performance.now();
            elapsed = Math.max(0, Math.min((now - this._currentTime) / 1000, 0.25)) / this._deltaTime;
            this._currentTime = now;
        }
        speedAccum += speed * elapsed;
        var ticks = Math.floor(speedAccum + 1e-9);
        speedAccum -= ticks;
        for (var i = 0; i < ticks; ++i) {
            if (mz) original.apply(this, arguments);
            else {
                this.updateInputData();
                this.changeScene();
                this.updateScene();
            }
        }
        if (!mz) {
            this.renderScene();
            if (this.requestUpdate) this.requestUpdate();
        }
    }

    function setSpeed(value) {
        if (typeof value !== "number" || !isFinite(value)) return;
        speed = Math.max(0.25, Math.min(value, 10));
        speedAccum = 0;
        if (speed === 1) {
            if (original && SceneManager.updateMain === updateMain) SceneManager.updateMain = original;
            original = null;
        } else if (!original) {
            original = SceneManager.updateMain;
            SceneManager.updateMain = updateMain;
        }
    }

    function ready() {
        return window.$gameParty && window.$gameActors && window.$gameSwitches &&
            window.$gameVariables && window.$dataItems && window.$dataSystem &&
            !(window.Scene_Title && SceneManager._scene instanceof Scene_Title) &&
            !(window.Scene_Boot && SceneManager._scene instanceof Scene_Boot);
    }

    function named(names, values, fallback) {
        var result = {};
        for (var i = 1; i < names.length; i++) {
            var value = values[i] === undefined ? fallback : values[i];
            // Sparse switch arrays in older save files can contain nulls.
            if (fallback === false) value = !!value;
            // Some plugins store cyclic engine objects in a game variable.
            if (value && typeof value === "object") {
                try { value = JSON.parse(JSON.stringify(value)); }
                catch (_) { value = "[non-JSON object]"; }
            }
            result[i] = { name: names[i] || "", value: value };
        }
        return result;
    }

    function snapshot() {
        var actors = {}, items = {};
        $gameActors._data.forEach(function (a, id) {
            if (!a || !id) return;
            var stats = [];
            for (var i = 0; i < 8; i++) stats.push(a.param(i));
            actors[id] = {
                name: a.name(), level: a.level, hp: a.hp, mp: a.mp,
                exp: a.currentExp(), stats: stats
            };
        });
        $dataItems.forEach(function (item, id) {
            if (id && item) items[id] = { name: item.name, value: $gameParty._items[id] || 0 };
        });
        return {
            speed: speed, gold: $gameParty._gold, actors: actors, items: items,
            switches: named($dataSystem.switches, $gameSwitches._data, false),
            variables: named($dataSystem.variables, $gameVariables._data, 0)
        };
    }

    function integer(n, min) {
        if (typeof n !== "number" || !isFinite(n) || Math.floor(n) !== n ||
            n < min || n > 9007199254740991) throw Error("Invalid integer");
        return n;
    }

    function apply(c) {
        if (!ready()) throw Error("Game is not loaded");
        if (c.type === "gold") {
            $gameParty.gainGold(integer(c.value, 0) - $gameParty._gold);
            return;
        }
        var id = integer(c.id, 1), value = c.value;
        switch (c.type) {
        case "item":
            if (!$dataItems[id]) throw Error("Unknown item");
            $gameParty.gainItem($dataItems[id], integer(value, 0) - ($gameParty._items[id] || 0));
            break;
        case "switch":
            if (id >= $dataSystem.switches.length || typeof value !== "boolean") throw Error("Invalid switch");
            $gameSwitches.setValue(id, value);
            break;
        case "variable":
            if (id >= $dataSystem.variables.length) throw Error("Invalid variable");
            $gameVariables.setValue(id, value);
            break;
        case "actor":
        case "stat":
            var a = $gameActors._data[id];
            if (!a) throw Error("Unknown actor");
            integer(value, 0);
            if (c.type === "stat") {
                var index = integer(c.index, 0);
                if (index > 7) throw Error("Invalid parameter");
                var rate = a.paramRate(index) * a.paramBuffRate(index);
                if (!(rate > 0)) throw Error("Parameter is locked by a zero rate");
                var target = Math.min(a.paramMax(index), Math.max(a.paramMin(index), value));
                a.addParam(index, Math.round((target - a.param(index)) / rate));
            } else {
                switch (c.field) {
                case "hp": a.setHp(value); break;
                case "mp": a.setMp(value); break;
                case "level": a.changeLevel(value, false); break;
                case "exp": a.changeExp(value, false); break;
                default: throw Error("Invalid actor field");
                }
            }
            break;
        default: throw Error("Invalid edit");
        }
    }

    function read(c) {
        var a = $gameActors._data[c.id];
        switch (c.type) {
        case "gold": return $gameParty._gold;
        case "item": return $gameParty._items[c.id] || 0;
        case "switch": return !!$gameSwitches._data[c.id];
        case "variable": return $gameVariables._data[c.id];
        case "stat": return a && a.param(c.index);
        case "actor": return a && (c.field === "exp" ? a.currentExp() : a[c.field]);
        }
    }

    // `held` is what the game stored for the locked value, which can differ
    // when the engine clamps it. Only write when the game moves away from it.
    function hold() {
        if (!ready()) return;
        Object.keys(locks).forEach(function (key) {
            var lock = locks[key];
            if (lock.failed) return;
            try {
                if (read(lock.edit) === lock.held) return;
                apply(lock.edit);
                lock.held = read(lock.edit);
            } catch (error) { lock.failed = true; report(error); }
        });
    }
    function frame() {
        if (socket.readyState > 1) return;
        hold();
        requestAnimationFrame(frame);
    }
    if (window.requestAnimationFrame) requestAnimationFrame(frame);

    function report(error) {
        if (socket.readyState === 1) socket.send(JSON.stringify({ type: "error", message: String(error) }));
    }
    function publish(force) {
        if (socket.readyState !== 1 || socket.bufferedAmount > 0) return;
        try {
            var text = JSON.stringify(ready() ? { type: "snapshot", state: snapshot() } : { type: "waiting" });
            if (force || text !== last) socket.send(text);
            last = text;
        } catch (error) { report(error); }
    }
    socket.onopen = function () {
        publish(true);
        timer = setInterval(function () { publish(false); }, 350);
    };
    socket.onmessage = function (event) {
        try {
            var c = JSON.parse(event.data);
            if (c.type === "hotkey") { toggle = c; return; }
            if (c.op) {
                var key = [c.type, c.id, c.field, c.index].join(":");
                if (c.op === "lock") locks[key] = { edit: c, held: c.value };
                else delete locks[key];
                hold();
                return;
            }
            if (c.cmd === "set_speed") setSpeed(c.speed);
            else apply(c);
        }
        catch (error) { report(error); }
        last = "";
        publish(true);
    };
    // Native Wayland windows may never deliver the overlay key to an X11 hotkey.
    // Leave the game's normal keyboard and pointer handling untouched.
    function toggleKey(event) {
        if (toggle.codes.indexOf(event.keyCode) >= 0 && !event.repeat && !event.metaKey &&
            !event.ctrlKey === !toggle.ctrl && !event.altKey === !toggle.alt &&
            !event.shiftKey === !toggle.shift && socket.readyState === 1) {
            socket.send('{"type":"overlay"}');
        }
    }
    if (window.addEventListener) window.addEventListener("keydown", toggleKey, false);
    socket.onclose = function () {
        setSpeed(1);
        clearInterval(timer);
        locks = {};
        if (window.removeEventListener) window.removeEventListener("keydown", toggleKey, false);
    };
}());
