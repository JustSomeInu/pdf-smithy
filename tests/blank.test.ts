import assert from "node:assert/strict";
import test from "node:test";
import { empty, source } from "./helpers";
import { blankPlace, reducer } from "../src/lib/store";

const blank = source("blank", 1, { name: "", path: "", size: 0, blank: true });

test("a blank page goes after the given one, or at the end, as big as the page before it", () => {
  let s = reducer(empty(), { type: "addSources", sources: [source("a", 3)] });
  s = reducer(s, { type: "rotate", ids: [s.pages[1].id], delta: 90 });
  assert.deepEqual(blankPlace(s, s.pages[1].id), { at: 2, width: 842, height: 595 });
  assert.deepEqual(blankPlace(s, null), { at: 3, width: 595, height: 842 });
  assert.deepEqual(blankPlace(empty(), null), { at: 0, width: 595, height: 842 });
  s = reducer(s, { type: "setCrop", ids: [s.pages[0].id], crop: { top: 0.5, right: 0, bottom: 0, left: 0 } });
  assert.deepEqual(blankPlace(s, s.pages[0].id), { at: 1, width: 595, height: 421 });
});

test("inserting can be undone and redone, and leaves the bookmarks alone", () => {
  const before = reducer(empty(), { type: "addSources", sources: [source("a", 2)] });
  let s = reducer(before, { type: "insertBlank", source: blank, at: 1 });
  assert.deepEqual(s.pages.map((p) => p.sourceId), ["a", "blank", "a"]);
  assert.deepEqual([s.selected, s.activePage], [[s.pages[1].id], s.pages[1].id]);
  assert.equal(s.bookmarks, before.bookmarks);
  s = reducer(s, { type: "undo" });
  assert.deepEqual(s.pages, before.pages);
  assert.equal(reducer(s, { type: "redo" }).pages.length, 3);
});
