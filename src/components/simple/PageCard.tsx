import { memo, type CSSProperties, type MouseEvent } from "react";
import { useSortable } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import { Copy, RotateCw, ScanText, Trash2 } from "lucide-react";
import type { PageInfo, SourceInfo } from "../../lib/api";
import { formatIndex, sourceColor } from "../../lib/format";
import type { WorkPage } from "../../lib/store";
import { cx, IconButton } from "../ui/controls";
import { MarkThumbs } from "../marks";
import { t } from "../../lib/i18n";

export const CARD_W = 168;
export const THUMB_BOX = { w: 152, h: 196 };
export const CARD_H = THUMB_BOX.h + 62;

/** Pixel size of the thumbnail <img> before CSS rotation, and the box it occupies after. */
export function fitThumb(info: PageInfo | undefined, rotation: number, box = THUMB_BOX) {
  const aspect = info ? info.widthPt / info.heightPt : 0.707;
  const odd = rotation % 180 !== 0;
  const finalAspect = odd ? 1 / aspect : aspect;
  let fw = box.w;
  let fh = fw / finalAspect;
  if (fh > box.h) {
    fh = box.h;
    fw = fh * finalAspect;
  }
  return { imgW: odd ? fh : fw, imgH: odd ? fw : fh, boxW: fw, boxH: fh };
}

export interface CardProps {
  page: WorkPage;
  index: number;
  total: number;
  source: SourceInfo | undefined;
  thumb: string | undefined;
  selected: boolean;
  active: boolean;
  onSelect: (id: string, e: MouseEvent) => void;
  onOpen: (id: string) => void;
  onRotate: (id: string) => void;
  onDuplicate: (id: string) => void;
  onDelete: (id: string) => void;
  overlay?: boolean;
}

export function CardBody({ page, index, total, source, thumb, selected, active, overlay }: Omit<CardProps, "onSelect" | "onOpen" | "onRotate" | "onDuplicate" | "onDelete">) {
  const info = source?.pages[page.pageIndex];
  const fit = fitThumb(info, page.rotation);
  const color = sourceColor(source?.color ?? 0);
  const scanned = info && !info.hasText;
  return (
    <div
      className={cx(
        "relative flex flex-col rounded-xs border bg-panel transition-colors",
        selected ? "border-accent bg-raised" : active ? "border-line-strong" : "border-line hover:bg-raised",
        overlay && "border-accent",
      )}
      style={{ width: CARD_W, height: CARD_H }}
    >
      <div className="h-[3px] w-full" style={{ background: color }} />
      <div className="relative flex items-center justify-center mx-2 mt-2" style={{ width: THUMB_BOX.w, height: THUMB_BOX.h }}>
        <div className="relative bg-white/95 overflow-hidden" style={{ width: fit.boxW, height: fit.boxH }}>
          {thumb ? (
            <img
              src={thumb}
              alt=""
              draggable={false}
              className="absolute left-1/2 top-1/2 max-w-none"
              style={{ width: fit.imgW, height: fit.imgH, transform: `translate(-50%, -50%) rotate(${page.rotation}deg)` }}
            />
          ) : (
            <div className="absolute inset-0 bg-raised animate-pulse" />
          )}
          <MarkThumbs page={page} />
        </div>
        <div className="absolute left-0 top-0 flex flex-col gap-1">
          {scanned && (
            <span className="inline-flex items-center gap-1 px-1.5 py-px bg-bg/90 border border-warn/50 text-warn text-[11px] font-semibold uppercase tracking-[0.04em]">
              <ScanText size={10} strokeWidth={1.5} /> {t("Scanned")}
            </span>
          )}
          {page.redactions.length > 0 && (
            <span className="px-1.5 py-px bg-bg/90 border border-err/60 text-err text-[11px] font-semibold uppercase tracking-[0.04em] num">
              {page.redactions.length} {t("REDACT")}
            </span>
          )}
        </div>
      </div>
      <div className="flex items-center gap-1.5 px-2 mt-auto mb-1.5 min-w-0">
        <span className="shrink-0 px-1 text-[11px] font-semibold num text-bg rounded-xs" style={{ background: color }} title={source?.name}>
          {String.fromCharCode(65 + ((source?.color ?? 0) % 26))}
        </span>
        <span className="num text-[11px] text-text">{formatIndex(index + 1, total)}</span>
        <span className="ml-auto num text-[11px] text-muted">{info?.paper ?? ""}</span>
      </div>
      <div className="px-2 mb-2 num text-[11px] text-dim truncate" title={source?.name}>
        {source?.blank ? t("Blank page") : `${source?.name} · ${t("p{n}", { n: page.pageIndex + 1 })}`}
        {page.rotation ? ` · ${page.rotation}°` : ""}
      </div>
    </div>
  );
}

export const SortablePageCard = memo(function SortablePageCard(props: CardProps) {
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id: props.page.id });
  const style: CSSProperties = {
    transform: CSS.Translate.toString(transform),
    transition,
    opacity: isDragging ? 0.3 : 1,
  };
  const { page } = props;
  return (
    <div
      ref={setNodeRef}
      style={style}
      {...attributes}
      {...listeners}
      onClick={(e) => props.onSelect(page.id, e)}
      onDoubleClick={() => props.onOpen(page.id)}
      className="group relative outline-none focus-visible:outline-2 focus-visible:outline-accent"
    >
      <CardBody {...props} />
      <div className="absolute right-2 top-3 flex flex-col gap-1 opacity-0 group-hover:opacity-100 transition-opacity" onPointerDown={(e) => e.stopPropagation()}>
        <IconButton label={t("Rotate 90°")} onClick={(e) => (e.stopPropagation(), props.onRotate(page.id))}>
          <RotateCw size={14} strokeWidth={1.5} />
        </IconButton>
        <IconButton label={t("Duplicate")} onClick={(e) => (e.stopPropagation(), props.onDuplicate(page.id))}>
          <Copy size={14} strokeWidth={1.5} />
        </IconButton>
        <IconButton label={t("Delete")} tone="err" onClick={(e) => (e.stopPropagation(), props.onDelete(page.id))}>
          <Trash2 size={14} strokeWidth={1.5} />
        </IconButton>
      </div>
    </div>
  );
});
