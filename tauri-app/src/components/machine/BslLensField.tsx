import { useEffect, useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { useAppStore } from '../../stores/appStore';
import { lengthUnitLabel, mmToDisplay, roundDisplayLength } from '../../utils/lengthUnits';
import type { Project } from '../../types/project';
import { BSL_CARD, BSL_CARD_TITLE, BSL_READOUT } from './bslUi';

const VIEW = 220;
const PAD = 10;
const SPAN = VIEW - 2 * PAD;

type Outline = { width_mm: number; height_mm: number; outline_center_mm: { x: number; y: number } };

/**
 * A map of the lens field with the job's outline where it will land. The
 * outline comes from the same calculation Frame uses, on this computer only:
 * nothing is read from or sent to the machine.
 */
export function BslLensField({ project, fieldWidthMm, fieldHeightMm, mirrorDistanceMm, children }: {
  project: Project; fieldWidthMm: number; fieldHeightMm: number;
  // Saved on the laser, not the project: cylinder correction bends the outline by it.
  mirrorDistanceMm?: number | null;
  // Frame controls, placed under the map.
  children?: ReactNode;
}) {
  const { t, i18n } = useTranslation();
  const displayUnit = useAppStore((state) => state.settings?.display_unit) ?? 'mm';
  const [plan, setPlan] = useState<{ project: Project; outline?: Outline; message?: string } | null>(null);
  useEffect(() => {
    let current = true;
    // Wait for edits to settle before asking for a new outline.
    const timer = setTimeout(() => {
      void (async () => {
        try {
          const outline = await machineService.rehearseBslFrame();
          if (current) setPlan({ project, outline });
        } catch (e) {
          if (current) setPlan({ project, message: localizeBackendMessage(backendErrorMessage(e)) });
        }
      })();
    }, 300);
    return () => { current = false; clearTimeout(timer); };
  }, [project, fieldWidthMm, fieldHeightMm, mirrorDistanceMm]);

  const outline = plan?.project === project ? plan.outline : undefined;
  const message = plan?.project === project ? plan.message : undefined;
  const scale = SPAN / Math.max(fieldWidthMm, fieldHeightMm);
  const fieldW = fieldWidthMm * scale;
  const fieldH = fieldHeightMm * scale;
  const cx = VIEW / 2;
  const cy = VIEW / 2;
  // A bottom-left workspace counts Y upward; a top-right workspace counts X leftward.
  // The map is drawn as the design is seen.
  const xSign = project.workspace.origin === 'top_right' ? -1 : 1;
  const ySign = project.workspace.origin === 'bottom_left' ? -1 : 1;
  const lines: number[] = [];
  for (let mm = 10; mm < Math.max(fieldWidthMm, fieldHeightMm) / 2; mm += 10) lines.push(mm * scale);
  const length = (mm: number) => roundDisplayLength(mmToDisplay(mm, displayUnit), displayUnit)
    .toLocaleString(i18n.language, { maximumFractionDigits: 2 });
  const unit = lengthUnitLabel(displayUnit);
  const job = outline && {
    x: cx + xSign * outline.outline_center_mm.x * scale - (outline.width_mm * scale) / 2,
    y: cy + ySign * outline.outline_center_mm.y * scale - (outline.height_mm * scale) / 2,
    w: Math.max(outline.width_mm * scale, 1.5),
    h: Math.max(outline.height_mm * scale, 1.5),
  };
  return <section className={BSL_CARD} aria-label={t('panels.machine.laser.frame')}>
    <div className="flex items-baseline justify-between gap-2">
      <h3 className={BSL_CARD_TITLE}>{t('panels.machine.laser.frame')}</h3>
      <span className="text-bb-text-muted">
        {t('dialog.device_settings.bsl_lens_field')}{' '}
        <span className="font-mono tabular-nums">{`${length(fieldWidthMm)} × ${length(fieldHeightMm)} ${unit}`}</span>
      </span>
    </div>
    <svg viewBox={`0 0 ${VIEW} ${VIEW}`} role="img" aria-label={t('dialog.device_settings.bsl_lens_field')}
      className="mx-auto block aspect-square w-full max-w-[240px]" data-testid="bsl-lens-field-map">
      <rect x={cx - fieldW / 2} y={cy - fieldH / 2} width={fieldW} height={fieldH} rx={3}
        className="fill-bb-panel stroke-bb-control-border" strokeWidth={1} />
      <g className="stroke-bb-border" strokeWidth={0.5}>
        {lines.flatMap(offset => [-offset, offset]).map(offset => <g key={offset}>
          {Math.abs(offset) < fieldW / 2 && <line x1={cx + offset} x2={cx + offset} y1={cy - fieldH / 2} y2={cy + fieldH / 2} />}
          {Math.abs(offset) < fieldH / 2 && <line y1={cy + offset} y2={cy + offset} x1={cx - fieldW / 2} x2={cx + fieldW / 2} />}
        </g>)}
      </g>
      <g className="stroke-bb-text-muted" strokeWidth={0.75} opacity={0.7}>
        <line x1={cx} x2={cx} y1={cy - fieldH / 2} y2={cy + fieldH / 2} strokeDasharray="2 3" />
        <line y1={cy} y2={cy} x1={cx - fieldW / 2} x2={cx + fieldW / 2} strokeDasharray="2 3" />
        <circle cx={cx} cy={cy} r={3} fill="none" />
      </g>
      {job && <g data-testid="bsl-lens-field-job">
        <rect x={job.x} y={job.y} width={job.w} height={job.h} className="fill-bb-accent/15 stroke-bb-accent" strokeWidth={1.25} />
        <circle cx={job.x + job.w / 2} cy={job.y + job.h / 2} r={1.5} className="fill-bb-accent" />
      </g>}
    </svg>
    {outline && <dl className="grid grid-cols-[auto_1fr] items-baseline gap-x-3 gap-y-0.5">
      <dt className="text-bb-text-muted">{t('dialog.device_settings.bsl_job_size')}</dt>
      <dd className={`${BSL_READOUT} text-right`}>{`${length(outline.width_mm)} × ${length(outline.height_mm)} ${unit}`}</dd>
      <dt className="text-bb-text-muted">{t('dialog.device_settings.bsl_job_center')}</dt>
      <dd className={`${BSL_READOUT} text-right`}>{`X ${length(outline.outline_center_mm.x)}  Y ${length(outline.outline_center_mm.y)} ${unit}`}</dd>
    </dl>}
    {message && <p role="status" className="text-bb-text-muted">{message}</p>}
    {children && <div className="flex flex-wrap items-center justify-center gap-1.5">{children}</div>}
  </section>;
}
