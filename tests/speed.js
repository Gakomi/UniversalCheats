// node tests/speed.js — exercise the embedded script without NW.js.
const assert = require("node:assert/strict");
const vm = require("node:vm");
const bridge = require("node:fs").readFileSync("src/bridges/RpgmCheatsBridge.js", "utf8");
for (const mz of [false, true]) {
    let socket, ticks = 0, renders = 0, input = 0, changes = 0;
    const scene = {
        updateInputData() { input++; },
        changeScene() { changes++; },
        updateScene() { ticks++; },
        renderScene() { renders++; },
        updateMain() {
            this.updateInputData();
            this.changeScene();
            this.updateScene();
            if (!mz) this.renderScene();
        }
    };
    if (mz) scene.determineRepeatNumber = () => 1;
    const original = scene.updateMain;
    vm.runInNewContext(bridge, {
        SceneManager: scene, window: {}, clearInterval,
        WebSocket: class { constructor() { socket = this; } }
    });
    for (const speed of [0.25, 1.5, 1, 3, 10]) {
        ticks = renders = input = changes = 0;
        socket.onmessage({data: JSON.stringify({cmd:"set_speed", speed})});
        for (let frame = 0; frame < 20; frame++) {
            scene.updateMain();
            if (mz) scene.renderScene();
        }
        assert.equal(ticks, speed * 20);
        assert.equal(input, ticks);
        assert.equal(changes, ticks);
        assert.equal(renders, 20);
    }
    socket.onclose();
    assert.equal(scene.updateMain, original);
}
