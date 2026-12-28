import assert from "node:assert/strict";
import test from "node:test";
import type { CompareRow } from "../src/lib/api";
import { comparisonPath, comparisonSheets } from "../src/lib/compare";

const row = (patch: Partial<CompareRow>): CompareRow => ({ kind: "same", a: 0, b: 0, changes: [], resized: false, shifted: false, ...patch });
const at = (x: number) => ({ x, y: 0, w: 0.1, h: 0.1 });

test("a saved comparison has the marks of both sides and says what changed", () => {
  const changes: CompareRow["changes"] = [
    { kind: "text", before: "old", after: "new", a: [at(0.1), at(0.2)], b: [at(0.3)] },
    { kind: "visual", before: "", after: "", a: [], b: [at(0.4)] },
  ];
  const sheets = comparisonSheets([row({ kind: "changed", changes }), row({ kind: "moved", a: 3, b: 1, changes: changes.slice(0, 1) }), row({ kind: "added", a: null, b: 4 }), row({ shifted: true }), row({})]);
  assert.deepEqual(sheets[0].marksA, [{ rect: at(0.1), visual: false }, { rect: at(0.2), visual: false }]);
  assert.deepEqual(sheets[0].marksB, [{ rect: at(0.3), visual: false }, { rect: at(0.4), visual: true }]);
  assert.deepEqual(
    sheets.map((s) => s.note),
    ["2 differences", "Page 4 is now page 2 · 1 difference", "Page 5 is new", "Same text, but some of it sits elsewhere on the page", "No differences on this page"],
  );
});

test("a saved comparison is named after the second file", () => {
  assert.equal(comparisonPath("/a.b/Contract v2.pdf"), "/a.b/Contract v2-comparison.pdf");
  assert.equal(comparisonPath("C:\\x.y\\plan"), "C:\\x.y\\plan-comparison.pdf");
});
