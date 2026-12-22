import { useRef, useCallback } from 'react';
import type { ReactNode } from 'react';

interface Tab {
  id: string;
  label: string;
  /** Optional icon drawn before the label (decorative; the label stays the tab name). */
  icon?: ReactNode;
}

interface TabBarProps {
  tabs: Tab[];
  activeTab: string;
  onTabChange: (tabId: string) => void;
  onTabDragStart?: (panelId: string, e: React.MouseEvent) => void;
  onTabContextMenu?: (panelId: string, e: React.MouseEvent) => void;
  dropInsertIndex?: number | null;
}

/**
 * The look of one tab (mockup `.tabs`), shared with tab strips that lay their
 * tabs out differently, such as the library drawer's 2 x 2 grid. No wrapping
 * rule: TabBar keeps its tabs on one line, a grid may wrap a long label.
 */
export function tabButtonClass(active: boolean): string {
  return `flex items-center gap-1.5 rounded-[6px] px-2.5 py-[5px] text-label font-medium transition-colors ${
    active
      ? 'bg-bb-surface-2 text-bb-text shadow-[inset_0_0_0_1px_rgb(var(--bb-button-border))]'
      : 'text-bb-text-muted hover:bg-bb-hover hover:text-bb-text'
  }`;
}

export function TabBar({
  tabs,
  activeTab,
  onTabChange,
  onTabDragStart,
  onTabContextMenu,
  dropInsertIndex,
}: TabBarProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const dragScrollRef = useRef<{ pointerId: number; startX: number; scrollLeft: number } | null>(null);

  const handlePointerDown = useCallback((e: React.PointerEvent) => {
    if (e.button !== 0) return; // left-click only — prevent right-click grab-scroll
    const el = scrollRef.current;
    if (!el) return;
    // Only grab-scroll on middle-click or when clicking empty space (not a tab button)
    const target = e.target as HTMLElement;
    if (target.closest('button')) return;
    dragScrollRef.current = { pointerId: e.pointerId, startX: e.clientX, scrollLeft: el.scrollLeft };
    el.setPointerCapture(e.pointerId);
  }, []);

  const handlePointerMove = useCallback((e: React.PointerEvent) => {
    if (dragScrollRef.current?.pointerId !== e.pointerId || !scrollRef.current) return;
    const dx = e.clientX - dragScrollRef.current.startX;
    scrollRef.current.scrollLeft = dragScrollRef.current.scrollLeft - dx;
  }, []);

  const handlePointerEnd = useCallback((e: React.PointerEvent) => {
    if (dragScrollRef.current?.pointerId !== e.pointerId) return;
    if (e.type === 'pointerup') handlePointerMove(e);
    dragScrollRef.current = null;
  }, [handlePointerMove]);

  return (
    <div
      ref={scrollRef}
      className="flex shrink-0 items-center gap-0.5 overflow-x-auto scrollbar-none px-[9px] pt-[7px]"
      data-testid="tab-bar"
      role="tablist"
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerEnd}
      onPointerCancel={handlePointerEnd}
      onLostPointerCapture={handlePointerEnd}
      onContextMenu={(event) => {
        if (!activeTab || !onTabContextMenu) return;
        event.preventDefault();
        event.stopPropagation();
        onTabContextMenu(activeTab, event);
      }}
    >
      {tabs.map((tab, i) => (
        <div
          key={tab.id}
          className="relative flex shrink-0 items-center group"
          onContextMenu={(e) => {
            if (onTabContextMenu) {
              e.preventDefault();
              e.stopPropagation();
              onTabContextMenu(tab.id, e);
            }
          }}
        >
          {/* Drop indicator */}
          {dropInsertIndex === i && (
            <div className="absolute left-0 top-1 bottom-1 w-0.5 bg-bb-accent z-10" data-testid="drop-indicator" />
          )}
          <button
            onMouseDown={(e) => {
              if (e.button !== 0) return; // left-click only — prevent right-click DnD
              if (onTabDragStart) {
                onTabDragStart(tab.id, e);
              }
            }}
            onClick={() => onTabChange(tab.id)}
            role="tab"
            aria-selected={activeTab === tab.id}
            className={`${tabButtonClass(activeTab === tab.id)} whitespace-nowrap`}
          >
            {tab.icon && (
              <span aria-hidden="true" className="flex shrink-0">
                {tab.icon}
              </span>
            )}
            {tab.label}
          </button>
        </div>
      ))}
      {/* Drop indicator at end */}
      {dropInsertIndex === tabs.length && (
        <div className="w-0.5 h-5 bg-bb-accent self-center" data-testid="drop-indicator" />
      )}
    </div>
  );
}
