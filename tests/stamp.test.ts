import assert from "node:assert/strict";
import test from "node:test";
import "./helpers";
import { defaultStamp, savedStamp, stampJob, stampPlace, stampShows, stampedPages } from "../src/lib/stamp";

const stamp = defaultStamp("ENTWURF");

test("a stamp goes on the pages it is meant for", () => {
  assert.deepEqual(stampedPages(stamp, 3), [0, 1, 2]);
  assert.deepEqual(stampedPages({ ...stamp, pages: "2-, 9" }, 3), [1, 2], "pages that are gone are left out");
  assert.equal(stampJob(stamp, [0, 1])!.pages, null);
  // Only pages 2, 4 and 5 of the workspace are exported.
  assert.deepEqual(stampJob({ ...stamp, pages: "1-2, 5" }, [1, 3, 4])!.pages, [0, 2]);
  assert.equal(stampJob({ ...stamp, text: "  " }, [0]), null);
  assert.equal(stampJob({ ...stamp, kind: "image" }, [0]), null);
  assert.equal(stampJob(null, [0]), null);
  assert.equal(stampShows({ ...stamp, kind: "image", image: { url: "data:image/png;base64,AA", w: 2, h: 1 } }), true);
});

test("the preview places it inside the page", () => {
  const page = { w: 600, h: 800 };
  const corner = stampPlace(page, 2, "bottomRight", 50);
  assert.deepEqual([corner.w, corner.h, corner.x, corner.y, Math.abs(corner.turn)], [264, 132, 432, 698, 0]);
  const diagonal = stampPlace(page, 4, "diagonal", 100);
  assert.ok(diagonal.turn < -50 && diagonal.turn > -60);
  assert.deepEqual([diagonal.x, diagonal.y], [300, 400]);
});

test("only sound stamps come back from a project", () => {
  assert.deepEqual(savedStamp(stamp), stamp);
  for (const bad of [null, {}, { ...stamp, size: 900 }, { ...stamp, position: "up" }, { ...stamp, image: { url: "https://x" } }]) assert.equal(savedStamp(bad), null);
});
