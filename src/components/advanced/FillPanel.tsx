// Fill & sign sidebar: what to place, its look, the signature list and the items on the page.
import { useState } from "react";
import { CalendarDays, Check, CircleDot, Pencil, PenLine, Trash2, Type, X } from "lucide-react";
import type { FormField, InkColor, MarkShape } from "../../lib/api";
import { useWorkspace } from "../../lib/context";
import { INKS, MAX_TEXT, MIN_TEXT, placedLabel, setText, type Armed } from "../../lib/placed";
import { storeSignatures, type SignatureEntry, type WorkPage } from "../../lib/store";
import { pageSize } from "../marks";
import { Button, Panel, Segmented, cx } from "../ui/controls";
import type { FillState } from "./FillLayer";
import { SignatureDialog } from "./SignatureDialog";
import { msg, t } from "../../lib/i18n";

const HINTS: Record<Armed["kind"], string> = {
  text: msg("Click on the page where the text should start."),
  date: msg("Click on the page to put today’s date there."),
  mark: msg("Click on every box you want to mark. Esc to stop."),
  image: msg("Click on the page where you want to sign."),
};

export function FillPanel({ page, fill, open }: { page: WorkPage; fill: FillState; open: boolean }) {
  const { state, dispatch, toast } = useWorkspace();
  const [dialog, setDialog] = useState(false);
  const { armed, setArmed } = fill;
  const total = state.pages.reduce((n, p) => n + p.placed.length, 0);
  const size = pageSize(state.sources[page.sourceId]?.pages[page.pageIndex], page.rotation);
  const item = page.placed.find((o) => o.id === fill.selected);
  const color = item && item.kind !== "image" ? item.color : state.settings.inkColor;
  const sizePt = item?.kind === "text" ? item.sizePt : state.settings.textSize;

  const setColor = (c: InkColor) => {
    dispatch({ type: "settings", patch: { inkColor: c } });
    if (item && item.kind !== "image" && item.color !== c) dispatch({ type: "updatePlaced", id: page.id, item: { ...item, color: c } });
  };
  const setSize = (v: number) => {
    const s = Math.min(MAX_TEXT, Math.max(MIN_TEXT, v || MIN_TEXT));
    dispatch({ type: "settings", patch: { textSize: s } });
    if (item?.kind === "text" && item.sizePt !== s) dispatch({ type: "updatePlaced", id: page.id, item: setText(item, { sizePt: s }, size), merge: `size:${page.id}:${item.id}` });
  };

  const same = (a: Armed) => armed?.kind === a.kind && (a.kind !== "mark" || (armed as { shape: MarkShape }).shape === a.shape) && (a.kind !== "image" || (armed as { imageId: string }).imageId === a.imageId);
  const arm = (a: Armed) => setArmed(same(a) ? null : a);
  const place = (a: Armed, label: string, Icon: typeof Type) => (
    <button
      type="button"
      aria-pressed={same(a)}
      onClick={() => arm(a)}
      className={cx(
        "inline-flex items-center justify-center gap-1.5 h-8 text-[11px] font-semibold border rounded-xs transition-colors",
        same(a) ? "bg-accent border-accent text-accent-ink" : "border-line-strong text-muted hover:text-text hover:border-muted",
      )}
    >
      <Icon size={13} strokeWidth={1.5} /> {label}
    </button>
  );

  const setSignatures = (list: SignatureEntry[]) => {
    try {
      storeSignatures({ images: state.images, signatures: list });
    } catch {
      toast("error", t("The signature could not be stored on this computer. It stays available until you close the app."));
      list = list.map((s) => (state.signatures.includes(s) ? s : { ...s, saved: false }));
    }
    dispatch({ type: "signatures", list });
  };

  return (
    <Panel title={t("Fill & sign")} note={t("{n} on page · {total} total", { n: page.placed.length, total })} defaultOpen={open}>
      {fill.fields && <FormSection page={page} fields={fill.fields} />}
      <div className="grid grid-cols-3 gap-1.5">
        {place({ kind: "text" }, t("Text"), Type)}
        {place({ kind: "date" }, t("Date"), CalendarDays)}
        {place({ kind: "mark", shape: "check" }, t("Check"), Check)}
        {place({ kind: "mark", shape: "cross" }, t("Cross"), X)}
        {place({ kind: "mark", shape: "dot" }, t("Dot"), CircleDot)}
      </div>
      <p className={cx("text-[11px]", armed ? "text-accent" : "text-muted")} role="status">
        {armed ? t(HINTS[armed.kind]) : t("Pick something to place. Drag it to move it, or its corner to resize it.")}
      </p>
      <div className="flex items-center gap-3">
        <span className="label">{t("Ink")}</span>
        {(Object.keys(INKS) as InkColor[]).map((c) => (
          <button
            key={c}
            type="button"
            aria-label={c === "black" ? t("black ink") : t("blue ink")}
            aria-pressed={color === c}
            onClick={() => setColor(c)}
            className={cx("w-6 h-6 rounded-xs border-2", color === c ? "border-text" : "border-line-strong")}
            style={{ background: INKS[c] }}
          />
        ))}
        <label className="flex items-center gap-2 ml-auto">
          <span className="label">{t("Text size")}</span>
          <SizeField value={sizePt} onChange={setSize} />
          <span className="num text-[11px] text-dim">pt</span>
        </label>
      </div>

      <div className="flex flex-col gap-1.5">
        <span className="label">{t("Signatures")}</span>
        {state.signatures.length > 0 && (
          <ul className="flex flex-col gap-1.5">
            {state.signatures.map((s) => {
              const on = same({ kind: "image", imageId: s.imageId });
              return (
                <li key={s.imageId} className={cx("flex items-stretch border rounded-xs", on ? "border-accent" : "border-line-strong")}>
                  <button
                    type="button"
                    aria-label={t("Place this signature")}
                    aria-pressed={on}
                    onClick={() => arm({ kind: "image", imageId: s.imageId })}
                    className="flex-1 min-w-0 h-12 p-1.5 bg-white hover:bg-[#eef6fb] flex items-center justify-center"
                  >
                    <img src={state.images[s.imageId].url} alt="" draggable={false} className="max-w-full max-h-full object-contain" />
                  </button>
                  <div className="flex flex-col justify-center gap-0.5 px-2 border-l border-line-strong w-[104px]">
                    <button
                      type="button"
                      className={cx("text-left text-[11px] hover:text-text", s.saved ? "text-ok" : "text-muted")}
                      title={s.saved ? t("Stored on this computer. Click to forget it when the app closes.") : t("Kept until you close the app. Click to store it on this computer.")}
                      onClick={() => setSignatures(state.signatures.map((x) => (x === s ? { ...x, saved: !x.saved } : x)))}
                    >
                      {s.saved ? t("Remembered") : t("Remember")}
                    </button>
                    <button type="button" className="text-left text-[11px] text-muted hover:text-err" onClick={() => (on && setArmed(null), setSignatures(state.signatures.filter((x) => x !== s)))}>
                      {t("Remove")}
                    </button>
                  </div>
                </li>
              );
            })}
          </ul>
        )}
        <Button size="sm" onClick={() => setDialog(true)}>
          <PenLine size={12} strokeWidth={1.5} /> {state.signatures.length ? t("Add another signature") : t("Add a signature")}
        </Button>
        <p className="text-[11px] text-dim">{t("This prints a picture of your signature. It is not a certificate-based digital signature.")}</p>
      </div>

      {page.placed.length > 0 && (
        <>
          <ul className="flex flex-col border border-line divide-y divide-line" aria-label={t("Items on this page")}>
            {page.placed.map((o) => (
              <li key={o.id} className={cx("flex items-center gap-2 px-2 py-1.5", o.id === fill.selected && "bg-raised")}>
                <button type="button" className="flex-1 min-w-0 truncate text-left num text-[11px] text-muted hover:text-text" onClick={() => (setArmed(null), fill.show(o.id))}>
                  {placedLabel(o)}
                </button>
                {o.kind === "text" && (
                  <button type="button" className="text-muted hover:text-text" aria-label={t("Edit {name}", { name: placedLabel(o) })} title={t("Edit text")} onClick={() => (fill.show(o.id), fill.setEdit(o.id))}>
                    <Pencil size={12} strokeWidth={1.5} />
                  </button>
                )}
                <button type="button" className="text-muted hover:text-err" aria-label={t("Remove {name}", { name: placedLabel(o) })} onClick={() => dispatch({ type: "removePlaced", id: page.id, itemId: o.id })}>
                  <X size={14} strokeWidth={1.5} />
                </button>
              </li>
            ))}
          </ul>
          {page.redactions.length > 0 && <p className="text-[11px] text-warn">{t("Whatever lies under a redaction box is left out of the export, placed items included.")}</p>}
          <Button size="sm" className="ml-auto" onClick={() => dispatch({ type: "clearPlaced", id: page.id })}>
            <Trash2 size={12} strokeWidth={1.5} /> {t("Clear page")}
          </Button>
        </>
      )}

      {dialog && (
        <SignatureDialog
          onClose={() => setDialog(false)}
          onAdd={(image, saved) => {
            const imageId = `sig${Date.now().toString(36)}`;
            const images = { ...state.images, [imageId]: image };
            let entry = { imageId, saved };
            try {
              storeSignatures({ images, signatures: [...state.signatures, entry] });
            } catch {
              entry = { imageId, saved: false };
              toast("error", t("The signature could not be stored on this computer. It stays available until you close the app."));
            }
            dispatch({ type: "signatures", images: { [imageId]: image }, list: [...state.signatures, entry] });
            setDialog(false);
            setArmed({ kind: "image", imageId });
          }}
        />
      )}
    </Panel>
  );
}

/** The PDF's own form: how far it is filled in and what the export makes of it. */
function FormSection({ page, fields }: { page: WorkPage; fields: FormField[] }) {
  const { state, dispatch } = useWorkspace();
  const { flattenForms, stripAnnotations } = state.settings;
  const here = fields.filter((f) => !f.readOnly && f.widgets.some((w) => w.pageIndex === page.pageIndex)).length;
  const changed = Object.keys(page.fields).length;
  return (
    <section aria-label={t("Form")} className="flex flex-col gap-2 pb-3 border-b border-line">
      <div className="flex items-baseline justify-between">
        <span className="label">{t("Form")}</span>
        <span className="num text-[11px] text-dim">
          {t("{here} here · {total} total · {changed} changed", { here, total: fields.length, changed })}
        </span>
      </div>
      <p className="text-[11px] text-muted">
        {fields.length === 0 ? t("This form has no fields that can be filled in here.") : here === 0 ? t("No fields on this page.") : t("Fields are outlined on the page. Click one to fill it in, Tab goes to the next.")}
      </p>
      <div className="flex flex-wrap items-center gap-2">
        <Segmented
          ariaLabel={t("Form fields in the export")}
          size="sm"
          value={flattenForms ? "flat" : "keep"}
          onChange={(v) => dispatch({ type: "settings", patch: { flattenForms: v === "flat" } })}
          options={[
            { value: "keep", label: t("Keep fillable") },
            { value: "flat", label: t("Make fixed") },
          ]}
        />
        <Button size="sm" variant="ghost" className="ml-auto" disabled={!changed} onClick={() => dispatch({ type: "resetFields", sourceId: page.sourceId })}>
          {t("Reset")}
        </Button>
      </div>
      <p className="text-[11px] text-dim">{flattenForms ? t("Every form in the export becomes plain page content that nobody can edit as a form.") : t("Whoever opens the export can still change the fields.")}</p>
      {stripAnnotations && !flattenForms && changed > 0 && <p className="text-[11px] text-warn">{t("“Remove comments and form fields” is on: what you filled in will be removed. Choose “Make fixed” to keep it.")}</p>}
    </section>
  );
}

/** Number field that accepts intermediate typing and applies valid values at once. */
function SizeField({ value, onChange }: { value: number; onChange: (v: number) => void }) {
  const [draft, setDraft] = useState<string | null>(null);
  return (
    <input
      type="number"
      min={MIN_TEXT}
      max={MAX_TEXT}
      step={0.5}
      className="field !w-16 [color-scheme:dark]"
      value={draft ?? value}
      onChange={(e) => {
        setDraft(e.target.value);
        const v = Number(e.target.value);
        if (v >= MIN_TEXT && v <= MAX_TEXT) onChange(v);
      }}
      onBlur={() => setDraft(null)}
    />
  );
}
