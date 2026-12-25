// Virtualized, drag-sortable page grid. Rows are virtualized; dnd-kit sorts across all ids
// and a DragOverlay keeps the dragged card visible while the grid auto-scrolls.
import { useCallback, useEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import {
  DndContext,
  DragOverlay,
  KeyboardSensor,
  PointerSensor,
  closestCenter,
  useSensor,
  useSensors,
  type DragEndEvent,
  type DragStartEvent,
} from "@dnd-kit/core";
import { SortableContext, rectSortingStrategy, sortableKeyboardCoordinates } from "@dnd-kit/sortable";
import { useVirtualizer } from "@tanstack/react-virtual";
import { useWorkspace } from "../../lib/context";
import { thumbKey } from "../../lib/store";
import { CARD_H, CARD_W, CardBody, SortablePageCard } from "./PageCard";
import { EmptyState } from "../EmptyState";

const GAP = 14;

export function PageGrid() {
  const { state, dispatch } = useWorkspace();
  const scrollRef = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(800);
  const [dragging, setDragging] = useState<string | null>(null);

  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const ro = new ResizeObserver(([e]) => setWidth(e.contentRect.width));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const cols = Math.max(1, Math.floor((width - 2 * GAP + GAP) / (CARD_W + GAP)));
  const rows = Math.ceil(state.pages.length / cols);
  const virtualizer = useVirtualizer({
    count: rows,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => CARD_H + GAP,
    overscan: 4,
  });

  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 6 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  );
  const ids = useMemo(() => state.pages.map((p) => p.id), [state.pages]);
  const selected = useMemo(() => new Set(state.selected), [state.selected]);

  const onSelect = useCallback((id: string, e: MouseEvent) => dispatch({ type: "select", id, shift: e.shiftKey, toggle: e.metaKey || e.ctrlKey }), [dispatch]);
  const onOpen = useCallback(
    (id: string) => {
      dispatch({ type: "setActive", id });
      dispatch({ type: "setMode", mode: "advanced" });
    },
    [dispatch],
  );
  const bulk = useCallback((id: string) => (selected.has(id) && selected.size > 1 ? [...selected] : [id]), [selected]);
  const onRotate = useCallback((id: string) => dispatch({ type: "rotate", ids: bulk(id), delta: 90 }), [dispatch, bulk]);
  const onDuplicate = useCallback((id: string) => dispatch({ type: "duplicate", ids: bulk(id) }), [dispatch, bulk]);
  const onDelete = useCallback((id: string) => dispatch({ type: "delete", ids: bulk(id) }), [dispatch, bulk]);

  const onDragStart = (e: DragStartEvent) => setDragging(String(e.active.id));
  const onDragEnd = (e: DragEndEvent) => {
    setDragging(null);
    if (e.over && e.active.id !== e.over.id) dispatch({ type: "move", activeId: String(e.active.id), overId: String(e.over.id) });
  };

  if (state.pages.length === 0) return <EmptyState />;

  const dragPage = dragging ? state.pages.find((p) => p.id === dragging) : undefined;
  const dragCount = dragging && selected.has(dragging) ? selected.size : 1;

  return (
    <div ref={scrollRef} className="h-full overflow-y-auto" onClick={(e) => e.target === e.currentTarget && dispatch({ type: "selectNone" })}>
      <DndContext sensors={sensors} collisionDetection={closestCenter} onDragStart={onDragStart} onDragEnd={onDragEnd} onDragCancel={() => setDragging(null)}>
        <SortableContext items={ids} strategy={rectSortingStrategy}>
          <div className="relative" style={{ height: virtualizer.getTotalSize() + GAP }}>
            {virtualizer.getVirtualItems().map((row) => (
              <div
                key={row.key}
                className="absolute left-0 right-0 flex"
                style={{ top: row.start + GAP, gap: GAP, paddingLeft: GAP, paddingRight: GAP }}
              >
                {state.pages.slice(row.index * cols, row.index * cols + cols).map((page, j) => {
                  const index = row.index * cols + j;
                  return (
                    <SortablePageCard
                      key={page.id}
                      page={page}
                      index={index}
                      total={state.pages.length}
                      source={state.sources[page.sourceId]}
                      thumb={state.thumbs[thumbKey(page.sourceId, page.pageIndex)]}
                      selected={selected.has(page.id)}
                      active={state.activePage === page.id}
                      onSelect={onSelect}
                      onOpen={onOpen}
                      onRotate={onRotate}
                      onDuplicate={onDuplicate}
                      onDelete={onDelete}
                    />
                  );
                })}
              </div>
            ))}
          </div>
        </SortableContext>
        <DragOverlay dropAnimation={null}>
          {dragPage && (
            <div className="relative">
              <CardBody
                page={dragPage}
                index={state.pages.indexOf(dragPage)}
                total={state.pages.length}
                source={state.sources[dragPage.sourceId]}
                thumb={state.thumbs[thumbKey(dragPage.sourceId, dragPage.pageIndex)]}
                selected
                active={false}
                overlay
              />
              {dragCount > 1 && (
                <span className="absolute -right-2 -top-2 px-1.5 py-0.5 bg-accent text-accent-ink num text-[11px] font-semibold rounded-xs">{dragCount}</span>
              )}
            </div>
          )}
        </DragOverlay>
      </DndContext>
    </div>
  );
}
