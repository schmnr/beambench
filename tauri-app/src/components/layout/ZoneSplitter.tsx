import { useCallback, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useUiStore } from '../../stores/uiStore';
import { appService } from '../../services/appService';

interface ZoneSplitterProps {
  containerRef: React.RefObject<HTMLDivElement | null>;
  edge?: 'top' | 'bottom';
  onBeforeDrag?: () => void;
  onDragRatio?: (ratio: number) => void;
  testId?: string;
}

export function ZoneSplitter({ containerRef, edge, onBeforeDrag, onDragRatio, testId }: ZoneSplitterProps) {
  const { t } = useTranslation();
  const setUpperSplitRatio = useUiStore((s) => s.setUpperSplitRatio);
  const dragging = useRef(false);
  const [isDragging, setIsDragging] = useState(false);

  const onMouseDown = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      onBeforeDrag?.();
      dragging.current = true;
      setIsDragging(true);

      let lastY = e.clientY;
      const onMouseMove = (ev: MouseEvent) => {
        if (!dragging.current || !containerRef.current) return;
        const rect = containerRef.current.getBoundingClientRect();
        if (!rect.height) return;
        lastY = ev.clientY;
        const ratio = (ev.clientY - rect.top) / rect.height;
        if (onDragRatio) onDragRatio(ratio);
        else setUpperSplitRatio(ratio);
      };

      const onMouseUp = (ev: MouseEvent) => {
        if (ev.clientY !== lastY) onMouseMove(ev);
        dragging.current = false;
        setIsDragging(false);
        document.removeEventListener('mousemove', onMouseMove);
        document.removeEventListener('mouseup', onMouseUp);
        // Persist layout after drag ends
        appService.persistLayout(useUiStore.getState().panelLayout);
      };

      document.addEventListener('mousemove', onMouseMove);
      document.addEventListener('mouseup', onMouseUp);
    },
    [containerRef, onBeforeDrag, onDragRatio, setUpperSplitRatio]
  );

  return (
    <div
      role="separator"
      aria-orientation="horizontal"
      aria-label={t('context_menu.panels')}
      className="group flex h-2 shrink-0 cursor-row-resize items-center justify-center"
      onMouseDown={onMouseDown}
      data-dragging={isDragging ? 'true' : undefined}
      data-testid={testId ?? (edge ? `right-panel-${edge}-reveal-handle` : 'right-panel-splitter')}
    >
      {/* A hairline that thickens on hover and while dragging; the 8 px hit area is the gap between cards. */}
      <div
        className={`w-12 rounded-full transition-all ${
          isDragging ? 'h-[3px] bg-bb-accent/70' : 'h-px bg-bb-border group-hover:h-[3px] group-hover:bg-bb-accent/70'
        }`}
      />
    </div>
  );
}
