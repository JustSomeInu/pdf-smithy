import assert from "node:assert/strict";
import test from "node:test";
import { source } from "./helpers";
import { maySleep, onFinish, savedWhenDone, storeWhenDone } from "../src/lib/finish";
import { initialState, reducer, reportContext } from "../src/lib/store";

const all = { sound: true, openFolder: true, sleep: true };

test("everything is off until chosen, and unreadable settings are off too", () => {
  assert.deepEqual(savedWhenDone(), { sound: false, openFolder: false, sleep: false });
  localStorage.setItem("pdf-anvil.whenDone", '{"sleep":"yes"}');
  assert.equal(savedWhenDone().sleep, false);
  storeWhenDone(all);
  assert.deepEqual(savedWhenDone(), all);
});

test("the computer sleeps only after a success, and not when new work has started", () => {
  assert.deepEqual(onFinish(all, "done"), all);
  assert.deepEqual(onFinish(all, "failed"), { sound: true, openFolder: false, sleep: false });
  assert.deepEqual(onFinish(all, "cancelled"), { sound: false, openFolder: false, sleep: false });
  assert.equal(onFinish({ ...all, sleep: false }, "done").sleep, false);
  assert.equal(maySleep({ atEnd: 3, now: 3, busy: false }), true);
  assert.equal(maySleep({ atEnd: 3, now: 4, busy: false }), false);
  assert.equal(maySleep({ atEnd: 3, now: 3, busy: true }), false);
});

test("the report's facts name no file, text or password", () => {
  let s = reducer(initialState(), { type: "addSources", sources: [source("Jane Doe", 2)] });
  s = reducer(s, { type: "addPlaced", id: s.pages[0].id, item: { id: "x", kind: "text", text: "secret words", sizePt: 11, color: "black", x: 0, y: 0, w: 1, h: 1, turn: 0 } });
  s = reducer(s, { type: "settings", patch: { password: { user: "hunter2", owner: "", allowPrint: true, allowCopy: true } } });
  const text = JSON.stringify(reportContext(s));
  assert.match(text, /"Pages":"2"/);
  assert.match(text, /"Password set":"yes"/);
  assert.doesNotMatch(text, /Jane|secret|hunter2/);
});
