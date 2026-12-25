// Find & Redact: search every page, review the matches, turn them into redaction boxes.
import { useRef, useState, type CSSProperties, type FormEvent } from "react";
import { Search, SquareDashed } from "lucide-react";
import { api, type FoundPage, type SearchKind, type TextMatch } from "../../lib/api";
import { useWorkspace } from "../../lib/context";
import { rotateRect, thumbKey } from "../../lib/store";
import { Button, Chip, Panel, Segmented } from "../ui/controls";
import { msg, t, tn } from "../../lib/i18n";

/** Matches listed for review; the rest are still counted, shown on their page and redacted. */
const LIST_LIMIT = 200;

const KINDS: { value: SearchKind; label: string; hint: string }[] = [
  { value: "text", label: msg("Text"), hint: "" },
  { value: "email", label: msg("E-mail"), hint: msg("Finds e-mail addresses.") },
  { value: "iban", label: "IBAN", hint: msg("Finds bank account numbers with a valid IBAN checksum.") },
  { value: "card", label: msg("Card no."), hint: msg("Finds payment card numbers with a valid checksum.") },
];

export interface FindState {
  pages: FoundPage[];
  /** Keys of matches the user unticked. */
  skipped: Set<string>;
}

export const matchKey = (p: FoundPage, i: number) => `${thumbKey(p.sourceId, p.pageIndex)}:${i}`;

export function FindPanel({ found, setFound }: { found: FindState | null; setFound: (f: FindState | null) => void }) {
  const { state, dispatch, toast, fail, pdfium } = useWorkspace();
  const [kind, setKind] = useState<SearchKind>("text");
  const [text, setText] = useState("");
  const [matchCase, setMatchCase] = useState(false);
  const [wholeWord, setWholeWord] = useState(false);
  const [busy, setBusy] = useState(false);
  const request = useRef(0);

  // Any change to the query makes the listed matches (and a running search) obsolete.
  const change = (f: () => void) => {
    f();
    request.current++;
    setBusy(false);
    setFound(null);
  };

  const search = async (e: FormEvent) => {
    e.preventDefault();
    if (kind === "text" && !text.trim()) return;
    const id = ++request.current;
    const seen = new Set<string>();
    const targets = state.pages
      .filter((p) => {
        const k = thumbKey(p.sourceId, p.pageIndex);
        return !seen.has(k) && !!seen.add(k);
      })
      .map((p) => ({ sourceId: p.sourceId, pageIndex: p.pageIndex, ocrWords: state.ocr[thumbKey(p.sourceId, p.pageIndex)]?.result.words ?? null }));
    setBusy(true);
    try {
      const pages = await api.findText(targets, { kind, text, matchCase, wholeWord }, Object.fromEntries(state.pages.map((p) => [p.sourceId, p.fields])));
      if (id === request.current) setFound({ pages, skipped: new Set() });
    } catch (err) {
      if (id === request.current) fail(err);
    } finally {
      if (id === request.current) setBusy(false);
    }
  };

  // Pages can be deleted after the search; only those still in the workspace count.
  const position = new Map<string, number>();
  state.pages.forEach((p, i) => {
    const k = thumbKey(p.sourceId, p.pageIndex);
    if (!position.has(k)) position.set(k, i);
  });
  const live = (found?.pages ?? []).filter((p) => position.has(thumbKey(p.sourceId, p.pageIndex)));
  const rows: { key: string; at: number; match: TextMatch }[] = live
    .flatMap((p) => p.matches.map((match, i) => ({ key: matchKey(p, i), at: position.get(thumbKey(p.sourceId, p.pageIndex))!, match })))
    .sort((a, b) => a.at - b.at);
  const chosen = found ? rows.filter((r) => !found.skipped.has(r.key)) : [];
  const unsearched = live.filter((p) => !p.searchable).length;

  const toggle = (key: string) => {
    if (!found) return;
    const skipped = new Set(found.skipped);
    if (!skipped.delete(key)) skipped.add(key);
    setFound({ ...found, skipped });
  };

  const redact = () => {
    if (!found) return;
    const byPage = new Map(live.map((p) => [thumbKey(p.sourceId, p.pageIndex), p.matches.flatMap((m, i) => (found.skipped.has(matchKey(p, i)) ? [] : m.rects))]));
    // Boxes come in the source page's frame; copies of a page each get their own.
    const boxes = state.pages.flatMap((p) => (byPage.get(thumbKey(p.sourceId, p.pageIndex)) ?? []).map((r) => ({ id: p.id, rect: rotateRect(r, p.rotation) })));
    dispatch({ type: "addRedactions", boxes, style: state.settings.redactStyle });
    toast("ok", tn(chosen.length, "1 match marked for redaction. The text is removed when you export.", "{n} matches marked for redaction. The text is removed when you export."));
    setFound(null);
  };

  return (
    <Panel title={t("Find & redact")} note={found ? tn(rows.length, "1 match", "{n} matches") : undefined} accent="err">
      <form onSubmit={search} className="flex flex-col gap-2.5">
        <div className="flex">
          <Segmented<SearchKind> ariaLabel={t("What to find")} size="sm" value={kind} onChange={(v) => change(() => setKind(v))} options={KINDS.map((k) => ({ value: k.value, label: t(k.label) }))} />
        </div>
        {kind === "text" ? (
          <>
            <input
              type="text"
              className="field"
              aria-label={t("Text to find")}
              placeholder={t("Name, address, number…")}
              value={text}
              onChange={(e) => change(() => setText(e.target.value))}
              spellCheck={false}
            />
            <div className="flex flex-wrap gap-2">
              <Chip checked={wholeWord} onChange={(v) => change(() => setWholeWord(v))}>
                {t("Whole word")}
              </Chip>
              <Chip checked={matchCase} onChange={(v) => change(() => setMatchCase(v))}>
                {t("Match case")}
              </Chip>
            </div>
          </>
        ) : (
          <p className="text-[11px] text-muted">{t(KINDS.find((k) => k.value === kind)?.hint ?? "")}</p>
        )}
        <Button type="submit" size="sm" disabled={!pdfium || busy || (kind === "text" && !text.trim())}>
          <Search size={12} strokeWidth={1.5} /> {busy ? t("Searching…") : t("Find on all pages")}
        </Button>
      </form>

      {found && unsearched > 0 && (
        <p className="text-[11px] text-warn">
          {tn(unsearched, "1 page could not be searched: no readable text. Run OCR on it and search again.", "{n} pages could not be searched: no readable text. Run OCR on them and search again.")}
        </p>
      )}
      {found && rows.length === 0 && <p className="num text-[11px] text-dim">{tn(live.length - unsearched, "No matches on 1 searched page.", "No matches on {n} searched pages.")}</p>}
      {rows.length > 0 && (
        <>
          <ul className="flex flex-col border border-line divide-y divide-line max-h-60 overflow-y-auto" aria-label={t("Matches")}>
            {rows.slice(0, LIST_LIMIT).map((r) => (
              <li key={r.key} className="flex items-center gap-2 px-2 py-1.5">
                <input
                  type="checkbox"
                  className="check"
                  style={{ "--check": "var(--color-err)" } as CSSProperties}
                  aria-label={t("Redact “{text}” on page {n}", { text: r.match.text, n: r.at + 1 })}
                  checked={!found?.skipped.has(r.key)}
                  onChange={() => toggle(r.key)}
                />
                <button
                  type="button"
                  className="flex items-baseline gap-2 min-w-0 flex-1 text-left num text-[11px] text-muted hover:text-text"
                  title={`${r.match.before}${r.match.text}${r.match.after}`}
                  onClick={() => dispatch({ type: "setActive", id: state.pages[r.at].id })}
                >
                  <span className="text-dim shrink-0">{t("p{n}", { n: r.at + 1 })}</span>
                  <span className="truncate">
                    {r.match.before.slice(-12)}
                    <span className="text-err font-semibold">{r.match.text}</span>
                    {r.match.after}
                  </span>
                </button>
              </li>
            ))}
          </ul>
          {rows.length > LIST_LIMIT && <p className="num text-[11px] text-dim">{tn(rows.length - LIST_LIMIT, "1 more match is not listed but is included.", "{n} more matches are not listed but are included.")}</p>}
          <Button size="sm" variant="danger" disabled={!chosen.length} onClick={redact}>
            <SquareDashed size={12} strokeWidth={1.5} /> {tn(chosen.length, "Redact 1 match", "Redact {n} matches")}
          </Button>
        </>
      )}
      <p className="text-[11px] text-dim">{t("Text inside pictures is only found after OCR.")}</p>
    </Panel>
  );
}
