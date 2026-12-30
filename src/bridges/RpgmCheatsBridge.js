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

    // Read stored balances: some plugin getters create accounts during a scan.
    // Pair each balance with its plugin's own mutator to preserve caps.
    function skillAccount(id) {
        var a = $gameActors._data[id];
        if (!a) return;
        var api = window.HBMSkillTree;
        if (api && typeof api.gainSp === "function" && window.$gameSystem) {
            var tree = $gameSystem._hbmSkillTree;
            var account = tree && tree.actors && tree.actors[id];
            return { sp: account ? account.sp : 0, gain: function (delta) {
                api.gainSp(id, delta);
                refreshHbm(id);
            } };
        }
        // Unagiootoro's SkillTree declares a global `let`, not a window property.
        if (typeof $skillTreeData !== "undefined" && $skillTreeData &&
            $skillTreeData._actorSp && typeof $skillTreeData.gainSp === "function" &&
            typeof a.gainSp === "function" && $skillTreeData._actorSp[id] != null) {
            return { sp: $skillTreeData._actorSp[id], gain: a.gainSp.bind(a) };
        }
        // NRP_LearnSkillList party mode already appears in Variables.
        if (typeof a.currentSkillPoint === "function" && typeof a.changeSkillPoint === "function") {
            if (window.PluginManager && typeof PluginManager.parameters === "function" &&
                PluginManager.parameters("NRP_LearnSkillList").SkillPointType === "party") return;
            if (typeof a.skillPoint === "number") {
                return { sp: a.skillPoint, gain: a.changeSkillPoint.bind(a) };
            }
        }
        // Other actor plugins with an explicit skill-point balance and delta API.
        if (typeof a.gainSkillPoints === "function") {
            var points = typeof a.skillPoints === "number" ? a.skillPoints : a._skillPoints;
            return { sp: points, gain: a.gainSkillPoints.bind(a) };
        }
    }

    function skillPoints(id) {
        try {
            var account = skillAccount(id);
            if (account) return integer(account.sp, 0);
        } catch (_) { /* An incompatible plugin must not block regular snapshots. */ }
    }

    function setSkillPoints(id, value) {
        var account = skillAccount(id);
        if (!account) throw Error("Skill points unavailable");
        var old = integer(account.sp, 0);
        if (old !== value) account.gain(value - old);
    }

    function refreshHbm(id) {
        var scene = SceneManager._scene;
        if (window.Scene_HBMSkillTree && scene instanceof window.Scene_HBMSkillTree &&
            scene._actorId === id && scene._spWindow && scene._treeWindow && scene._info) {
            scene._treeWindow.refresh();
            scene.refreshSp();
            scene.refreshInfo();
        }
    }

    // Discover save-backed plugin data, without following engine internals or
    // calling plugin accessors. Use the same named-value protocol as Ren'Py.
    var pluginFields = Object.create(null);
    var actorCore = new Set(("_actorId _name _nickname _profile _classId _level _exp _skills _equips " +
        "_actionInputIndex _lastMenuSkill _lastBattleSkill _lastCommandSymbol _characterName " +
        "_characterIndex _faceName _faceIndex _battlerName _hp _mp _tp _hidden _paramPlus " +
        "_states _stateTurns _stateSteps _buffs _buffTurns _actions _speed _result _actionState " +
        "_lastTargetIndex _animations _damagePopup _effectType _motionType _weaponImageId " +
        "_motionRefresh _selected _tpbState _tpbChargeTime _tpbCastTime _tpbIdleTime " +
        "_tpbTurnCount _tpbTurnEnd hp mp level exp params").split(" "));
    var systemCore = new Set(("_saveEnabled _menuEnabled _encounterEnabled _formationEnabled " +
        "_battleCount _winCount _escapeCount _saveCount _versionId _framesOnSave _bgmOnSave " +
        "_bgsOnSave _windowTone _battleBgm _victoryMe _defeatMe _savedBgm _walkingBgm _savefileId " +
        "_mainFontFilename _numberFontFilename _windowPadding _windowOpacity").split(" "));
    var partyCore = new Set("_gold _steps _lastItem _menuActorId _targetActorId _actors _items _weapons _armors _inBattle".split(" "));
    var playerCore = new Set(("_x _y _realX _realY _moveSpeed _moveFrequency _opacity _blendMode _direction " +
        "_pattern _priorityType _tileId _characterIndex _bushDepth _animationId _balloonId _animationCount " +
        "_stopCount _jumpCount _jumpPeak _moveRoute _moveRouteIndex _originalMoveRoute _originalMoveRouteIndex " +
        "_waitCount _newMapId _newX _newY _newDirection _fadeType _followers _encounterCount").split(" "));
    var reserved = new Set(["__proto__", "prototype", "constructor", "@", "length"]);

    function pluginNumber(n) {
        return typeof n === "number" && isFinite(n) && Math.abs(n) <= 9007199254740991;
    }

    function pluginValues(actors) {
        var values = Object.create(null), fields = Object.create(null);
        var queue = [], seen = new WeakSet(), visits = 0, count = 0;
        function root(resolve, name, skip, sp) {
            var object = resolve();
            if (object) queue.push({ object: object, resolve: resolve, name: "Plugin: " + name, skip: skip, sp: sp, depth: 0 });
        }
        root(function () { return window.$gameParty; }, "Party", partyCore);
        root(function () { return window.$gameSystem; }, "System", systemCore);
        root(function () { return window.$gamePlayer; }, "Player", playerCore);
        $gameActors._data.forEach(function (a, id) {
            if (a && id) root(function () { return $gameActors._data[id]; }, "Actor[" + id + "]", actorCore, actors[id].sp !== undefined);
        });
        // Structured variables are only displayed as objects in Variables.
        root(function () { return $gameVariables._data; }, "Variables", null);
        for (var i = 0; i < queue.length && visits < 16000 && count < 4096; i++) {
            var node = queue[i], obj = node.object;
            if (seen.has(obj)) continue;
            seen.add(obj);
            try {
                for (var key in obj) {
                    if (!Object.prototype.hasOwnProperty.call(obj, key)) continue;
                    if (++visits > 16000 || count >= 4096) break;
                    if (reserved.has(key) || key.length > 80 || (node.skip && node.skip.has(key))) continue;
                    if (node.skip === actorCore && key === "skillPoint" && typeof obj.changeSkillPoint === "function") continue;
                    if (node.sp && /^_?skillPoints$/.test(key)) continue;
                    if (node.skip === systemCore && key === "_hbmSkillTree" && window.HBMSkillTree) continue;
                    var desc = Object.getOwnPropertyDescriptor(obj, key);
                    if (!desc || !desc.enumerable || !("value" in desc)) continue;
                    var value = desc.value;
                    var part = /^(0|[1-9]\d*)$/.test(key) ? "[" + key + "]" :
                        /^[a-zA-Z_$][\w$]*$/.test(key) ? "." + key : "[" + JSON.stringify(key) + "]";
                    var name = node.name + part;
                    if (name.length > 240) continue;
                    if (pluginNumber(value) && desc.writable && obj !== $gameVariables._data) {
                        values[name] = value;
                        fields[name] = { parent: node, key: key };
                        count++;
                    } else if (value && typeof value === "object" && node.depth < 6 && queue.length < 4096) {
                        var proto = Object.getPrototypeOf(value);
                        if (proto === Object.prototype || proto === null || Array.isArray(value)) {
                            queue.push({ object: value, name: name, depth: node.depth + 1, parent: node, key: key });
                        }
                    }
                }
            } catch (_) { /* A plugin proxy can refuse enumeration. */ }
        }
        pluginFields = fields;
        return { values: values, limited: visits >= 16000 || count >= 4096 || queue.length >= 4096 };
    }

    // Resolve only paths from the last snapshot. A save load, replaced object,
    // accessor or type change invalidates the old reference until rediscovery.
    function pluginValue(c, write) {
        var field = typeof c.key === "string" && pluginFields[c.key];
        if (!field) return;
        var node = field.parent;
        while (node.parent) {
            var link = Object.getOwnPropertyDescriptor(node.parent.object, node.key);
            if (!link || link.value !== node.object) return;
            node = node.parent;
        }
        if (node.resolve() !== node.object) return;
        var obj = field.parent.object;
        var desc = Object.getOwnPropertyDescriptor(obj, field.key);
        if (!desc || !desc.enumerable || !desc.writable || !pluginNumber(desc.value)) return;
        if (write) {
            if (!pluginNumber(c.value)) throw Error("Invalid plugin number");
            obj[field.key] = c.value;
        }
        return desc.value;
    }

    function snapshot() {
        var actors = {}, items = {};
        $gameActors._data.forEach(function (a, id) {
            if (!a || !id) return;
            var stats = [];
            for (var i = 0; i < 8; i++) stats.push(a.param(i));
            actors[id] = {
                name: a.name(), level: a.level, hp: a.hp, mp: a.mp,
                exp: a.currentExp(), sp: skillPoints(id), stats: stats
            };
        });
        $dataItems.forEach(function (item, id) {
            if (id && item) items[id] = { name: item.name, value: $gameParty._items[id] || 0 };
        });
        var plugins = pluginValues(actors);
        return {
            speed: speed, gold: $gameParty._gold, actors: actors, items: items,
            store: plugins.values, plugin_limit: plugins.limited,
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
        if (c.type === "store") {
            if (pluginValue(c, true) === undefined) throw Error("Plugin value unavailable");
            return;
        }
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
                case "sp": setSkillPoints(id, value); break;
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
        if (c.type === "store") return pluginValue(c, false);
        var a = $gameActors._data[c.id];
        switch (c.type) {
        case "gold": return $gameParty._gold;
        case "item": return $gameParty._items[c.id] || 0;
        case "switch": return !!$gameSwitches._data[c.id];
        case "variable": return $gameVariables._data[c.id];
        case "stat": return a && a.param(c.index);
        case "actor":
            if (c.field === "sp") return a && skillPoints(c.id);
            return a && (c.field === "exp" ? a.currentExp() : a[c.field]);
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
                var now = read(lock.edit);
                if (now === lock.held || (lock.edit.type === "store" && now === undefined)) return;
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
                var key = c.type === "store" ? "store:" + c.key : [c.type, c.id, c.field, c.index].join(":");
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
