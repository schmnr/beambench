import { useId, type CSSProperties, type ReactElement } from 'react';
import { cameraToneTable, isNeutralCameraTone } from '../../canvas/cameraTone';
import { useCameraStore } from '../../stores/cameraStore';

/**
 * The Exposure and Shadows of the camera picture, for a picture or video on
 * the page. Put `defs` next to the element and `style` on it. The canvas
 * overlay applies the same curve to its own pixels.
 */
export function useCameraToneFilter(): { style: CSSProperties | undefined; defs: ReactElement | null } {
  const tone = useCameraStore((s) => s.overlayTone);
  const id = `bb-camera-tone-${useId().replace(/[^a-zA-Z0-9_-]/g, '')}`;
  if (isNeutralCameraTone(tone)) return { style: undefined, defs: null };
  const table = cameraToneTable(tone).map((value) => value.toFixed(4)).join(' ');
  return {
    style: { filter: `url(#${id})` },
    defs: (
      <svg aria-hidden="true" width="0" height="0" className="absolute">
        <filter id={id} colorInterpolationFilters="sRGB">
          <feComponentTransfer>
            <feFuncR type="table" tableValues={table} />
            <feFuncG type="table" tableValues={table} />
            <feFuncB type="table" tableValues={table} />
          </feComponentTransfer>
        </filter>
      </svg>
    ),
  };
}
