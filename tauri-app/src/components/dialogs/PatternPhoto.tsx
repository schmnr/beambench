import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { cameraFrameAssetUrl } from '../../services/cameraFrameAsset';
import type { CameraFrameHandle, PatternPixel } from '../../types/camera';
import { Button } from '../shared/Button';

const crosshairStrokes = ['#000', '#fff'];

interface Props {
  frame: CameraFrameHandle;
  pixels: PatternPixel[];
  centre?: PatternPixel;
  busy?: boolean;
  onPick?: (pixel: PatternPixel) => void;
}

/** The short and long arms distinguish the marks even in a mirrored picture. */
function ReferenceDiagram({ next }: { next: number }) {
  return (
    <svg aria-hidden="true" className="w-28 shrink-0" viewBox="0 0 100 100">
      {Array.from({ length: 9 }, (_, i) => {
        const number = [0, 1, 6].indexOf(i) + 1;
        return (
          <g key={i} transform={`translate(${18 + i % 3 * 32} ${18 + Math.floor(i / 3) * 32})`}
            className={number === next ? 'text-bb-accent' : number ? 'text-bb-text' : 'text-bb-control-border'}>
            <circle r="13" stroke="currentColor" fill="none" strokeWidth="1.5" />
            {number > 0 && <>
              <circle r="9" fill="currentColor" />
              <text textAnchor="middle" y="4" className="fill-bb-panel font-semibold">{number}</text>
            </>}
          </g>
        );
      })}
    </svg>
  );
}

/** Keep clicks and overlays in original camera pixels, independent of the saved warp. */
export function PatternPhoto({ frame, pixels, centre, busy, onPick }: Props) {
  const { t } = useTranslation();
  // Without a reliable grid centre, start with the whole photo and
  // let the first manual click provide the target for optional zoom.
  const [detail, setDetail] = useState(Boolean(centre));
  const [hover, setHover] = useState<PatternPixel | null>(null);
  const target = centre ?? pixels[0];
  useEffect(() => setHover(null), [frame.handle_id, detail, busy, pixels.length]);
  const { width_px: w, height_px: h } = frame;
  if (!(w > 0 && h > 0)) return null;
  const scale = target && detail ? 4 : 1;
  const width = w / scale;
  const height = h / scale;
  const left = Math.max(0, Math.min(w - width, (target?.[0] ?? 0) - width / 2));
  const top = Math.max(0, Math.min(h - height, (target?.[1] ?? 0) - height / 2));
  const next = Math.min(3, pixels.length + 1);
  function pixelAt(event: React.MouseEvent<HTMLButtonElement>): PatternPixel | null {
    const box = event.currentTarget.getBoundingClientRect();
    if (!box.width || !box.height) return null;
    const x = (event.clientX - box.left) / box.width;
    const y = (event.clientY - box.top) / box.height;
    return x >= 0 && x <= 1 && y >= 0 && y <= 1 ? [left + x * width, top + y * height] : null;
  }
  const inset = Math.min(width, height) * 0.34;
  const radius = inset / 8;
  const photo = (
    <svg viewBox={[left, top, width, height].join(' ')} className="block w-full rounded-bb-control" aria-hidden="true">
      <image href={cameraFrameAssetUrl(frame.file_path, frame.handle_id)} width={w} height={h} />
      {pixels.map(([x, y], i) => (
        <g key={i} transform={`translate(${x} ${y}) scale(${width / 500})`}>
          <circle r={onPick ? 5 : 1.7} className="fill-bb-accent stroke-black" strokeWidth="0.8" />
          {onPick && <text y="-9" textAnchor="middle" stroke="black" strokeWidth="3" paintOrder="stroke"
            className="fill-white font-semibold">{i + 1}</text>}
        </g>
      ))}
      {hover && onPick && !busy && pixels.length < 3 && (
        <svg x={hover[0] < left + width / 2 ? left + width - inset : left} y={top}
          width={inset} height={inset} pointerEvents="none" data-testid="camera-loupe"
          viewBox={[hover[0] - radius, hover[1] - radius, radius * 2, radius * 2].join(' ')}>
          <rect x={hover[0] - radius} y={hover[1] - radius} width={radius * 2} height={radius * 2} fill="#222" />
          <image href={cameraFrameAssetUrl(frame.file_path, frame.handle_id)} width={w} height={h} />
          <g transform={`translate(${hover[0]} ${hover[1]}) scale(${radius / 50})`} fill="none">
            {crosshairStrokes.map((stroke, i) => (
              <path key={stroke} stroke={stroke} strokeWidth={i ? 1 : 3}
                d="M-49 -49H49V49H-49Z M-22 0H-3 M3 0H22 M0 -22V-3 M0 3V22" />
            ))}
          </g>
        </svg>
      )}
    </svg>
  );
  const style = { width: `min(100%, ${38 * w / h}vh)` };
  if (!onPick) return <div style={style} className="mx-auto">{photo}</div>;
  return (
    <div className="flex flex-wrap items-center gap-4">
      <button type="button" className="cursor-crosshair p-0" style={style}
        aria-label={t('dialog.camera_alignment.point', { index: next })}
        disabled={busy || pixels.length === 3}
        onMouseMove={(event) => setHover(pixelAt(event))}
        onMouseLeave={() => setHover(null)}
        onClick={(event) => {
          if (!event.detail && !event.clientX && !event.clientY) return;
          const pixel = pixelAt(event);
          if (pixel) onPick(pixel);
        }}>
        {photo}
      </button>
      <div className="flex-1 min-w-40 space-y-2 text-bb-text">
        <ReferenceDiagram next={pixels.length + 1} />
        <p>{t('dialog.camera_alignment.mark_order')}</p>
        <p aria-live="polite" className="text-bb-accent">{t('dialog.camera_alignment.picked_progress', { picked: pixels.length, total: 3 })}</p>
        {target && (
          <Button onClick={() => setDetail(!detail)}>
            {t(detail ? 'status.zoom_out' : 'status.zoom_in')}
          </Button>
        )}
      </div>
    </div>
  );
}
