#!/usr/bin/env node
// Minimal MV/MZ API fixture. Run by the Rust end-to-end test in a temp game.
const fs = require("node:fs");
const vm = require("node:vm");
const root = fs.existsSync("www") ? "www/js/" : "js/";
global.window = global;
global.SceneManager = {
    updateMain() {}, updateInputData() {}, changeScene() {}, updateScene() {}, renderScene() {}
};
let frames = [];
global.requestAnimationFrame = callback => frames.push(callback);
global.$gameParty = {
    _gold: 100, _items: {},
    gainGold(delta) { this._gold += delta; },
    gainItem(item, delta) { this._items[item.id] = (this._items[item.id] || 0) + delta; }
};
global.$dataItems = [null, { id: 1, name: "Potion" }];
global.$dataSystem = { switches: ["", "Quest"], variables: ["", "Score"] };
function store() { return { _data: [], setValue(id, v) { this._data[id] = v; } }; }
global.$gameSwitches = store();
global.$gameSwitches._data = [null, null];
global.$gameVariables = store();
global.$gameActors = { _data: [null, {
    name: () => "Hero", hp: 100, mp: 10, level: 1, exp: 0,
    params: [100, 50, 20, 20, 20, 20, 20, 20],
    currentExp() { return this.exp; },
    param(i) { return this.params[i]; },
    paramRate() { return 1; }, paramBuffRate() { return 1; },
    paramMax() { return 9999; }, paramMin() { return 0; },
    addParam(i, delta) { this.params[i] += delta; },
    changeExp(n) { this.exp = n; }, changeLevel(n) { this.level = n; },
    setHp(n) { this.hp = n; }, setMp(n) { this.mp = n; }
}] };
const plugin = fs.existsSync("skill-plugin") ? fs.readFileSync("skill-plugin", "utf8") : "none";
const actor = $gameActors._data[1];
let spend;
if (plugin === "custom") {
    actor._talents = { points: 4, rank: 4, invalid: Infinity };
    actor._talents.loop = actor._talents;
    actor._paramPlus = [4];
    Object.defineProperty(actor._talents, "derived", {
        enumerable: true, get() { process.exit(9); }
    });
    actor._talents.rules = Object.freeze({ cost: 4 });
    global.$gameSystem = { _reputation: { "town.1": -3.5 }, _versionId: 4 };
    global.$gamePlayer = { _stamina: 35, _moveSpeed: 4 };
    $gameParty._tokens = [17, 18];
    $dataSystem.variables[2] = "Quest";
    $gameVariables.setValue(2, { progress: 13 });
    spend = () => { actor._talents = { points: 2, rank: 4 }; };
} else if (plugin === "hbm") {
    const actors = { 1: { sp: 4 } };
    global.$gameSystem = { _hbmSkillTree: { actors } };
    global.HBMSkillTree = {
        gainSp(id, delta) { return actors[id].sp = Math.min(99, actors[id].sp + delta); }
    };
    spend = () => HBMSkillTree.gainSp(1, -2);
} else if (plugin === "skilltree") {
    vm.runInThisContext(`let $skillTreeData = {
        _actorSp: {1: 4},
        gainSp(id, delta) { this._actorSp[id] += delta; }
    }`);
    actor.gainSp = vm.runInThisContext(`(delta) => {
        $skillTreeData.gainSp(1, delta);
        $skillTreeData._actorSp[1] = Math.min(99, $skillTreeData._actorSp[1]);
    }`);
    spend = () => actor.gainSp(-2);
} else if (plugin === "party") {
    global.PluginManager = { parameters: () => ({ SkillPointType: "party" }) };
    actor.skillPoint = 4; // stale individual balance after a plugin configuration change
    actor.currentSkillPoint = () => $gameVariables._data[2];
    actor.changeSkillPoint = delta => $gameVariables._data[2] += delta;
    $dataSystem.variables[2] = "Shared SP";
    $gameVariables.setValue(2, 4);
    spend = () => actor.changeSkillPoint(-2);
} else if (plugin === "nrp") {
    actor.skillPoint = 4;
    actor.currentSkillPoint = function () { return this.skillPoint; };
    actor.changeSkillPoint = function (delta) { this.skillPoint = Math.min(99, this.skillPoint + delta); };
    spend = () => actor.changeSkillPoint(-2);
} else if (plugin === "actor") {
    actor._skillPoints = 4;
    actor.gainSkillPoints = function (delta) { this._skillPoints = Math.min(99, this._skillPoints + delta); };
    spend = () => actor.gainSkillPoints(-2);
}
if (spend) {
    const purchase = setInterval(() => {
        if (!fs.existsSync("learn")) return;
        clearInterval(purchase);
        spend();
    }, 16).unref();
}
if (fs.existsSync("www/index.html")) {
    const page = fs.readFileSync("www/index.html", "utf8");
    if (!page.includes('<script src="RpgmCheatsBridge.js"></script>')) throw Error("missing bridge");
    vm.runInThisContext(fs.readFileSync("www/RpgmCheatsBridge.js", "utf8"));
} else {
    vm.runInThisContext(fs.readFileSync(root + "plugins.js", "utf8"));
    for (const plugin of $plugins) {
        if (plugin.status) vm.runInThisContext(fs.readFileSync(root + "plugins/" + plugin.name + ".js", "utf8"));
    }
}
// The game drains gold and HP every frame. A lock must undo it each time.
let held = 0;
setInterval(() => {
    for (const callback of frames.splice(0)) callback();
    if (!fs.existsSync("drain")) return;
    const hero = $gameActors._data[1];
    const locked = plugin !== "custom" || (hero._talents.points === 31 && $gameParty._tokens[1] === 32);
    held = $gameParty._gold === 640 && hero.hp === 64 && locked ? held + 1 : 0;
    if (held === 20) fs.writeFileSync("held", "");
    $gameParty._gold -= 7;
    hero.hp -= 1;
    if (plugin === "custom") {
        hero._talents.points--;
        $gameParty._tokens[1]--;
    }
}, 16).unref();
setInterval(() => { if (fs.existsSync("quit")) process.exit(0); }, 20).unref();
setTimeout(() => process.exit(1), 15000).unref();
