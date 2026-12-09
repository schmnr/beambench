import { useEffect, useId, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ChevronRight, Wrench } from 'lucide-react';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService, type BslAreaSource } from '../../services/machineService';
import { useProjectStore } from '../../stores/projectStore';
import { useAppStore } from '../../stores/appStore';
import { lengthUnitLabel, mmToDisplay, roundDisplayLength } from '../../utils/lengthUnits';
import { speedMmMinToDisplay, speedUnitLabel } from '../../utils/speedUnits';
import { G3InputCheck } from './G3InputCheck';
import { BslUsbInspection } from './BslUsbInspection';
import { G3Result } from './G3Result';
import { G3_BTN, G3_CARD_TITLE, G3ResultsSlot } from './g3Ui';

const failure = (error: unknown) => localizeBackendMessage(backendErrorMessage(error));

type FrameAction = 'frame' | 'artwork' | 'stage';

/** Remembers whether the owner left the Service tools open. */
export const G3_TOOLS_OPEN_KEY = 'beambench.g3ServiceToolsOpen';
function storedOpen(): boolean {
  try {
    return localStorage.getItem(G3_TOOLS_OPEN_KEY) === '1';
  } catch {
    return false;
  }
}

function G3StopCheck({ ready }: { ready: boolean }) {
  const { t } = useTranslation();
  const [pending, setPending] = useState(false);
  const [message, setMessage] = useState('');
  async function check() {
    setPending(true);
    setMessage('');
    try {
      const result = await machineService.checkBslStop();
      if (result.outcome === 'finished') {
        setMessage(t('dialog.device_settings.g3_wait_finished'));
      } else if (result.first_busy_ms === null) {
        setMessage(t('dialog.device_settings.g3_wait_before_busy'));
      } else if (result.stop_to_idle_ms !== undefined) {
        setMessage(t('dialog.device_settings.g3_stop_to_idle', { ms: result.stop_to_idle_ms }));
      } else {
        setMessage(t('dialog.device_settings.g3_wait_stopped', { ms: result.elapsed_ms }));
      }
    } catch (error) {
      setMessage(failure(error));
    } finally {
      setPending(false);
    }
  }
  return <>
    <button type="button" disabled={!ready || pending} onClick={() => void check()} className={G3_BTN}>
      {t('dialog.device_settings.g3_wait_check')}
    </button>
    {(pending || message) && <G3Result title={t('dialog.device_settings.g3_tools_stop')}>
      <p role="status">{pending ? t('dialog.device_settings.g3_wait_pending') : message}</p>
    </G3Result>}
  </>;
}

function G3AxisReadback() {
  const { t, i18n } = useTranslation();
  const [reading, setReading] = useState<{ report: Awaited<ReturnType<typeof machineService.readBslAxes>>; time: Date } | null>(null);
  const [error, setError] = useState('');
  const [pending, setPending] = useState(false);
  async function read() {
    setPending(true);
    setReading(null);
    setError('');
    try {
      setReading({ report: await machineService.readBslAxes(), time: new Date() });
    } catch (e) {
      setError(failure(e));
    } finally {
      setPending(false);
    }
  }
  return <>
    <button type="button" disabled={pending} onClick={() => void read()} className={G3_BTN}>
      {t('dialog.device_settings.g3_read_axes')}
    </button>
    {(reading || error) && <G3Result title={t('dialog.device_settings.g3_read_axes')}>
      {reading && <div role="status">
        {reading.report.axes.map((axis, index) => <p key={index}>{t('dialog.device_settings.g3_axis_counter', {
          axis: index === reading.report.configured_z_axis ? `${index} (Z)` : String(index),
          pulses: axis.pulses_from_sdk_default.toLocaleString(i18n.language),
        })}</p>)}
        <time dateTime={reading.time.toISOString()} className="text-bb-text-muted">
          {t('dialog.device_settings.g3_last_read', { time: reading.time.toLocaleTimeString(i18n.language) })}
        </time>
      </div>}
      {error && <p role="alert" className="text-bb-warning-fg">{error}</p>}
    </G3Result>}
  </>;
}

/**
 * The G3 setup tools: readouts, practice runs and the Stop test. They sit in
 * one section that opens on request, and they all report in its Results list.
 */
export function G3BoardPanel({ hasBslProfile, connected, coverInputBit, stopCheck = false }: {
  hasBslProfile: boolean; connected: boolean; coverInputBit?: number | null;
  // Show the Stop test. It needs a connected board, and is disabled unless it is idle.
  stopCheck?: boolean;
}) {
  const { t, i18n } = useTranslation();
  const project = useProjectStore((state) => state.project);
  const displayUnit = useAppStore((state) => state.settings?.display_unit) ?? 'mm';
  const speedTimeUnit = useAppStore((state) => state.settings?.speed_time_unit);
  const [available, setAvailable] = useState(false);
  const [open, setOpen] = useState(storedOpen);
  const toggle = () => {
    setOpen(!open);
    try {
      localStorage.setItem(G3_TOOLS_OPEN_KEY, open ? '0' : '1');
    } catch {
      // The choice is simply not remembered.
    }
  };
  const [results, setResults] = useState<HTMLElement | null>(null);
  const [pending, setPending] = useState<FrameAction | 'stageArtwork' | null>(null);
  const [selection, setSelection] = useState<{ projectId: string; source: BslAreaSource } | null>(null);
  const areaSource = selection && selection.projectId === project?.metadata.project_id ? selection.source : null;
  const stageHint = useId();
  const [result, setResult] = useState<{
    project: typeof project;
    frame?: Awaited<ReturnType<typeof machineService.rehearseBslFrame>>;
    staged?: Awaited<ReturnType<typeof machineService.stageBslFrame>>;
    artwork?: Awaited<ReturnType<typeof machineService.rehearseBslArtwork>>;
    stagedGroup?: Awaited<ReturnType<typeof machineService.stageBslArtwork>>;
    error?: string;
  } | null>(null);
  useEffect(() => {
    let current = true;
    // Checks the local SDK installation only. A board read requires a click.
    void machineService.bslSdkAvailable().then(
      (value) => { if (current) setAvailable(value); },
      () => {},
    );
    return () => { current = false; };
  }, []);

  async function run(mode: FrameAction) {
    if (!project || pending) return;
    setPending(mode);
    setResult(null);
    try {
      if (mode === 'stage') {
        setResult({ project, staged: await machineService.stageBslFrame(project.metadata.project_id, areaSource) });
      } else if (mode === 'frame') {
        setResult({ project, frame: await machineService.rehearseBslFrame() });
      } else {
        setResult({ project, artwork: await machineService.rehearseBslArtwork() });
      }
    } catch (error) {
      setResult({ project, error: failure(error) });
    } finally {
      setPending(null);
    }
  }

  async function stageGroup(group: number) {
    if (!project || pending || !available || !connected || !reading?.artwork) return;
    const artwork = reading.artwork;
    setPending('stageArtwork');
    setResult({ project, artwork });
    try {
      const selected = artwork.groups[group - 1];
      const stagedGroup = await machineService.stageBslArtwork(project.metadata.project_id, group, selected.source_id, selected.focus);
      setResult({ project, artwork, stagedGroup });
    } catch (error) {
      setResult({ project, artwork, error: failure(error) });
    } finally {
      setPending(null);
    }
  }

  if (!available && !stopCheck && !(hasBslProfile && project)) return null;
  const reading = result?.project === project ? result : null;
  const frame = reading?.frame ?? reading?.staged?.frame;
  const number = new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 2 });
  const pulseTime = new Intl.NumberFormat(i18n.language, { maximumSignificantDigits: 4 });
  const formatOffset = (mm: number) => roundDisplayLength(mmToDisplay(mm, displayUnit), displayUnit)
    .toLocaleString(i18n.language, { maximumFractionDigits: 4 });
  const practiceTitle = t('dialog.device_settings.g3_tools_practice');
  const toolGroup = 'space-y-1.5 border-t border-bb-border pt-2';
  const toolRow = 'flex flex-wrap items-start gap-1.5';
  return <section className="rounded-md border border-bb-border bg-bb-surface text-xs" aria-label={t('dialog.device_settings.g3_service_tools')}>
    <button type="button" aria-expanded={open} onClick={toggle}
      className="flex w-full items-center gap-2 rounded-md px-2.5 py-2 text-left hover:bg-bb-hover">
      <Wrench size={14} aria-hidden className="shrink-0 text-bb-text-muted" />
      <span className="min-w-0 flex-1">
        <span className="block font-medium">{t('dialog.device_settings.g3_service_tools')}</span>
        <span className="block text-bb-text-muted">{t('dialog.device_settings.g3_service_tools_hint')}</span>
      </span>
      <ChevronRight size={14} aria-hidden className={`shrink-0 text-bb-text-muted transition-transform ${open ? 'rotate-90' : ''}`} />
    </button>
    <div hidden={!open} className="space-y-2 px-2.5 pb-2.5">
      <G3ResultsSlot.Provider value={results}>
        {(available || connected) && <div className={toolGroup}>
          <h4 className={G3_CARD_TITLE}>{t('dialog.device_settings.g3_tools_read')}</h4>
          <div className={toolRow}>
            {available && <BslUsbInspection hasSdk showDescriptors={false} />}
            {connected && <G3AxisReadback />}
            {connected && <G3InputCheck key={coverInputBit} coverInputBit={coverInputBit} />}
          </div>
        </div>}
        {project && <div className={toolGroup}>
          <h4 className={G3_CARD_TITLE}>{practiceTitle}</h4>
          <div className={toolRow}>
            <button type="button" disabled={!!pending} onClick={() => void run('frame')} className={G3_BTN}>
              {t('dialog.device_settings.g3_rehearse_frame')}
            </button>
            <button type="button" disabled={!!pending} onClick={() => void run('artwork')} className={G3_BTN}>
              {t('dialog.device_settings.g3_rehearse_artwork')}
            </button>
          </div>
          {available && <div className="space-y-1.5">
      <label className="flex flex-wrap items-center gap-2">
        {t('dialog.device_settings.g3_calibration_to_apply')}
        <select value={areaSource ?? ''} disabled={!!pending}
          className="min-w-0 rounded border border-bb-border bg-bb-surface-2 px-1.5 py-1 text-bb-text"
          onChange={(event) => {
            const source = event.currentTarget.value;
            setSelection(source === 'red' || source === 'blue' ? { projectId: project.metadata.project_id, source } : null);
            setResult(null);
          }}>
          <option value="">{t('dialog.device_settings.g3_keep_settings')}</option>
          <option value="red">{t('panels.color_palette.colors.red')}</option>
          <option value="blue">{t('panels.color_palette.colors.blue')}</option>
        </select>
      </label>
      <button type="button" disabled={!!pending} aria-busy={pending === 'stage'} aria-describedby={stageHint}
        onClick={() => void run('stage')} className={G3_BTN}>
        {t('dialog.device_settings.g3_stage_frame')}
      </button>
      <p id={stageHint} className="text-bb-text-muted">{t('dialog.device_settings.g3_stage_hint')}</p>
          </div>}
        </div>}
        {stopCheck && <div className={toolGroup}>
          <h4 className={G3_CARD_TITLE}>{t('dialog.device_settings.g3_tools_stop')}</h4>
          <div className={toolRow}><G3StopCheck ready={connected} /></div>
        </div>}
        {reading && (reading.staged || reading.artwork || reading.frame || reading.error) && <G3Result title={practiceTitle}>
    {reading?.staged && <div role="status"><p>{t('dialog.device_settings.g3_staged_frame', {
      width: number.format(reading.staged.frame.width_mm),
      height: number.format(reading.staged.frame.height_mm),
      slot: number.format(reading.staged.slot),
    })}</p>
      {reading.staged.applied_area_source && <dl className="flex flex-wrap gap-x-2">
        <dt>{t('dialog.device_settings.g3_applied_calibration')}</dt>
        <dd>{t(`panels.color_palette.colors.${reading.staged.applied_area_source}`)}</dd>
      </dl>}
    </div>}
    {reading?.artwork && <div role="status">
      {reading.artwork.groups.length === 0 && <p>{t('dialog.device_settings.g3_empty_artwork')}</p>}
      {reading.artwork.groups.map((group, i) => <div key={i}>
        <p>{t('dialog.device_settings.g3_artwork_group', {
          source: group.source_id, strokes: number.format(group.strokes), segments: number.format(group.segments),
        })}</p>
        {group.source_output && <p>{t('dialog.device_settings.g3_expected_source_output', {
          port: group.source_output.output_bit + 1, level: Number(group.source_output.value !== 0),
        })}</p>}
        {group.focus && <dl className="grid grid-cols-[auto_1fr] gap-x-2">
          <dt>{t('panels.sub_layer_stack.z_offset_mm')}</dt>
          <dd>{formatOffset(group.focus.z_offset_mm)} {lengthUnitLabel(displayUnit)}</dd>
          {group.focus.material_height_mm != null && <>
            <dt>{t('dialog.focus_test.material_height')}</dt>
            <dd>{formatOffset(group.focus.material_height_mm)} {lengthUnitLabel(displayUnit)}</dd>
          </>}
        </dl>}
        {group.estimated_pwm_high_us && <p>{t('dialog.device_settings.g3_pwm_high_time', {
          range: [...new Set(group.estimated_pwm_high_us.map(time => pulseTime.format(time)))].join('–'),
        })}</p>}
        {available && connected && <button type="button" disabled={!!pending} aria-describedby={stageHint}
          onClick={() => void stageGroup(i + 1)}
          className={G3_BTN}>
          {t('dialog.device_settings.g3_stage_group', { group: i + 1, source: group.source_id })}
        </button>}
        {reading.stagedGroup?.group === i + 1 && <p>{t('dialog.device_settings.g3_staged_group', {
          source: reading.stagedGroup.source_id, moves: number.format(reading.stagedGroup.mirror_moves),
          slot: reading.stagedGroup.slot,
        })}</p>}
      </div>)}
      {reading.artwork.warnings.map((warning, i) => <p key={i}>{warning.message}</p>)}
    </div>}
    {reading?.frame && <div role="status">
      {t('dialog.device_settings.g3_rehearsed_frame', {
        width: number.format(reading.frame.width_mm),
        height: number.format(reading.frame.height_mm),
        moves: reading.frame.mirror_move_count,
      })}
      {reading.frame.calibration && <p>{t('dialog.device_settings.g3_grid_verified', {
        red: number.format(reading.frame.calibration.red.work_area_mm),
        blue: number.format(reading.frame.calibration.blue.work_area_mm),
      })}</p>}
    </div>}
    {reading?.error && <p role="alert" className="text-bb-warning-fg">{reading.error}</p>}
    {frame && <dl className="[&>dd]:font-mono [&>dt]:mt-1 [&>dt]:text-bb-text-muted">
      <dt>{t('dialog.device_settings.g3_outline_center')}</dt>
      <dd>{`X ${formatOffset(frame.outline_center_mm.x)}, Y ${formatOffset(frame.outline_center_mm.y)} ${lengthUnitLabel(displayUnit)}`}</dd>
      <dt>{t('panels.machine.laser.frame_speed')}</dt>
      <dd>{number.format(speedMmMinToDisplay(frame.speed_mm_min, displayUnit, speedTimeUnit))} {speedUnitLabel(displayUnit, speedTimeUnit)}</dd>
    </dl>}
        </G3Result>}
      </G3ResultsSlot.Provider>
      <div className={toolGroup}>
        <h4 className={G3_CARD_TITLE}>{t('dialog.device_settings.g3_results')}</h4>
        <div ref={setResults} className="space-y-2 [&:not(:empty)+p]:hidden" data-testid="g3-results" />
        <p className="text-bb-text-muted">{t('dialog.device_settings.g3_results_empty')}</p>
      </div>
    </div>
  </section>;
}
