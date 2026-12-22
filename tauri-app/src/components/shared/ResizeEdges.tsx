import type { MouseEvent as ReactMouseEvent } from 'react';
import type { ResizeEdge } from '../../utils/windowFrame';

// The strips straddle the window's edge, so they are easy to catch from outside
// without covering a scrollbar inside. Corners come last to win over the sides;
// the top right one is smaller, to leave the close button alone.
const EDGES: ReadonlyArray<[ResizeEdge, string]> = [
  ['n', '-top-1 left-2 right-2 h-1.5 cursor-ns-resize'],
  ['s', '-bottom-1 left-2 right-2 h-1.5 cursor-ns-resize'],
  ['w', '-left-1 bottom-2 top-2 w-1.5 cursor-ew-resize'],
  ['e', '-right-1 bottom-2 top-2 w-1.5 cursor-ew-resize'],
  ['nw', '-left-1 -top-1 h-3.5 w-3.5 cursor-nwse-resize'],
  ['ne', '-right-1 -top-1 h-2 w-2 cursor-nesw-resize'],
  ['sw', '-bottom-1 -left-1 h-3.5 w-3.5 cursor-nesw-resize'],
  ['se', '-bottom-1 -right-1 h-3.5 w-3.5 cursor-nwse-resize'],
];

/**
 * Invisible strips that resize a window from any side or corner. The parent
 * must be positioned and must not clip its overflow.
 */
export function ResizeEdges({
  testId,
  onResizeStart,
}: {
  testId?: string;
  onResizeStart: (edge: ResizeEdge, event: ReactMouseEvent<HTMLDivElement>) => void;
}) {
  return EDGES.map(([edge, className]) => (
    <div
      key={edge}
      className={`absolute ${className}`}
      data-testid={testId ? `${testId}-resize-${edge}` : undefined}
      onMouseDown={(event) => {
        if (event.button !== 0) return;
        event.preventDefault();
        event.stopPropagation();
        onResizeStart(edge, event);
      }}
    />
  ));
}
