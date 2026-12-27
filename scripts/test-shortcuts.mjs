// Exercise the exact script embedded in the desktop, with no WebView,
// system hotkeys or real keystrokes. Run with node --test scripts/test-shortcuts.mjs.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

const source = await readFile(new URL("../crates/desktop/src/shortcuts.js", import.meta.url), "utf8");
const AsyncFunction = Object.getPrototypeOf(async () => {}).constructor;
const listen = new AsyncFunction("window", "dioxus", source);

test("Ctrl+N is scoped to the window and captures keys before page focus", async () => {
    const messages = [];
    const target = new EventTarget();
    let dispose;
    const closed = new Promise(resolve => { dispose = resolve; });
    const listening = listen(target, {
        send: command => messages.push(command),
        recv: () => closed,
    });
    const press = options => {
        const event = Object.assign(new Event("keydown", { cancelable: true }), {
            key: "n", code: "KeyN", ctrlKey: true, ...options,
        });
        target.dispatchEvent(event);
        return event.defaultPrevented;
    };

    for (const options of [{}, {key: "N", code: ""}, {key: "т"}]) {
        assert.equal(press(options), true);
        assert.deepEqual(messages.splice(0), ["new"]);
    }
    assert.equal(press({repeat: true}), true);
    for (const options of [
        {ctrlKey: false}, {ctrlKey: false, metaKey: true}, {altKey: true},
        {shiftKey: true}, {metaKey: true}, {isComposing: true}, {code: "KeyM", key: "m"},
    ]) {
        assert.equal(press(options), false);
    }
    assert.deepEqual(messages, []);
    const escape = {code: "Escape", key: "Escape", ctrlKey: false};
    press(escape);
    press({...escape, repeat: true});
    assert.deepEqual(messages.splice(0), ["escape"]);

    dispose();
    await listening;
    assert.equal(press({}), false);
    assert.deepEqual(messages, []);
});
