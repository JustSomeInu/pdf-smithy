import type { SourceInfo } from "../src/lib/api";
import { defaultSettings, initialState, type State } from "../src/lib/store";

const store = new Map<string, string>();
Object.assign(globalThis, {
  localStorage: { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v), removeItem: (k: string) => void store.delete(k) },
});

export function source(id: string, pages = 1, patch: Partial<SourceInfo> = {}): SourceInfo {
  return {
    id,
    name: `${id}.pdf`,
    path: `/docs/${id}.pdf`,
    size: 1000,
    color: 0,
    pages: Array.from({ length: pages }, (_, index) => ({ index, widthPt: 595, heightPt: 842, rotation: 0, hasText: true, paper: "A4" })),
    metadata: { fields: {}, hasInfo: false, hasXmp: false, foundCount: 0, wasEncrypted: false, hasForms: false },
    bookmarks: [],
    picture: false,
    ...patch,
  };
}

export const empty = (): State => ({ ...initialState(), settings: { ...defaultSettings } });
