import assert from "node:assert/strict";
import test from "node:test";
import { empty } from "./helpers";
import { formatBytes } from "../src/lib/format";
import { reducer } from "../src/lib/store";

test("no size limit unless chosen; the mail preset keeps what its name promises", () => {
  const s = empty();
  assert.equal(s.settings.maxMb, null);
  const mail = reducer(s, { type: "quickPreset", preset: "email" });
  assert.equal(mail.settings.maxMb, 5);
  assert.equal(reducer(mail, { type: "quickPreset", preset: "archive" }).settings.maxMb, null);
});

test("shown sizes count like the limit does", () => {
  assert.equal(formatBytes(10_000_000), "10.0 MB");
  assert.equal(formatBytes(999), "999 B");
});
