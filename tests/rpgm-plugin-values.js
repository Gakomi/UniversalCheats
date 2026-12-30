// Run with node --test tests/rpgm-plugin-values.js. No game, save or network required.
const test = require("node:test");
const assert = require("node:assert/strict");
const vm = require("node:vm");
const fs = require("node:fs");
const bridge = fs.readFileSync(require.resolve("../src/bridges/RpgmCheatsBridge.js"), "utf8");

function fixture() {
    let socket, tick, frame, state;
    const errors = [];
    const game = vm.createContext({
        WebSocket: class {
            constructor() { socket = this; this.readyState = 1; }
            send(text) {
                const message = JSON.parse(text);
                if (message.type === "error") errors.push(message.message);
                else state = message.state;
            }
        },
        setInterval(fn) { tick = fn; },
        requestAnimationFrame(fn) { frame = fn; }
    });
    const run = script => vm.runInContext(script, game);
    run(`
        window = this;
        SceneManager = {};
        $gameParty = {_gold: 9, _items: {}};
        $gameActors = {_data: []};
        $dataSystem = {variables: [], switches: []};
        $gameVariables = $gameSwitches = {_data: []};
        $dataItems = [];
        $gameSystem = {_wallet: {coins: 12}};
    `);
    run(bridge);
    socket.onopen();
    return {
        run, errors, frame: () => frame(), snapshot() { tick(); return state; },
        edit(key, value, op) {
            socket.onmessage({data: JSON.stringify({type: "store", key, value, op})});
        }
    };
}

test("stale, hidden and forged paths cannot redirect writes", () => {
    const { run, errors, edit } = fixture();
    const key = "Plugin: System._wallet.coins";
    run("old = $gameSystem; $gameSystem = {_wallet: {coins: 6}}");
    edit(key, 99);
    assert.equal(run("old._wallet.coins"), 12);
    assert.equal(run("$gameSystem._wallet.coins"), 6);
    run(`Object.defineProperty($gameSystem._wallet, 'coins', {
        get() { throw Error('getter called'); }, set(v) { throw Error('setter called'); }
    })`);
    edit(key, 99);
    edit("Plugin: Party._gold", 99);
    edit("Plugin: System.__proto__.coins", 99);
    assert.equal(run("$gameParty._gold"), 9);
    assert.equal(run("({}).coins"), undefined);
    assert.deepEqual(errors, Array(4).fill("Error: Plugin value unavailable"));
});

test("locks pause during save replacement and resume after rediscovery", () => {
    const { run, errors, edit, frame, snapshot } = fixture();
    const key = "Plugin: System._wallet.coins";
    edit(key, 20, "lock");
    run("old = $gameSystem; old._wallet.coins = 7; $gameSystem = {}");
    frame();
    assert.equal(run("old._wallet.coins"), 7);
    assert.deepEqual(snapshot().store, {});
    run("$gameSystem._wallet = {coins: 3}");
    assert.equal(snapshot().store[key], 3);
    frame();
    assert.equal(snapshot().store[key], 20);
    edit(key, 20, "unlock");
    run("$gameSystem._wallet.coins--");
    frame();
    assert.equal(snapshot().store[key], 19);
    assert.deepEqual(errors, []);
});

test("large and cyclic plugin collections have bounded results", () => {
    const { run, errors, snapshot } = fixture();
    run(`$gameSystem._wallet.loop = $gameSystem._wallet;
         $gameParty._stats = Array(50000).fill(1)`);
    const state = snapshot();
    assert.equal(Object.keys(state.store).length, 4096);
    assert.equal(state.plugin_limit, true);
    assert.equal(state.gold, 9);
    run("delete $gameParty._stats");
    assert.equal(snapshot().plugin_limit, false);
    assert.deepEqual(errors, []);
});
