// Interactive layer of the Fill & Sign tool: place, move, resize, edit and delete items.
import { useEffect, useLayoutEffect, useRef, useState, type PointerEvent as RPointerEvent } from "react";
import { X } from "lucide-react";
import { api, type FormField, type Placed } from "../../lib/api";
import { useWorkspace } from "../../lib/context";
import { INKS, LINE_HEIGHT, TEXT_STYLE, clampToPage, cleanText, createPlaced, loadTextFont, placedLabel, scalePlaced, setText, type Armed, type PageSize } from "../../lib/placed";
import type { WorkPage } from "../../lib/store";
import { pct } from "../marks";
import { cx } from "../ui/controls";
import { FormLayer } from "./FormLayer";
import { t } from "../../lib/i18n";

export interface FillState {
  armed: Armed | null;
  setArmed: (a: Armed | null) => void;
  selected: string | null;
  setSelected: (id: string | null) => void;
  /** Selects an item from outside the page, switching to the tool. */
  show: (id: string) => void;
  /** Item whose text should open for editing, requested from the panel. */
  edit: string | null;
  setEdit: (id: string | null) => void;
  /** Fillable fields of the page's file, null until they are read. */
  fields: FormField[] | null;
}

/** Shows `live` instead of the stored item while it is dragged, and hides the one being typed. */
export interface LiveItem {
  item: Placed;
  hidden: boolean;
}

export function FillLayer({ page, size, cssPerPt, fill, live, setLive }: { page: WorkPage; size: PageSize; cssPerPt: number; fill: FillState; live: LiveItem | null; setLive: (l: LiveItem | null) => void }) {
  const { state, dispatch, toast } = useWorkspace();
  const { armed, setArmed, selected, setSelected, edit, setEdit } = fill;
  const root = useRef<HTMLDivElement>(null);
  const drag = useRef<{ item: Placed; x: number; y: number; resize: boolean } | null>(null);
  const [editing, setEditing] = useState<{ item: Placed & { kind: "text" }; isNew: boolean } | null>(null);

  useEffect(loadTextFont, []);
  useEffect(() => () => setLive(null), [page.id]);

  const startEdit = (item: Placed | undefined, isNew = false) => {
    if (item?.kind !== "text") return;
    setSelected(item.id);
    setEditing({ item, isNew });
    setLive({ item, hidden: true });
  };

  useEffect(() => {
    if (!edit) return;
    startEdit(page.placed.find((o) => o.id === edit));
    setEdit(null);
  }, [edit]);

  const finishEdit = (value: string | null) => {
    if (!editing) return;
    const { item, isNew } = editing;
    setEditing(null);
    setLive(null);
    const text = value === null ? item.text : cleanText(value);
    if (!text.trim()) {
      if (!isNew && value !== null) dispatch({ type: "removePlaced", id: page.id, itemId: item.id });
      setSelected(null);
      return;
    }
    if (text === item.text && !isNew) return;
    const next = clampToPage(setText(item, { text }, size));
    dispatch(isNew ? { type: "addPlaced", id: page.id, item: next } : { type: "updatePlaced", id: page.id, item: next });
    api
      .unsupportedChars(text)
      .then((bad) => bad && toast("error", t("These characters cannot be printed: {bad}. Change the text before you export.", { bad })))
      .catch(() => undefined);
  };

  // Keys for the selected item. Captured first, so arrows do not turn the page meanwhile.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target;
      if (t instanceof HTMLInputElement || t instanceof HTMLTextAreaElement || t instanceof HTMLSelectElement || document.querySelector("dialog[open]")) return;
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      const item = page.placed.find((o) => o.id === selected);
      const step = e.shiftKey ? 10 : 1;
      const move = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[e.key];
      if (e.key === "Escape" && (armed || item)) {
        setArmed(null);
        setSelected(null);
      } else if (item && (e.key === "Delete" || e.key === "Backspace")) {
        dispatch({ type: "removePlaced", id: page.id, itemId: item.id });
        setSelected(null);
      } else if (item && move) {
        const next = clampToPage({ ...item, x: item.x + move[0] / size.w, y: item.y + move[1] / size.h });
        if (next.x !== item.x || next.y !== item.y) dispatch({ type: "updatePlaced", id: page.id, item: next, merge: `nudge:${page.id}:${item.id}` });
      } else return;
      e.preventDefault();
      e.stopPropagation();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  });

  const at = (e: RPointerEvent) => {
    const r = root.current!.getBoundingClientRect();
    return { x: (e.clientX - r.left) / r.width, y: (e.clientY - r.top) / r.height };
  };

  const onRootDown = (e: RPointerEvent) => {
    if (e.button !== 0 || e.target !== root.current) return;
    if (editing) return; // leaving the text field ends the edit
    if (!armed) return setSelected(null);
    const item = createPlaced(armed, at(e), size, state.settings.inkColor, state.settings.textSize, state.images);
    if (!item) return setArmed(null);
    // Ticking boxes usually means several in a row; everything else is placed once.
    if (armed.kind !== "mark") setArmed(null);
    if (armed.kind === "text") {
      e.preventDefault();
      startEdit(item, true);
      return;
    }
    dispatch({ type: "addPlaced", id: page.id, item });
    setSelected(item.id);
  };

  const startDrag = (e: RPointerEvent, item: Placed, resize: boolean) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    e.currentTarget.setPointerCapture(e.pointerId);
    drag.current = { item, ...at(e), resize };
    setSelected(item.id);
  };
  const onDrag = (e: RPointerEvent) => {
    const d = drag.current;
    if (!d) return;
    const p = at(e);
    const { item } = d;
    if (!d.resize) return setLive({ item: clampToPage({ ...item, x: item.x + p.x - d.x, y: item.y + p.y - d.y }), hidden: false });
    // Distance along the item's diagonal, in points.
    const [w, h] = [item.w * size.w, item.h * size.h];
    const [dx, dy] = [(p.x - d.x) * size.w, (p.y - d.y) * size.h];
    setLive({ item: scalePlaced(item, 1 + (dx * w + dy * h) / (w * w + h * h), size), hidden: false });
  };
  const endDrag = (commit: boolean) => {
    const d = drag.current;
    drag.current = null;
    if (!d) return;
    const next = live?.item;
    setLive(null);
    if (commit && next && next.id === d.item.id && (next.x !== d.item.x || next.y !== d.item.y || next.w !== d.item.w)) dispatch({ type: "updatePlaced", id: page.id, item: next });
  };
  const dragProps = { onPointerMove: onDrag, onPointerUp: () => endDrag(true), onPointerCancel: () => endDrag(false) };

  return (
    <div ref={root} className={cx("absolute inset-0", armed && "cursor-crosshair")} onPointerDown={onRootDown}>
      {fill.fields && <FormLayer page={page} fields={fill.fields} size={size} cssPerPt={cssPerPt} inert={!!armed} onFocus={() => setSelected(null)} />}
      {page.placed.map((stored) => {
        if (editing?.item.id === stored.id) return null;
        const o = live?.item.id === stored.id ? live.item : stored;
        const on = selected === o.id;
        return (
          <div
            key={o.id}
            role="button"
            tabIndex={0}
            aria-label={t("{name}. Arrow keys move it, Delete removes it.", { name: placedLabel(o) })}
            aria-pressed={on}
            className={cx("absolute cursor-move outline-none border touch-none", armed && "pointer-events-none", on ? "border-accent" : "border-dashed border-accent/40 hover:border-accent")}
            style={pct(o)}
            onPointerDown={(e) => startDrag(e, stored, false)}
            {...dragProps}
            onFocus={() => setSelected(o.id)}
            onDoubleClick={() => startEdit(stored)}
            onKeyDown={(e) => {
              if (e.key !== "Enter") return;
              e.preventDefault();
              startEdit(stored);
            }}
          >
            {on && (
              <>
                <button
                  type="button"
                  tabIndex={-1}
                  aria-label={t("Remove {name}", { name: placedLabel(o) })}
                  title={t("Remove (Delete)")}
                  className="absolute -right-5 -top-5 w-4 h-4 flex items-center justify-center bg-bg border border-line-strong text-muted hover:text-err hover:border-err rounded-xs"
                  onPointerDown={(e) => e.stopPropagation()}
                  onClick={() => {
                    dispatch({ type: "removePlaced", id: page.id, itemId: o.id });
                    setSelected(null);
                  }}
                >
                  <X size={11} strokeWidth={2} />
                </button>
                <span
                  aria-hidden
                  title={t("Drag to resize")}
                  className="absolute -right-[6px] -bottom-[6px] w-[11px] h-[11px] bg-accent border border-bg cursor-nwse-resize touch-none"
                  onPointerDown={(e) => startDrag(e, stored, true)}
                  {...dragProps}
                />
              </>
            )}
          </div>
        );
      })}
      {editing && <TextEditor key={editing.item.id} item={editing.item} cssPerPt={cssPerPt} onDone={finishEdit} />}
    </div>
  );
}

const CORNER: Record<number, { left: string; top: string }> = {
  0: { left: "0", top: "0" },
  90: { left: "100%", top: "0" },
  180: { left: "100%", top: "100%" },
  270: { left: "0", top: "100%" },
};

/** Text field with the metrics of the printed text. Leaving it keeps the text, Escape does not. */
function TextEditor({ item, cssPerPt, onDone }: { item: Placed & { kind: "text" }; cssPerPt: number; onDone: (text: string | null) => void }) {
  const ref = useRef<HTMLTextAreaElement>(null);
  const [text, setTextValue] = useState(item.text);
  const done = useRef(false);
  const finish = (value: string | null) => {
    if (done.current) return;
    done.current = true;
    onDone(value);
  };
  useEffect(() => {
    ref.current?.focus();
    ref.current?.select();
  }, []);
  const font = item.sizePt * cssPerPt;
  useLayoutEffect(() => {
    const el = ref.current!;
    el.style.width = "0";
    el.style.width = `${Math.max(font * 4, el.scrollWidth + font * 0.6)}px`;
  }, [text, font]);
  return (
    <div className="absolute" style={pct(item)}>
      <textarea
        ref={ref}
        aria-label={t("Text to place")}
        className="absolute block m-0 p-0 border-0 outline-1 outline-accent bg-white/85 resize-none overflow-hidden"
        style={{
          ...TEXT_STYLE,
          ...CORNER[item.turn],
          transformOrigin: "0 0",
          transform: `rotate(${item.turn}deg)`,
          fontSize: font,
          lineHeight: LINE_HEIGHT,
          height: text.split("\n").length * LINE_HEIGHT * font,
          color: INKS[item.color],
        }}
        value={text}
        rows={1}
        spellCheck={false}
        onChange={(e) => setTextValue(e.target.value)}
        onBlur={() => finish(text)}
        onPointerDown={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === "Escape" || (e.key === "Enter" && (e.ctrlKey || e.metaKey))) {
            e.preventDefault();
            e.stopPropagation();
            finish(e.key === "Escape" ? null : text);
          }
        }}
      />
    </div>
  );
}
