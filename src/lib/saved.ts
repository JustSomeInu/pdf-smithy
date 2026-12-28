// The choices this app remembers. They live in the browser storage of the window, which no
// other program can read, so a copy in `config.json` goes with every change: Smithy Hub puts
// it into its backup of all apps, and a restored file counts from the next start on.
// Signatures are not in it on purpose.
import { invoke } from "@tauri-apps/api/core";

/** Name in the file, name in the browser storage, and whether the text there is JSON. */
const KEPT = [
  ["mode", "pdf-anvil.mode"],
  ["ocrLanguage", "pdf-anvil.ocrLanguage"],
  ["pictures", "pdf-anvil.pictures", true],
  ["whenDone", "pdf-anvil.whenDone", true],
  ["language", "pdf-anvil.language"],
  ["updateNotice", "pdf-anvil.updateNotice"],
  ["keepUnfinished", "pdf-anvil.keepUnfinished"],
] as const;

/** Set once the file was read, so that reloading the page does not bring back old choices. */
const READ_KEY = "pdf-anvil.savedRead";

declare global {
  interface Window {
    /** `config.json` as it was when the app started, or null. Set by the backend. */
    SMITHY_SAVED?: Record<string, unknown> | null;
  }
}

/** All choices, `null` where the user made none. */
export function savedChoices(): Record<string, unknown> {
  const read = (key: string, json?: boolean): unknown => {
    const text = localStorage.getItem(key);
    if (text === null || !json) return text;
    try {
      return JSON.parse(text);
    } catch {
      return null;
    }
  };
  return Object.fromEntries(KEPT.map(([name, key, json]) => [name, read(key, json)]));
}

/** Takes the choices from the file. What it does not name stays. */
export function takeOver(file: Record<string, unknown>): void {
  for (const [name, key, json] of KEPT) {
    const value = file[name];
    if (value === null) localStorage.removeItem(key);
    else if (json ? typeof value === "object" : typeof value === "string") localStorage.setItem(key, json ? JSON.stringify(value) : (value as string));
  }
}

const inApp = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

function writeFile(): void {
  if (inApp()) invoke("save_choices", { choices: savedChoices() }).catch((e) => console.warn("settings file:", e));
}

/** Before anything else reads a choice. */
export function startSaved(): void {
  if (!inApp() || sessionStorage.getItem(READ_KEY)) return;
  sessionStorage.setItem(READ_KEY, "1");
  if (window.SMITHY_SAVED) takeOver(window.SMITHY_SAVED);
  else writeFile();
}

/** Remembers a choice; `null` goes back to the usual one. */
export function keep(key: (typeof KEPT)[number][1], value: string | null): void {
  if (value === null) localStorage.removeItem(key);
  else localStorage.setItem(key, value);
  writeFile();
}
