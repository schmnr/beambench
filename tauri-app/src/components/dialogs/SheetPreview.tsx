import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { projectSheets, type SheetMode } from '../../canvas/sheetPreview';
import { displayLineInterval, lengthUnitLabel, type DisplayUnit } from '../../utils/lengthUnits';
import type { PreviewData } from '../../types/preview';
import { Button } from '../shared/Button';
import { rangeTrackBackground } from '../shared/RangeInput';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';

export function SheetPreview({
  data,
  colors,
  displayUnit,
  onClose,
}: {
  data: PreviewData;
  colors: string[];
  displayUnit: DisplayUnit;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [mode, setMode] = useState<SheetMode>('stacked');
  const [azimuth, setAzimuth] = useState(30);
  const [bend, setBend] = useState(90);
  const [gap, setGap] = useState(12);
  const scene = useMemo(
    () => projectSheets(data, { mode, azimuth, gap, bend }),
    [data, mode, azimuth, gap, bend],
  );
  const modes = ['stacked', 'upright', 'bent'] as const;
  const controls = [
    ['azimuth', azimuth, setAzimuth, -180, 180, '°'],
    ['gap', gap, setGap, 0, 100, lengthUnitLabel(displayUnit)],
    ['bend', bend, setBend, -150, 150, '°'],
  ] as const;
  return (
    <MovableResizableDialogFrame
      title={t('dialog.preview.sheets')}
      titleId="sheet-preview-title"
      testId="sheet-preview"
      initialWidth={820}
      initialHeight={620}
      minWidth={410}
      minHeight={360}
      onRequestClose={onClose}
    >
      <div className="flex flex-1 min-h-0 flex-col gap-3 p-4 text-label text-bb-text">
        <div className="flex gap-2 flex-wrap">
          {modes.map((value) => (
            <Button
              key={value}
              tone={mode === value ? 'tint' : 'default'}
              aria-pressed={mode === value}
              onClick={() => setMode(value)}
            >
              {t('dialog.preview.' + value)}
            </Button>
          ))}
        </div>
        {typeof scene === 'string' ? (
          <p role="status">{t('dialog.preview.' + scene)}</p>
        ) : (
          <svg
            className="w-full min-h-0 flex-1 rounded-bb-panel bg-bb-bg"
            viewBox={scene.viewBox}
            role="img"
            aria-label={t('dialog.preview.sheets')}
          >
            {scene.sheets.map((sheet) => (
              <g key={sheet.index}>
                <path
                  d={sheet.outline}
                  fill="#d6b582"
                  fillOpacity={0.52}
                  stroke="#a47b4d"
                  vectorEffect="non-scaling-stroke"
                />
                <path
                  d={sheet.artwork}
                  fill="none"
                  stroke={colors[sheet.index] ?? 'currentColor'}
                  strokeWidth={1.5}
                  vectorEffect="non-scaling-stroke"
                />
              </g>
            ))}
          </svg>
        )}
        <div className="flex flex-wrap gap-3">
          {controls.map(
            ([id, value, change, min, max, unit]) =>
              (id !== 'bend' || mode === 'bent') &&
              (id !== 'gap' || (typeof scene !== 'string' && scene.sheets.length > 1)) && (
                <label key={id} className="flex min-w-28 flex-1 flex-col gap-1">
                  <span>
                    {t('dialog.preview.' + id)} ·{' '}
                    {id === 'gap' ? displayLineInterval(value, displayUnit) : value}
                    {unit}
                  </span>
                  <input type="range"
                    className="bb-range w-full"
                    style={{ background: rangeTrackBackground(value, min, max) }}
                    min={min}
                    max={max}
                    value={value}
                    onChange={(e) => change(Number(e.target.value))}
                  />
                </label>
              ),
          )}
        </div>
        <p className="text-hint text-bb-text-muted">{t('dialog.preview.sheet_help')}</p>
      </div>
    </MovableResizableDialogFrame>
  );
}
