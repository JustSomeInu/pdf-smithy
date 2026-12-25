// Texts in the user's language. The English text is the key; `de.ts` holds the German ones.
// Texts kept in constants are marked with `msg` and translated where they are shown.
import { de } from "./de";

export type Language = "auto" | "en" | "de";

const KEY = "pdf-anvil.language";
let current: "en" | "de" = "en";

declare global {
  interface Window {
    /** The language chosen in Smithy Hub for all apps, or "". Set by the backend. */
    SMITHY_LANGUAGE?: string;
  }
}

/** German systems get German, all others English. */
export function resolveLanguage(choice: Language, system: string): "en" | "de" {
  if (choice !== "auto") return choice;
  return /^de\b/i.test(system) ? "de" : "en";
}

export function savedLanguage(): Language {
  const v = typeof localStorage !== "undefined" ? localStorage.getItem(KEY) : null;
  return v === "en" || v === "de" ? v : "auto";
}

export function applyLanguage(choice: Language, system = window.SMITHY_LANGUAGE || navigator.language): void {
  current = resolveLanguage(choice, system);
  document.documentElement.lang = current;
}

export function saveLanguage(choice: Language): void {
  if (choice === "auto") localStorage.removeItem(KEY);
  else localStorage.setItem(KEY, choice);
}

export const language = () => current;
export const setLanguageForTest = (l: "en" | "de") => void (current = l);

type Params = Record<string, string | number>;

export function t(text: string, params?: Params): string {
  const found = (current === "de" && de[text]) || text;
  return params ? found.replace(/\{(\w+)\}/g, (all, name) => (name in params ? String(params[name]) : all)) : found;
}

/** Picks the text for one or for several; `{n}` is the number. */
export const tn = (n: number, one: string, many: string, params?: Params) => t(n === 1 ? one : many, { n, ...params });

/** Marks a text that is translated later, with `t`. */
export const msg = <T extends string>(text: T): T => text;
