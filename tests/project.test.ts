import assert from "node:assert/strict";
import test from "node:test";
import { empty, source } from "./helpers";
import type { Placed } from "../src/lib/api";
import { fromProject, toProject, worthKeeping, type Project } from "../src/lib/project";
import { reducer, type State } from "../src/lib/store";

const marks = [{ level: 0, title: "Chapter One", page: 0, y: null, open: true }];
const box = { x: 0.1, y: 0.1, w: 0.2, h: 0.1 };

function work(): State {
  let s = reducer(empty(), { type: "addSources", sources: [source("a", 3, { bookmarks: marks }), source("b", 1)] });
  const [first, second, third] = s.pages.map((p) => p.id);
  s = reducer(s, { type: "delete", ids: [second] });
  s = reducer(s, { type: "rotate", ids: [third], delta: 90 });
  s = reducer(s, { type: "addRedaction", id: first, rect: box, style: "blur" });
  s = reducer(s, { type: "ocr", key: "a:0", result: { text: "Miller", words: [{ text: "Miller", rect: box }], language: "english" } });
  s = reducer(s, { type: "setField", sourceId: "a", key: "city", values: ["Graz"] });
  const images = { kept: { url: "data:image/png;base64,AAAA", w: 2, h: 1 }, session: { url: "data:image/png;base64,BBBB", w: 2, h: 1 } };
  s = reducer(s, { type: "signatures", images, list: [{ imageId: "kept", saved: true }, { imageId: "session", saved: false }] });
  for (const imageId of ["kept", "session"]) s = reducer(s, { type: "addPlaced", id: first, item: { id: imageId, kind: "image", imageId, turn: 0, ...box } as Placed });
  s = reducer(s, { type: "bookmarks", label: "Rename bookmark", list: s.bookmarks.map((b) => (b.file === "b" ? { ...b, title: "Annex", named: true } : b)) });
  return reducer(s, { type: "settings", patch: { dpi: 96, quality: 40, compression: "custom", password: { user: "hunter2", owner: "", allowPrint: true, allowCopy: true } } });
}

/** What project.rs makes of it, as far as it matters here. */
const onDisk = (s: State): Project => {
  const job = toProject(s);
  return JSON.parse(JSON.stringify({ ...job, savedAt: 1, files: job.files.map((f) => ({ ...f, name: "", path: "", layout: null })) }));
};

test("only real work is worth keeping", () => {
  let s = empty();
  assert.equal(worthKeeping(s), false);
  s = reducer(s, { type: "addSources", sources: [source("a", 3)] });
  assert.equal(worthKeeping(s), false, "one file just opened");
  assert.equal(worthKeeping(reducer(s, { type: "rotate", ids: [s.pages[0].id], delta: 90 })), true);
  assert.equal(worthKeeping(reducer(s, { type: "addSources", sources: [source("b")] })), true, "two files merged");
});

test("passwords, recognized text and session signatures stay out", () => {
  const text = JSON.stringify(toProject(work()));
  assert.doesNotMatch(text, /hunter2|password|Miller|BBBB/);
  assert.doesNotMatch(text, /Chapter One/, "titles from files are only referred to");
  assert.match(text, /Annex/);
  assert.deepEqual(toProject(work()).leftOut, ["signatures", "ocr"]);
});

test("a project comes back as it was", () => {
  const s = work();
  const work2 = fromProject(onDisk(s), [source("x", 3, { bookmarks: marks }), source("y", 1)]);
  const back = reducer(empty(), { type: "restore", work: work2 });
  assert.deepEqual(back.pages.map((p) => [p.sourceId, p.pageIndex, p.rotation]), [["x", 0, 0], ["x", 2, 90], ["y", 0, 0]]);
  assert.deepEqual(back.pages[0].redactions, s.pages[0].redactions);
  assert.deepEqual(back.pages[1].fields, { city: ["Graz"] });
  assert.equal(back.pages[0].placed.length, 1);
  const placed = back.pages[0].placed[0];
  assert.equal(placed.kind === "image" && back.images[placed.imageId].url, "data:image/png;base64,AAAA");
  assert.deepEqual(back.bookmarks.map((b) => [b.level, b.title, b.file ?? null]), [[0, "", "x"], [1, "Chapter One", null], [0, "Annex", "y"]]);
  assert.equal(back.bookmarks[1].pageId, back.pages[0].id);
  assert.deepEqual([back.settings.dpi, back.settings.compression, back.settings.password], [96, "custom", null]);
  assert.equal(reducer(back, { type: "undo" }).pages.length, 0);
  // Noting it again gives the same.
  assert.deepEqual(toProject(back).pages.map((p) => [p.file, p.pageIndex]), toProject(s).pages.map((p) => [p.file, p.pageIndex]));
});

test("pages and bookmarks of files that are gone are left out", () => {
  const r = fromProject(onDisk(work()), [null, source("y", 1)]);
  assert.deepEqual(r.pages.map((p) => p.sourceId), ["y"]);
  assert.deepEqual(r.bookmarks.map((b) => b.title), ["Annex"]);
});

test("odd settings in a project are ignored", () => {
  const p = onDisk(work());
  p.settings = { dpi: "300", compression: "zip", outputMode: "split", password: { user: "x" }, maxMb: -1, extra: 1, autoOcr: true };
  assert.deepEqual(fromProject(p, [source("x", 3), source("y")]).settings, { outputMode: "split", autoOcr: true });
});

test("restoring next to open work keeps that and its settings", () => {
  const open = reducer(empty(), { type: "addSources", sources: [source("mine")] });
  const s = reducer(open, { type: "restore", work: fromProject(onDisk(work()), [source("x", 3), source("y")]) });
  assert.equal(s.pages[0].sourceId, "mine");
  assert.equal(s.pages.length, 4);
  assert.equal(s.settings.dpi, open.settings.dpi);
});
