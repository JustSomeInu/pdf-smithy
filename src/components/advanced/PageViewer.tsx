// High-DPI page canvas with Pan, Redact Area, Highlight, Fill & Sign and Crop Margins tools.
import { useEffect, useRef, useState, type PointerEvent as RPointerEvent } from "react";
import { api, type Margins, type NormRect } from "../../lib/api";
import { useWorkspace } from "../../lib/context";
import { rotateRect, thumbKey, type WorkPage } from "../../lib/store";
import { HIGHLIGHT_COLORS, ObscuredPreview, PlacedItems, REDACT_STYLES, pageSize, pct } from "../marks";
import { StampPreview } from "../StampPreview";
import { stampedPages, stampShows } from "../../lib/stamp";
import { cx } from "../ui/controls";
import { FillLayer, type FillState, type LiveItem } from "./FillLayer";
import { t } from "../../lib/i18n";

export type Tool = "pan" | "redact" | "highlight" | "fill" | "crop";
export type Zoom = "fit" | "100" | "200";

const clamp01 = (v: number) => Math.min(1, Math.max(0, v));

export function PageViewer({
  page,
  tool,
  zoom,
  previewRedactions,
  cropDraft,
  showWords,
  matches,
  fill,
}: {
  page: WorkPage;
  tool: Tool;
  zoom: Zoom;
  previewRedactions: boolean;
  cropDraft: Margins | null;
  showWords: boolean;
  /** Find & redact matches on this page, not yet redacted. */
  matches: NormRect[];
  fill: FillState;
}) {
  const { state, dispatch, pdfium, fail } = useWorkspace();
  const scrollRef = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ w: 800, h: 600 });
  const [image, setImage] = useState<{ key: string; url: string } | null>(null);
  const [draft, setDraft] = useState<NormRect | null>(null);
  const [live, setLive] = useState<LiveItem | null>(null);
  const start = useRef<{ x: number; y: number; sl: number; st: number } | null>(null);

  const src = state.sources[page.sourceId];
  const info = src?.pages[page.pageIndex];
  const odd = page.rotation % 180 !== 0;
  const { w: wPt, h: hPt } = pageSize(info, page.rotation);

  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const ro = new ResizeObserver(([e]) => setSize({ w: e.contentRect.width, h: e.contentRect.height }));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const scale = zoom === "fit" ? Math.max(0.05, Math.min((size.w - 48) / wPt, (size.h - 48) / hPt)) : (zoom === "100" ? 1 : 2) * (96 / 72);
  const cssW = Math.round(wPt * scale);
  const cssH = Math.round(hPt * scale);
  const dpr = window.devicePixelRatio || 1;
  const renderW = Math.min(5000, Math.ceil((cssW * dpr) / 128) * 128);
  const filled = Object.keys(page.fields).length > 0;
  const renderKey = `${page.sourceId}:${page.pageIndex}:${page.rotation}:${renderW}:${Math.round(wPt)}x${Math.round(hPt)}:${filled ? JSON.stringify(page.fields) : ""}`;

  useEffect(() => {
    if (!pdfium || !src) return;
    let live = true;
    const timer = setTimeout(() => {
      (filled ? api.renderFilledPage(page.sourceId, page.pageIndex, renderW, page.rotation, page.fields) : api.renderPage(page.sourceId, page.pageIndex, renderW, page.rotation))
        .then((url) => live && setImage({ key: renderKey, url }))
        .catch((e) => live && fail(e));
    }, filled ? 200 : 60);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [renderKey, pdfium]);

  const thumb = state.thumbs[thumbKey(page.sourceId, page.pageIndex)];
  const samePage = image?.key.startsWith(`${page.sourceId}:${page.pageIndex}:${page.rotation}:`);

  const drawing = tool === "redact" || tool === "highlight";
  const cssPerPt = cssW / wPt;
  const marker = HIGHLIGHT_COLORS[state.settings.highlightColor];

  const norm = (e: RPointerEvent<HTMLDivElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    return { x: clamp01((e.clientX - r.left) / r.width), y: clamp01((e.clientY - r.top) / r.height) };
  };

  const onDown = (e: RPointerEvent<HTMLDivElement>) => {
    e.currentTarget.setPointerCapture(e.pointerId);
    const p = norm(e);
    const sc = scrollRef.current!;
    start.current = { x: tool === "pan" ? e.clientX : p.x, y: tool === "pan" ? e.clientY : p.y, sl: sc.scrollLeft, st: sc.scrollTop };
    if (drawing) setDraft({ x: p.x, y: p.y, w: 0, h: 0 });
  };
  const onMove = (e: RPointerEvent<HTMLDivElement>) => {
    const s = start.current;
    if (!s) return;
    if (tool === "pan") {
      const sc = scrollRef.current!;
      sc.scrollLeft = s.sl - (e.clientX - s.x);
      sc.scrollTop = s.st - (e.clientY - s.y);
    } else if (drawing) {
      const p = norm(e);
      setDraft({ x: Math.min(s.x, p.x), y: Math.min(s.y, p.y), w: Math.abs(p.x - s.x), h: Math.abs(p.y - s.y) });
    }
  };
  const onUp = () => {
    if (draft && draft.w > 0.004 && draft.h > 0.004) {
      if (tool === "redact") dispatch({ type: "addRedaction", id: page.id, rect: draft, style: state.settings.redactStyle });
      else if (tool === "highlight") dispatch({ type: "addHighlight", id: page.id, rect: draft, color: state.settings.highlightColor });
    }
    setDraft(null);
    start.current = null;
  };

  const crop = tool === "crop" && cropDraft ? cropDraft : page.crop;
  const { stamp } = state.settings;
  const stamped = stampShows(stamp) && stampedPages(stamp, state.pages.length).includes(state.pages.indexOf(page));
  const ocr = state.ocr[thumbKey(page.sourceId, page.pageIndex)];

  return (
    <div ref={scrollRef} className={cx("h-full overflow-auto bg-[#07090b]", tool === "pan" && "cursor-grab active:cursor-grabbing")}>
      <div className="min-h-full min-w-full flex items-center justify-center p-6" style={{ width: cssW + 48, height: cssH + 48 }}>
        <div className="relative bg-white shrink-0" style={{ width: cssW, height: cssH }}>
          {samePage && image ? (
            <img src={image.url} alt="" draggable={false} className="absolute inset-0 w-full h-full" />
          ) : thumb ? (
            <img
              src={thumb}
              alt=""
              draggable={false}
              className="absolute left-1/2 top-1/2 max-w-none blur-[1px]"
              style={{ width: odd ? cssH : cssW, height: odd ? cssW : cssH, transform: `translate(-50%,-50%) rotate(${page.rotation}deg)` }}
            />
          ) : (
            <div className="absolute inset-0 flex items-center justify-center text-[#999] text-[12px]">{pdfium ? t("Rendering…") : t("Preview unavailable (pdfium missing)")}</div>
          )}

          {crop && (
            <>
              <div className="absolute left-0 right-0 top-0 bg-black/55" style={{ height: `${crop.top * 100}%` }} />
              <div className="absolute left-0 right-0 bottom-0 bg-black/55" style={{ height: `${crop.bottom * 100}%` }} />
              <div className="absolute left-0 bg-black/55" style={{ top: `${crop.top * 100}%`, bottom: `${crop.bottom * 100}%`, width: `${crop.left * 100}%` }} />
              <div className="absolute right-0 bg-black/55" style={{ top: `${crop.top * 100}%`, bottom: `${crop.bottom * 100}%`, width: `${crop.right * 100}%` }} />
              <div
                className="absolute border border-dashed border-accent"
                style={{ left: `${crop.left * 100}%`, top: `${crop.top * 100}%`, right: `${crop.right * 100}%`, bottom: `${crop.bottom * 100}%` }}
              />
            </>
          )}

          {showWords &&
            ocr?.result.words.map((w, i) => (
              <div key={i} className="absolute border border-accent/70 bg-accent/10" style={pct(rotateRect(w.rect, page.rotation))} title={w.text} />
            ))}

          {matches.map((m, i) => (
            <div key={`m${i}`} className="absolute border border-dashed border-err bg-warn/30" style={pct(m)} />
          ))}

          {page.highlights.map((h, i) => (
            <div key={`h${i}`} className="absolute" style={{ ...pct(h), background: HIGHLIGHT_COLORS[h.color], mixBlendMode: "multiply" }}>
              {tool === "highlight" && <span className="absolute -top-4 left-0 num text-[11px] text-warn font-semibold">H{i + 1}</span>}
            </div>
          ))}

          {/* Under the redaction boxes, as in the export: a box hides placed items too. */}
          <PlacedItems
            items={page.placed.flatMap((o) => (live?.item.id !== o.id ? [o] : live.hidden ? [] : [live.item]))}
            size={{ w: wPt, h: hPt }}
            images={state.images}
          />

          {stamped && <StampPreview stamp={stamp} size={{ w: wPt, h: hPt }} crop={crop} />}

          {page.redactions.map((r, i) =>
            previewRedactions ? (
              r.style !== "black" && samePage && image ? (
                <ObscuredPreview key={i} url={image.url} rect={r} style={r.style} pageWPt={wPt} pageHPt={hPt} cssPerPt={cssPerPt} />
              ) : (
                <div key={i} className="absolute bg-black" style={pct(r)} />
              )
            ) : (
              <div key={i} className="absolute border border-err bg-err/20" style={pct(r)}>
                <span className="absolute -top-4 left-0 num text-[11px] text-err font-semibold whitespace-nowrap">
                  R{i + 1}
                  {r.style !== "black" && ` · ${t(REDACT_STYLES.find((s) => s.value === r.style)?.short ?? "")}`}
                </span>
              </div>
            ),
          )}
          {draft && tool === "redact" && <div className="absolute border border-err bg-err/25" style={pct(draft)} />}
          {draft && tool === "highlight" && <div className="absolute" style={{ ...pct(draft), background: marker, mixBlendMode: "multiply", opacity: 0.8 }} />}

          <div
            className={cx("absolute inset-0", drawing && "cursor-crosshair")}
            onPointerDown={tool === "crop" ? undefined : onDown}
            onPointerMove={onMove}
            onPointerUp={onUp}
            onPointerCancel={onUp}
          />
          {tool === "fill" && <FillLayer key={page.id} page={page} size={{ w: wPt, h: hPt }} cssPerPt={cssPerPt} fill={fill} live={live} setLive={setLive} />}
        </div>
      </div>
    </div>
  );
}
