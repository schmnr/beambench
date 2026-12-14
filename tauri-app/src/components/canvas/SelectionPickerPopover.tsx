import { useEffect, useMemo, useRef, useState } from 'react';
import { Circle, Group, Image, PenTool, Shapes, Square, Type } from '../../icons';
import { useTranslation } from 'react-i18next';
import type { ProjectObject, Layer } from '../../types/project';
import { ColorDot } from '../shared/ColorDot';

/** Dot colour for an object whose layer is missing (unchanged from before). */
const FALLBACK_LAYER_COLOR = '#22d3ee';

/** Mockup `--accent-soft`: 0.14 in dark, 0.10 in light (as the shared context menu). */
const ACCENT_SOFT = "bg-bb-accent/[0.14] [html[data-theme='light']_&]:bg-bb-accent/10";

interface SelectionPickerPopoverProps {
  x: number;
  y: number;
  objectIds: string[];
  objects: ProjectObject[];
  layers: Layer[];
  viewportWidth: number;
  viewportHeight: number;
  onSelect: (objectId: string) => void;
  onClose: () => void;
}

function ObjectIcon({ object }: { object: ProjectObject }) {
  if (object.data.type === 'group') return <Group size={15} />;
  if (object.data.type === 'text') return <Type size={15} />;
  if (object.data.type === 'raster_image') return <Image size={15} />;
  if (object.data.type === 'vector_path') return <PenTool size={15} />;
  if (object.data.type === 'shape') {
    if (object.data.kind === 'ellipse') return <Circle size={15} />;
    if (object.data.kind === 'rectangle') return <Square size={15} />;
    return <Shapes size={15} />;
  }
  return <Shapes size={15} />;
}

export function SelectionPickerPopover({
  x,
  y,
  objectIds,
  objects,
  layers,
  viewportWidth,
  viewportHeight,
  onSelect,
  onClose,
}: SelectionPickerPopoverProps) {
  const { t } = useTranslation();
  const [activeIndex, setActiveIndex] = useState(0);
  const rootRef = useRef<HTMLDivElement>(null);
  const rows = useMemo(() => {
    const objectsById = new Map(objects.map((object) => [object.id, object]));
    const layersById = new Map(layers.map((layer) => [layer.id, layer]));
    return objectIds.flatMap((id) => {
      const object = objectsById.get(id);
      if (!object) return [];
      return [{ object, layer: layersById.get(object.layer_id) }];
    });
  }, [layers, objectIds, objects]);

  useEffect(() => {
    rootRef.current?.focus();
  }, []);

  useEffect(() => {
    const closeOnOutsidePointer = (event: PointerEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) onClose();
    };
    window.addEventListener('pointerdown', closeOnOutsidePointer, true);
    return () => window.removeEventListener('pointerdown', closeOnOutsidePointer, true);
  }, [onClose]);

  if (rows.length < 2) return null;

  return (
    <div
      ref={rootRef}
      role="listbox"
      aria-label={t('selection.overlap_title')}
      tabIndex={-1}
      className="absolute z-50 w-72 max-h-72 overflow-auto rounded-bb-panel bg-bb-surface-elevated p-1 text-bb-text shadow-bb-popover outline-none"
      style={{ left: Math.min(x + 10, Math.max(8, viewportWidth - 296)), top: Math.min(y + 10, Math.max(8, viewportHeight - 300)) }}
      onKeyDown={(event) => {
        if (event.key === 'ArrowDown') {
          event.preventDefault();
          setActiveIndex((current) => (current + 1) % rows.length);
        } else if (event.key === 'ArrowUp') {
          event.preventDefault();
          setActiveIndex((current) => (current - 1 + rows.length) % rows.length);
        } else if (event.key === 'Enter') {
          event.preventDefault();
          onSelect(rows[activeIndex].object.id);
        } else if (event.key === 'Escape') {
          event.preventDefault();
          onClose();
        }
      }}
    >
      <div className="px-2 pb-1 pt-1.5 text-label font-medium text-bb-text-muted">
        {t('selection.overlap_title')}
      </div>
      {rows.map(({ object, layer }, index) => (
        <button
          key={object.id}
          type="button"
          role="option"
          aria-selected={index === activeIndex}
          className={`flex w-full items-center gap-2 rounded-[6px] px-2 py-1 text-left transition-colors ${
            index === activeIndex ? `${ACCENT_SOFT} text-bb-text` : 'text-bb-text-soft'
          }`}
          onMouseEnter={() => setActiveIndex(index)}
          onClick={() => onSelect(object.id)}
        >
          <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-bb-control bg-bb-surface-2 text-bb-text-muted">
            <ObjectIcon object={object} />
          </span>
          <span className="min-w-0 flex-1">
            <span className="block truncate text-label font-medium">{object.name || t('selection.object')}</span>
            <span className="flex items-center gap-1.5 truncate text-hint text-bb-text-muted">
              <ColorDot color={layer?.color_tag || FALLBACK_LAYER_COLOR} size={8} />
              {layer?.name || t('selection.layer')}
            </span>
          </span>
          {index === 0 && <span className="shrink-0 text-hint text-bb-text-muted">{t('selection.topmost')}</span>}
        </button>
      ))}
      <div className="mx-1 mt-1 border-t border-bb-border px-1 pb-1 pt-1.5 text-hint text-bb-text-dim">
        {t('selection.overlap_hint')}
      </div>
    </div>
  );
}
