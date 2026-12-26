import assert from "node:assert/strict";
import test from "node:test";
import { empty, source } from "./helpers";
import { isOpenable } from "../src/lib/format";
import { movablePictures, reducer } from "../src/lib/store";

const photo = (id: string) => source(id, 1, { picture: true, name: `${id}.jpg` });

test("PDFs, photos, Word, Excel and PowerPoint files can be added, other files cannot", () => {
  assert.deepEqual(["a.pdf", "B.JPG", "c.jpeg", "d.PNG", "e.docx", "F.PPTX", "g.xlsx", "h.zip", "pdf"].filter(isOpenable), ["a.pdf", "B.JPG", "c.jpeg", "d.PNG", "e.docx", "F.PPTX", "g.xlsx", "pdf"]);
});

test("photos get no heading among the bookmarks", () => {
  const one = source("text", 2, { bookmarks: [{ level: 0, title: "Start", page: 0, y: null, open: true }] });
  const s = reducer(empty(), { type: "addSources", sources: [photo("a"), one, photo("b")] });
  assert.equal(s.pages.length, 4);
  assert.deepEqual(s.bookmarks.map((b) => [b.title, b.level]), [["Start", 0]]);
  const two = reducer(s, { type: "addSources", sources: [source("more")] });
  assert.deepEqual(two.bookmarks.map((b) => [b.file ?? b.title, b.level]), [["text", 0], ["Start", 1], ["more", 0]]);
});

test("photos with boxes on them never move below the boxes", () => {
  let s = reducer(empty(), { type: "addSources", sources: [photo("a"), photo("b"), source("text")] });
  assert.deepEqual(movablePictures(s), ["a", "b"]);
  s = reducer(s, { type: "addRedaction", id: s.pages[0].id, rect: { x: 0, y: 0, w: 0.5, h: 0.5 }, style: "black" });
  assert.deepEqual(movablePictures(s), ["b"]);
  s = reducer(s, { type: "undo" });
  assert.deepEqual(movablePictures(s), ["b"], "redo would bring the box back");
});
