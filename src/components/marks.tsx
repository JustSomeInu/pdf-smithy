// Shared rendering of redaction boxes (black / pixelate / blur), highlighter strokes and placed items.
import { useEffect, useRef } from "react";
import type { HighlightColor, NormRect, PageInfo, Placed, RedactStyle, SignatureImage } from "../lib/api";
import { useWorkspace } from "../lib/context";
import { FIRST_BASELINE, INKS, LINE_HEIGHT, TEXT_STYLE, placedTransform, uprightSize, type PageSize } from "../lib/placed";
import type { WorkPage } from "../lib/store";
import { msg } from "../lib/i18n";

export const pct = (r: NormRect) => ({ left: `${r.x * 100}%`, top: `${r.y * 100}%`, width: `${r.w * 100}%`, height: `${r.h * 100}%` });

/** Marker colours, matching the export (multiplied onto the page). */
export const HIGHLIGHT_COLORS: Record<HighlightColor, string> = {
  yellow: "#FFEB3B",
  green: "#8FED8F",
  pink: "#FF99CC",
  blue: "#8CD9FF",
};

export const REDACT_STYLES: { value: RedactStyle; label: string; note: string; short: string }[] = [
  { value: "black", label: msg("Black box"), note: msg("no trace"), short: msg("BLK") },
  { value: "pixelate", label: msg("Pixelate"), note: msg("mosaic"), short: msg("PIX") },
  { value: "blur", label: msg("Blur"), note: msg("frosted"), short: msg("BLR") },
];

/** Block edge in points: same rule as the export (markup::block_size_pt). */
export const blockSizePt = (wPt: number, hPt: number) => Math.min(14, Math.max(5, Math.min(wPt, hPt) / 3));

/**
 * Preview of a pixelated / blurred box: the region of the page rendering averaged into the
 * same block grid the export stores, then shown hard-edged (pixelate) or blurred.
 */
export function ObscuredPreview({
  url,
  rect,
  style,
  pageWPt,
  pageHPt,
  cssPerPt,
}: {
  url: string;
  rect: NormRect;
  style: RedactStyle;
  pageWPt: number;
  pageHPt: number;
  cssPerPt: number;
}) {
  const ref = useRef<HTMLCanvasElement>(null);
  const wPt = rect.w * pageWPt;
  const hPt = rect.h * pageHPt;
  const block = blockSizePt(wPt, hPt);
  const gw = Math.max(1, Math.ceil(wPt / block));
  const gh = Math.max(1, Math.ceil(hPt / block));

  useEffect(() => {
    let live = true;
    const img = new Image();
    img.onload = () => {
      const c = ref.current;
      if (!live || !c) return;
      // Step down through intermediate sizes so the browser averages instead of sampling.
      let src: CanvasImageSource = img;
      let sx = rect.x * img.naturalWidth;
      let sy = rect.y * img.naturalHeight;
      let sw = rect.w * img.naturalWidth;
      let sh = rect.h * img.naturalHeight;
      while (sw / 2 > gw * 2 && sh / 2 > gh * 2) {
        const step = document.createElement("canvas");
        step.width = Math.ceil(sw / 2);
        step.height = Math.ceil(sh / 2);
        step.getContext("2d")!.drawImage(src, sx, sy, sw, sh, 0, 0, step.width, step.height);
        src = step;
        sx = 0;
        sy = 0;
        sw = step.width;
        sh = step.height;
      }
      c.width = gw;
      c.height = gh;
      const ctx = c.getContext("2d")!;
      ctx.imageSmoothingQuality = "high";
      ctx.drawImage(src, sx, sy, sw, sh, 0, 0, gw, gh);
    };
    img.src = url;
    return () => {
      live = false;
    };
  }, [url, rect.x, rect.y, rect.w, rect.h, gw, gh]);

  const blurPx = Math.max(1, block * cssPerPt * 0.6);
  return (
    <div className="absolute overflow-hidden bg-black" style={pct(rect)}>
      <canvas
        ref={ref}
        className="absolute inset-0 w-full h-full"
        style={
          style === "pixelate"
            ? { imageRendering: "pixelated" }
            : { filter: `blur(${blurPx}px)`, transform: "scale(1.15)" }
        }
      />
    </div>
  );
}

/** Placed items as they will be printed. One SVG unit is one point. */
export function PlacedItems({ items, size, images }: { items: Placed[]; size: PageSize; images: Record<string, SignatureImage> }) {
  if (!items.length) return null;
  return (
    <svg className="absolute inset-0 w-full h-full pointer-events-none" viewBox={`0 0 ${size.w} ${size.h}`} preserveAspectRatio="none" aria-hidden>
      {items.map((o) => {
        const { w, h } = uprightSize(o, size);
        const color = o.kind === "image" ? undefined : INKS[o.color];
        const line = { stroke: color, strokeLinecap: "round", strokeLinejoin: "round", fill: "none" } as const;
        const p = (x: number, y: number) => `${x * w} ${y * h}`;
        return (
          <g key={o.id} transform={placedTransform(o, size)}>
            {o.kind === "text" &&
              o.text.split("\n").map((t, i) => (
                <text key={i} x={0} y={(FIRST_BASELINE + LINE_HEIGHT * i) * o.sizePt} fontSize={o.sizePt} fill={color} style={TEXT_STYLE}>
                  {t}
                </text>
              ))}
            {o.kind === "image" && images[o.imageId] && <image href={images[o.imageId].url} width={w} height={h} preserveAspectRatio="none" />}
            {o.kind === "mark" && o.shape === "check" && <path {...line} strokeWidth={0.12 * Math.min(w, h)} d={`M${p(0.14, 0.56)}L${p(0.4, 0.82)}L${p(0.86, 0.2)}`} />}
            {o.kind === "mark" && o.shape === "cross" && <path {...line} strokeWidth={0.12 * Math.min(w, h)} d={`M${p(0.18, 0.18)}L${p(0.82, 0.82)}M${p(0.82, 0.18)}L${p(0.18, 0.82)}`} />}
            {o.kind === "mark" && o.shape === "dot" && <circle cx={w / 2} cy={h / 2} r={0.3 * Math.min(w, h)} fill={color} />}
          </g>
        );
      })}
    </svg>
  );
}

/** Displayed page size in points, including the workspace rotation. */
export function pageSize(info: PageInfo | undefined, rotation: number): PageSize {
  const [w, h] = info ? [info.widthPt, info.heightPt] : [612, 792];
  return rotation % 180 !== 0 ? { w: h, h: w } : { w, h };
}

/** Small, static rendering of a page's marks for thumbnails. */
export function MarkThumbs({ page }: { page: WorkPage }) {
  const { state } = useWorkspace();
  return (
    <>
      {page.highlights.map((h, i) => (
        <div key={`h${i}`} className="absolute" style={{ ...pct(h), background: HIGHLIGHT_COLORS[h.color], mixBlendMode: "multiply" }} />
      ))}
      <PlacedItems items={page.placed} size={pageSize(state.sources[page.sourceId]?.pages[page.pageIndex], page.rotation)} images={state.images} />
      {page.redactions.map((r, i) => (
        <div
          key={`r${i}`}
          className="absolute"
          style={{
            ...pct(r),
            background:
              r.style === "black"
                ? "#000"
                : r.style === "pixelate"
                  ? "repeating-conic-gradient(#8a8f98 0% 25%, #c9ccd2 0% 50%) 0 0 / 6px 6px"
                  : "#b9bcc3",
          }}
        />
      ))}
    </>
  );
}
