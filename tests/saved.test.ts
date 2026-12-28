import assert from "node:assert/strict";
import test from "node:test";
import "./helpers";
import { savedWhenDone, storeWhenDone } from "../src/lib/finish";
import { savedLanguage, saveLanguage } from "../src/lib/i18n";
import { savedChoices, takeOver } from "../src/lib/saved";
import { initialState, reducer, storeSignatures } from "../src/lib/store";

test("choices go into a file and come back from it, signatures do not", () => {
  reducer(initialState(), { type: "setMode", mode: "advanced" });
  saveLanguage("de");
  storeWhenDone({ sound: true, openFolder: false, sleep: false });
  storeSignatures({ images: { a: { url: "data:image/png;base64,AAAA", w: 2, h: 1 } }, signatures: [{ imageId: "a", saved: true }] });
  const file = JSON.parse(JSON.stringify(savedChoices()));
  assert.equal(file.mode, "advanced");
  assert.equal(file.pictures, null);
  assert.doesNotMatch(JSON.stringify(file), /data:image/);

  takeOver({ mode: "simple", language: null, whenDone: null });
  assert.equal(initialState().mode, "simple");
  assert.equal(savedLanguage(), "auto");
  assert.equal(savedWhenDone().sound, false);
  assert.equal(initialState().signatures.length, 1, "signatures stay");

  takeOver(file);
  assert.equal(initialState().mode, "advanced");
  assert.equal(savedLanguage(), "de");
  assert.equal(savedWhenDone().sound, true);
});

test("odd values in the file change nothing", () => {
  takeOver({ mode: "advanced", ocrLanguage: "latin" });
  takeOver({ mode: 5, ocrLanguage: {}, whenDone: "x", other: "y" });
  assert.equal(initialState().mode, "advanced");
  assert.equal(initialState().settings.ocrLanguage, "latin");
  assert.equal(localStorage.getItem("other"), null);
});
