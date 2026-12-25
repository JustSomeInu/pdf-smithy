// The stamp on a page of the viewer, as it will be exported.
import type { Margins } from "../lib/api";
import { FIRST_BASELINE, LINE_HEIGHT, TEXT_STYLE, type PageSize } from "../lib/placed";
import { STAMP_COLORS, stampAspect, stampPlace, type StampSettings } from "../lib/stamp";

export function StampPreview({ stamp, size, crop }: { stamp: StampSettings; size: PageSize; crop: Margins | null }) {
  const c = crop ?? { top: 0, right: 0, bottom: 0, left: 0 };
  const aspect = stampAspect(stamp);
  if (!(aspect > 0)) return null;
  const { x, y, w, h, turn } = stampPlace({ w: size.w * (1 - c.left - c.right), h: size.h * (1 - c.top - c.bottom) }, aspect, stamp.position, stamp.size);
  const font = h / LINE_HEIGHT;
  return (
    <svg className="absolute inset-0 w-full h-full pointer-events-none" viewBox={`0 0 ${size.w} ${size.h}`} preserveAspectRatio="none" aria-hidden>
      <g transform={`translate(${c.left * size.w + x} ${c.top * size.h + y}) rotate(${turn}) translate(${-w / 2} ${-h / 2})`} opacity={stamp.opacity / 100}>
        {stamp.kind === "image" ? (
          <image href={stamp.image!.url} width={w} height={h} preserveAspectRatio="none" />
        ) : (
          <text x={0} y={FIRST_BASELINE * font} fontSize={font} fill={STAMP_COLORS[stamp.color].css} style={TEXT_STYLE}>
            {stamp.text.trim()}
          </text>
        )}
      </g>
    </svg>
  );
}
