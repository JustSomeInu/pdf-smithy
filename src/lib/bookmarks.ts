// Bookmarks of the output: a flat list in reading order, nested by level. An entry belongs to
// the closest one before it with a lower level.
import type { Bookmark, SourceInfo } from "./api";
import type { WorkPage } from "./store";
import { t } from "./i18n";

export interface WorkBookmark {
  id: string;
  level: number;
  title: string;
  /** Page it opens; null for a heading that only groups others, and for file headings. */
  pageId: string | null;
  y: number | null;
  open: boolean;
  /** Set on the heading of a merged file: it opens the first page left of that source. */
  file?: string;
  /** Whether the user has named a file heading. Otherwise it is titled by the file. */
  named?: boolean;
  /** The bookmark of an opened file it was taken from. */
  from?: { file: string; index: number };
}

/** Index after the last entry nested below the one at `i`. */
export function blockEnd(list: WorkBookmark[], i: number): number {
  let end = i + 1;
  while (end < list.length && list[end].level > list[i].level) end++;
  return end;
}

/** Entry above the one at `i` with the same parent, or -1. */
export function siblingBefore(list: WorkBookmark[], i: number): number {
  for (let k = i - 1; k >= 0 && list[k].level >= list[i].level; k--) if (list[k].level === list[i].level) return k;
  return -1;
}

/** Drops entries; what was below them moves up, and headings left without anything below go too. */
export function prune(list: WorkBookmark[], keep: (b: WorkBookmark) => boolean): WorkBookmark[] {
  const out: WorkBookmark[] = [];
  let above: { from: number; to: number }[] = [];
  for (const b of list) {
    above = above.filter((a) => a.from < b.level);
    if (!keep(b)) continue;
    const level = above.length ? above[above.length - 1].to + 1 : 0;
    above.push({ from: b.level, to: level });
    out.push(level === b.level ? b : { ...b, level });
  }
  for (let i = out.length - 1; i >= 0; i--) {
    if (!out[i].pageId && !out[i].file && (out[i + 1]?.level ?? 0) <= out[i].level) out.splice(i, 1);
  }
  return out;
}

/** The page each entry opens. */
export function targets(list: WorkBookmark[], pages: WorkPage[]): Map<string, string> {
  const first = new Map<string, string>();
  for (const p of pages) if (!first.has(p.sourceId)) first.set(p.sourceId, p.id);
  const present = new Set(pages.map((p) => p.id));
  const out = new Map<string, string>();
  for (const b of list) {
    const id = b.file ? first.get(b.file) : b.pageId;
    if (id && present.has(id)) out.set(b.id, id);
  }
  return out;
}

/** The entries whose page is in `pages`, a part of `all`. A copy of a page stands in for it. */
export function forPages(all: WorkPage[], bookmarks: WorkBookmark[], pages: WorkPage[]): WorkBookmark[] {
  const key = (p: WorkPage) => `${p.sourceId}:${p.pageIndex}`;
  const present = new Set(pages.map((p) => p.id));
  const copies = new Map([...pages].reverse().map((p) => [key(p), p.id]));
  const gone = new Map(all.filter((p) => !present.has(p.id)).map((p) => [p.id, copies.get(key(p))]));
  const list = bookmarks.map((b) => {
    const pageId = b.pageId && gone.get(b.pageId);
    return pageId ? { ...b, pageId } : b;
  });
  const to = targets(list, pages);
  return prune(list, (b) => to.has(b.id) || (!b.file && !b.pageId));
}

/** Titles as exported. File names are left out of files whose metadata is stripped. */
export function titles(list: WorkBookmark[], sources: Record<string, SourceInfo>, stripMetadata: boolean): Map<string, string> {
  let part = 0;
  return new Map(
    list.map((b) => {
      if (b.file) part++;
      const auto = b.file && !b.named;
      return [b.id, !auto ? b.title : stripMetadata ? t("Part {n}", { n: part }) : (sources[b.file!]?.name ?? "").replace(/\.pdf$/i, "")];
    }),
  );
}

/** Bookmarks for an export of `pages`, a part of `all`, pointing at places in that list. */
export function exported(all: WorkPage[], list: WorkBookmark[], pages: WorkPage[], sources: Record<string, SourceInfo>, stripMetadata: boolean): Bookmark[] {
  // Headings that tell files apart say nothing when all pages are from one.
  const single = new Set(pages.map((p) => p.sourceId)).size < 2;
  const kept = prune(forPages(all, list, pages), (b) => !(single && b.file && !b.named));
  const to = targets(kept, pages);
  const text = titles(kept, sources, stripMetadata);
  const index = new Map(pages.map((p, i) => [p.id, i]));
  return kept.map((b) => ({ level: b.level, title: text.get(b.id)!, page: index.get(to.get(b.id) ?? "") ?? null, y: b.y, open: b.open }));
}

/** Takes in the bookmarks of added files. With more than one file, each gets a heading. */
export function addFiles(list: WorkBookmark[], before: WorkPage[], added: { source: SourceInfo; pages: WorkPage[] }[], newId: () => string, pictures: Set<string> = new Set()): WorkBookmark[] {
  const heading = (file: string): WorkBookmark => ({ id: newId(), level: 0, title: "", pageId: null, y: null, open: true, file });
  const nest = (b: WorkBookmark) => ({ ...b, level: b.level + 1 });
  const earlier = [...new Set(before.map((p) => p.sourceId))].filter((id) => !pictures.has(id));
  // A photo needs no heading of its own.
  const several = earlier.length + added.filter((f) => !f.source.picture).length > 1;
  let out = list;
  if (several && earlier.length === 1 && !list.some((b) => b.file === earlier[0])) out = [heading(earlier[0]), ...list.map(nest)];
  for (const { source, pages } of added) {
    const own = source.bookmarks.map((b, index): WorkBookmark => ({ id: newId(), level: b.level, title: b.title, pageId: b.page === null ? null : (pages[b.page]?.id ?? null), y: b.y, open: b.open, from: { file: source.id, index } }));
    out = [...out, ...(several && !source.picture ? [heading(source.id), ...own.map(nest)] : own)];
  }
  return out;
}

/** Puts a new entry where its page belongs. */
export function insert(list: WorkBookmark[], pages: WorkPage[], b: Omit<WorkBookmark, "level">): WorkBookmark[] {
  const order = new Map(pages.map((p, i) => [p.id, i]));
  const to = targets(list, pages);
  const at = order.get(b.pageId ?? "") ?? 0;
  let last = -1;
  list.forEach((x, i) => {
    const page = order.get(to.get(x.id) ?? "");
    if (page !== undefined && page <= at) last = i;
  });
  const below = last >= 0 ? blockEnd(list, last) > last + 1 || !!list[last].file : false;
  const level = last < 0 ? 0 : list[last].level + (below ? 1 : 0);
  return [...list.slice(0, last + 1), { ...b, level }, ...list.slice(last + 1)];
}

/** Removes one entry and keeps what is nested below it. */
export const remove = (list: WorkBookmark[], id: string) => prune(list, (b) => b.id !== id);

/** Swaps an entry, with everything below it, with the one before or after it. */
export function move(list: WorkBookmark[], i: number, by: -1 | 1): WorkBookmark[] {
  const [a, b] = by < 0 ? [siblingBefore(list, i), i] : [i, blockEnd(list, i)];
  if (a < 0 || b >= list.length || list[b].level !== list[a].level) return list;
  const end = blockEnd(list, b);
  return [...list.slice(0, a), ...list.slice(b, end), ...list.slice(a, b), ...list.slice(end)];
}

/** Puts an entry below the one before it. */
export function nest(list: WorkBookmark[], i: number): WorkBookmark[] {
  if (siblingBefore(list, i) < 0) return list;
  const end = blockEnd(list, i);
  return list.map((b, k) => (k >= i && k < end ? { ...b, level: b.level + 1 } : b));
}

/** Takes an entry out of the one it is in, to stand right after that one. */
export function outdent(list: WorkBookmark[], i: number): WorkBookmark[] {
  if (list[i].level === 0) return list;
  let parent = i - 1;
  while (list[parent].level >= list[i].level) parent--;
  const [end, after] = [blockEnd(list, i), blockEnd(list, parent)];
  const up = list[i].level - list[parent].level;
  return [...list.slice(0, i), ...list.slice(end, after), ...list.slice(i, end).map((b) => ({ ...b, level: b.level - up })), ...list.slice(after)];
}

/** Orders the entries on every level by the page they open. */
export function sortByPage(list: WorkBookmark[], pages: WorkPage[]): WorkBookmark[] {
  const order = new Map(pages.map((p, i) => [p.id, i]));
  const to = targets(list, pages);
  const sort = (from: number, end: number): WorkBookmark[] => {
    const blocks: { page: number; items: WorkBookmark[] }[] = [];
    for (let i = from; i < end; ) {
      const next = blockEnd(list, i);
      const below = sort(i + 1, next);
      const own = order.get(to.get(list[i].id) ?? "");
      // A heading without a page goes by the first entry below it.
      const page = own ?? Math.min(...below.map((b) => order.get(to.get(b.id) ?? "") ?? Infinity));
      blocks.push({ page, items: [list[i], ...below] });
      i = next;
    }
    return blocks.sort((a, b) => (a.page === b.page ? 0 : a.page - b.page)).flatMap((b) => b.items);
  };
  const out = sort(0, list.length);
  return out.every((b, i) => b === list[i]) ? list : out;
}
