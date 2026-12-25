import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import test from "node:test";
import { de } from "../src/lib/de";
import { formatBytes, formatDelta } from "../src/lib/format";
import { resolveLanguage, setLanguageForTest, t, tn } from "../src/lib/i18n";
import { tm } from "../src/lib/messages";

const root = new URL("../src/", import.meta.url);
const files = readdirSync(root, { recursive: true, encoding: "utf8" }).filter((f) => /\.tsx?$/.test(f) && !/lib\/(de|i18n)\.ts$/.test(f.replaceAll("\\", "/")));
const TEXT = String.raw`"((?:[^"\\]|\\.)*)"`;

/** Every text the code marks for translation. */
function usedTexts(): Map<string, string> {
  const used = new Map<string, string>();
  for (const file of files) {
    const code = readFileSync(new URL(file, root), "utf8");
    for (const m of code.matchAll(new RegExp(String.raw`\b(?:t|msg)\(\s*${TEXT}`, "g"))) used.set(JSON.parse(`"${m[1]}"`), file);
    for (const m of code.matchAll(new RegExp(String.raw`\btn\([^"]*?,\s*${TEXT},\s*${TEXT}`, "g"))) for (const x of [m[1], m[2]]) used.set(JSON.parse(`"${x}"`), file);
    assert.doesNotMatch(code, /\bt\([^"()\n]*[^?]\?\s*"/, `${file}: a text inside a choice is not found, use a ? t("…") : t("…")`);
  }
  return used;
}

test("every text has a German one, and none is left over", () => {
  const used = usedTexts();
  assert.ok(used.size > 300, `only ${used.size} texts found`);
  assert.deepEqual([...used.keys()].filter((k) => !de[k]), []);
  assert.deepEqual(Object.keys(de).filter((k) => !used.has(k)), []);
});

test("German texts have the same placeholders", () => {
  const names = (s: string) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
  for (const [en, german] of Object.entries(de)) assert.deepEqual(names(german), names(en), en);
});

test("the language follows the system unless chosen", () => {
  assert.equal(resolveLanguage("auto", "de-AT"), "de");
  assert.equal(resolveLanguage("auto", "fr-FR"), "en");
  assert.equal(resolveLanguage("auto", "den"), "en");
  assert.equal(resolveLanguage("en", "de-DE"), "en");
  assert.equal(resolveLanguage("de", "en-US"), "de");
});

test("German texts, numbers and backend messages", () => {
  setLanguageForTest("de");
  try {
    assert.equal(tn(1, "1 page", "{n} pages"), "1 Seite");
    assert.equal(tn(3, "1 page", "{n} pages"), "3 Seiten");
    assert.equal(t("not in the dictionary {n}", { n: 2 }), "not in the dictionary 2");
    assert.equal(formatBytes(1_500_000), "1,5 MB");
    assert.equal(formatDelta(1000, 875), "-12,5%");
    assert.equal(tm("Auto-OCR skipped: OCR models are not downloaded yet"), `${de["Auto-OCR skipped: {problem}"].replace("{problem}", de["OCR models are not downloaded yet"])}`);
    assert.match(tm("Pictures were reduced to 96 DPI (quality 58) to stay under 4.8 MB"), /96 DPI.*58.*4,8 MB/);
    assert.match(tm("/a/b (1).pdf already exists"), /^\/a\/b \(1\)\.pdf /);
    assert.equal(tm("something odd"), "something odd");
  } finally {
    setLanguageForTest("en");
  }
  assert.equal(tm("There are no pages to export"), "There are no pages to export");
  assert.equal(formatBytes(1_500_000), "1.5 MB");
});

test("the messages match what the backend says", () => {
  const rust = new URL("../src-tauri/src/", import.meta.url);
  const code = readdirSync(rust, { recursive: true, encoding: "utf8" }).filter((f) => f.endsWith(".rs")).map((f) => readFileSync(new URL(f, rust), "utf8")).join("\n");
  const plain = (s: string) => s.replace(/\{[^{}\s]*\}/g, "{}");
  const said = plain(code);
  const known = [...readFileSync(new URL("lib/messages.ts", root), "utf8").matchAll(new RegExp(String.raw`msg\(${TEXT}\)`, "g"))].map((m) => m[1]);
  // Put together from parts in the backend or the frontend.
  const composed = [/^This PDF is password protected\. Open/, /^The redaction on output page/, /bookmark titles? repeats? redacted/];
  for (const text of known.filter((k) => !composed.some((c) => c.test(k)))) assert.ok(said.includes(plain(text)), text);
});
