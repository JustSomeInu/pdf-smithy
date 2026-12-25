// The outline of the output file: add, rename, nest, reorder and delete bookmarks.
import { useEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowDown, ArrowUp, BookmarkPlus, Crosshair, ListIndentDecrease, ListIndentIncrease, Pencil, Trash2 } from "lucide-react";
import * as marks from "../../lib/bookmarks";
import type { WorkBookmark } from "../../lib/bookmarks";
import { useWorkspace } from "../../lib/context";
import { newId, type WorkPage } from "../../lib/store";
import { Button, IconButton, Panel, cx } from "../ui/controls";
import { msg, t } from "../../lib/i18n";

const ROW = 26;

export function BookmarksPanel({ page }: { page: WorkPage }) {
  const { state, dispatch } = useWorkspace();
  const list = state.bookmarks;
  const [selected, setSelected] = useState<string | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const initiallyOpen = useRef(list.length > 0);
  const scroller = useRef<HTMLDivElement>(null);
  const v = useVirtualizer({ count: list.length, getScrollElement: () => scroller.current, estimateSize: () => ROW, overscan: 8 });

  const to = useMemo(() => marks.targets(list, state.pages), [list, state.pages]);
  const titles = useMemo(() => marks.titles(list, state.sources, state.settings.stripMetadata), [list, state.sources, state.settings.stripMetadata]);
  const order = useMemo(() => new Map(state.pages.map((p, i) => [p.id, i])), [state.pages]);
  const at = list.findIndex((b) => b.id === selected);
  const current = at >= 0 ? list[at] : null;
  const redacting = state.pages.some((p) => p.redactions.length > 0);
  const files = list.some((b) => b.file && !b.named);

  useEffect(() => {
    if (at >= 0) v.scrollToIndex(at, { align: "auto" });
  }, [at, list.length]);

  const change = (label: string, next: WorkBookmark[]) => next !== list && dispatch({ type: "bookmarks", label, list: next });
  const patch = (label: string, id: string, p: Partial<WorkBookmark>) => change(label, list.map((b) => (b.id === id ? { ...b, ...p } : b)));

  const add = () => {
    const id = newId();
    change(msg("Add bookmark"), marks.insert(list, state.pages, { id, title: t("Page {n}", { n: (order.get(page.id) ?? 0) + 1 }), pageId: page.id, y: null, open: true }));
    setSelected(id);
    setEditing(id);
  };
  const rename = (b: WorkBookmark, title: string) => {
    setEditing(null);
    const text = title.replace(/\s+/g, " ").trim();
    if (text && text !== titles.get(b.id)) patch(msg("Rename bookmark"), b.id, b.file ? { title: text, named: true } : { title: text });
  };
  const retarget = (b: WorkBookmark) => patch(msg("Move bookmark to page"), b.id, { title: titles.get(b.id)!, pageId: page.id, y: null, file: undefined, named: undefined });
  const drop = (b: WorkBookmark) => {
    change(msg("Delete bookmark"), marks.remove(list, b.id));
    setSelected(list[at + 1]?.id ?? list[at - 1]?.id ?? null);
  };

  return (
    <Panel title={t("Bookmarks")} note={list.length ? String(list.length) : t("none")} defaultOpen={initiallyOpen.current}>
      <div className="flex gap-2">
        <Button size="sm" onClick={add} title={t("Add a bookmark to the page shown")}>
          <BookmarkPlus size={13} strokeWidth={1.5} /> {t("Add")}
        </Button>
        <Button size="sm" variant="ghost" disabled={list.length < 2} onClick={() => change(msg("Sort bookmarks"), marks.sortByPage(list, state.pages))} title={t("Order the bookmarks as their pages")}>
          {t("Sort by page")}
        </Button>
        <Button size="sm" variant="ghost" className="ml-auto" disabled={!list.length} onClick={() => change(msg("Delete all bookmarks"), [])}>
          {t("Delete all")}
        </Button>
      </div>
      {list.length > 0 && (
        <>
          <div ref={scroller} className="max-h-[260px] overflow-y-auto border border-line rounded-xs bg-bg">
            <div className="relative" role="list" aria-label={t("Bookmarks")} style={{ height: v.getTotalSize() }}>
              {v.getVirtualItems().map((item) => {
                const b = list[item.index];
                const n = order.get(to.get(b.id) ?? "");
                const on = b.id === selected;
                return (
                  <div
                    key={b.id}
                    role="listitem"
                    className={cx("absolute left-0 right-0 flex items-center border-l-2", on ? "border-accent bg-raised" : "border-transparent hover:bg-panel")}
                    style={{ top: item.start, height: ROW, paddingLeft: 6 + Math.min(b.level, 8) * 12 }}
                  >
                    {editing === b.id ? (
                      <input
                        autoFocus
                        className="field !min-h-0 !h-6 !py-0 !px-1.5 !text-[12px] !font-sans"
                        aria-label={t("Bookmark title")}
                        defaultValue={titles.get(b.id)}
                        onFocus={(e) => e.target.select()}
                        onBlur={(e) => rename(b, e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") e.currentTarget.blur();
                          if (e.key === "Escape") {
                            e.currentTarget.value = "";
                            e.currentTarget.blur();
                          }
                        }}
                      />
                    ) : (
                      <button
                        type="button"
                        aria-pressed={on}
                        className={cx("flex-1 min-w-0 h-full truncate text-left text-[12px]", b.file ? "font-semibold" : "", on ? "text-text" : "text-muted")}
                        title={titles.get(b.id)}
                        onClick={() => {
                          setSelected(b.id);
                          const id = to.get(b.id);
                          if (id) dispatch({ type: "setActive", id });
                        }}
                        onDoubleClick={() => setEditing(b.id)}
                        onKeyDown={(e) => {
                          if (e.key === "F2") setEditing(b.id);
                          else if (e.key === "Delete") drop(b);
                        }}
                      >
                        {titles.get(b.id) || t("Untitled")}
                      </button>
                    )}
                    <span className="num text-[11px] text-dim px-2 shrink-0">{n === undefined ? "" : n + 1}</span>
                  </div>
                );
              })}
            </div>
          </div>
          <div className="flex gap-1.5">
            <IconButton label={t("Rename (F2)")} disabled={!current} onClick={() => current && setEditing(current.id)}>
              <Pencil size={13} strokeWidth={1.5} />
            </IconButton>
            <IconButton label={t("Move up")} disabled={!current || marks.siblingBefore(list, at) < 0} onClick={() => change(msg("Move bookmark"), marks.move(list, at, -1))}>
              <ArrowUp size={13} strokeWidth={1.5} />
            </IconButton>
            <IconButton label={t("Move down")} disabled={!current || list[marks.blockEnd(list, at)]?.level !== current.level} onClick={() => change(msg("Move bookmark"), marks.move(list, at, 1))}>
              <ArrowDown size={13} strokeWidth={1.5} />
            </IconButton>
            <IconButton label={t("Move out one level")} disabled={!current || current.level === 0} onClick={() => change(msg("Move bookmark"), marks.outdent(list, at))}>
              <ListIndentDecrease size={13} strokeWidth={1.5} />
            </IconButton>
            <IconButton label={t("Put below the one before")} disabled={!current || marks.siblingBefore(list, at) < 0} onClick={() => change(msg("Move bookmark"), marks.nest(list, at))}>
              <ListIndentIncrease size={13} strokeWidth={1.5} />
            </IconButton>
            <IconButton label={t("Point at the page shown")} disabled={!current || to.get(current.id) === page.id} onClick={() => current && retarget(current)}>
              <Crosshair size={13} strokeWidth={1.5} />
            </IconButton>
            <IconButton label={t("Delete bookmark")} tone="err" className="ml-auto" disabled={!current} onClick={() => current && drop(current)}>
              <Trash2 size={13} strokeWidth={1.5} />
            </IconButton>
          </div>
        </>
      )}
      {files && (
        <p className="text-[11px] text-dim">
          {state.settings.stripMetadata ? t("“Remove document details” is on, so merged files are called Part 1, Part 2 … instead of by their file names. Rename them as you like.") : t("Merged files are called by their file names.")}
        </p>
      )}
      {redacting && list.length > 0 && <p className="text-[11px] text-warn">{t("Titles that repeat redacted words are exported as “Redacted”. Check the others for hints a word search cannot see.")}</p>}
    </Panel>
  );
}
