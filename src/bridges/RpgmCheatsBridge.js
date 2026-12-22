/*:
 * @target MV MZ
 * @plugindesc Temporary local RpgmCheats session.
 */
(function () {
    "use strict";
    var socket = new WebSocket("__BRIDGE_URL__");
    var timer, last = "";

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
            gold: $gameParty._gold, actors: actors, items: items,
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
        try { apply(JSON.parse(event.data)); }
        catch (error) { report(error); }
        last = "";
        publish(true);
    };
    // Native Wayland windows may never deliver PageUp to an X11 hotkey.
    // Leave the game's normal keyboard and pointer handling untouched.
    function pageUp(event) {
        if (event.keyCode === 33 && !event.repeat && !event.ctrlKey && !event.altKey &&
            !event.shiftKey && !event.metaKey && socket.readyState === 1) {
            socket.send('{"type":"overlay"}');
        }
    }
    if (window.addEventListener) window.addEventListener("keydown", pageUp, false);
    socket.onclose = function () {
        clearInterval(timer);
        if (window.removeEventListener) window.removeEventListener("keydown", pageUp, false);
    };
}());
