// Side-by-side OCR text inspector for the current page.
import { X } from "lucide-react";
import { useWorkspace } from "../../lib/context";
import { OCR_LANGUAGES, thumbKey, type WorkPage } from "../../lib/store";
import { Chip } from "../ui/controls";
import { t, tn } from "../../lib/i18n";

export function OcrDrawer({ page, onClose, running, onRun }: { page: WorkPage; onClose: () => void; running: boolean; onRun: () => void }) {
  const { state, dispatch } = useWorkspace();
  const key = thumbKey(page.sourceId, page.pageIndex);
  const entry = state.ocr[key];
  const hasText = state.sources[page.sourceId]?.pages[page.pageIndex]?.hasText;
  return (
    <aside className="w-[340px] shrink-0 flex flex-col border-l border-line bg-panel">
      <div className="flex items-center gap-2 h-10 px-3 border-b border-line">
        <span className="label">{t("OCR text layer")}</span>
        <span className="num text-[11px] text-dim">{entry ? `${tn(entry.result.words.length, "1 word", "{n} words")} · ${t(OCR_LANGUAGES.find((l) => l.value === entry.result.language)?.label ?? "")}` : ""}</span>
        <button className="ml-auto text-muted hover:text-text" aria-label={t("Close OCR drawer")} onClick={onClose}>
          <X size={14} strokeWidth={1.5} />
        </button>
      </div>
      {entry ? (
        <>
          <textarea
            readOnly
            value={entry.result.text}
            className="flex-1 m-3 mb-2 resize-none field !text-[12px] leading-relaxed"
            spellCheck={false}
            aria-label={t("Recognized text")}
          />
          <div className="flex items-center gap-2 px-3 pb-3">
            <Chip checked={entry.inject} onChange={(v) => dispatch({ type: "ocrInject", key, inject: v })}>
              {t("Add as invisible, searchable text")}
            </Chip>
          </div>
        </>
      ) : (
        <div className="flex-1 flex flex-col items-start gap-3 p-4 text-[12px] text-muted">
          <p>{hasText ? t("This page already has a text layer. OCR adds a second, invisible one.") : t("No text layer on this page. Run OCR to recognize it offline.")}</p>
          <button className="label !text-accent hover:underline disabled:opacity-50" disabled={running} onClick={onRun}>
            {running ? t("Recognizing…") : t("Run OCR on this page →")}
          </button>
        </div>
      )}
    </aside>
  );
}
