import { useRef } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { useWorkspace } from "../../lib/context";
import { formatIndex, sourceColor } from "../../lib/format";
import { thumbKey } from "../../lib/store";
import { fitThumb } from "../simple/PageCard";
import { cx } from "../ui/controls";
import { MarkThumbs } from "../marks";

const BOX = { w: 112, h: 140 };
const ROW = BOX.h + 34;

export function PageRail() {
  const { state, dispatch } = useWorkspace();
  const ref = useRef<HTMLDivElement>(null);
  const v = useVirtualizer({ count: state.pages.length, getScrollElement: () => ref.current, estimateSize: () => ROW, overscan: 6 });
  return (
    <div ref={ref} className="h-full overflow-y-auto border-r border-line bg-bg">
      <div className="relative" style={{ height: v.getTotalSize() }}>
        {v.getVirtualItems().map((item) => {
          const page = state.pages[item.index];
          const src = state.sources[page.sourceId];
          const fit = fitThumb(src?.pages[page.pageIndex], page.rotation, BOX);
          const thumb = state.thumbs[thumbKey(page.sourceId, page.pageIndex)];
          const active = state.activePage === page.id;
          return (
            <button
              key={page.id}
              type="button"
              onClick={() => dispatch({ type: "setActive", id: page.id })}
              className={cx("absolute left-0 right-0 flex flex-col items-center gap-1 pt-3 border-l-2", active ? "border-accent bg-raised" : "border-transparent hover:bg-panel")}
              style={{ top: item.start, height: ROW }}
            >
              <div className="relative flex items-center justify-center" style={{ width: BOX.w, height: BOX.h }}>
                <div className="relative bg-white/95 overflow-hidden" style={{ width: fit.boxW, height: fit.boxH }}>
                  {thumb && (
                    <img
                      src={thumb}
                      alt=""
                      className="absolute left-1/2 top-1/2 max-w-none"
                      style={{ width: fit.imgW, height: fit.imgH, transform: `translate(-50%, -50%) rotate(${page.rotation}deg)` }}
                    />
                  )}
                  <MarkThumbs page={page} />
                </div>
              </div>
              <span className="flex items-center gap-1.5 num text-[11px] text-muted">
                <span className="w-1.5 h-1.5" style={{ background: sourceColor(src?.color ?? 0) }} />
                {formatIndex(item.index + 1, state.pages.length)}
              </span>
            </button>
          );
        })}
      </div>
    </div>
  );
}
