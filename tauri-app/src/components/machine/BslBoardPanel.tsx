import { useSpeedTimeUnit } from '../../hooks/useSpeedTimeUnit';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Tooltip } from '../shared/Tooltip';
import { ChevronRight, Frame, Route, Ruler, Wrench } from '../../icons';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
import { useRemoteHostStore } from '../../stores/remoteHostStore';
import { useProjectStore } from '../../stores/projectStore';
import { useAppStore } from '../../stores/appStore';
import { lengthUnitLabel, mmToDisplay, roundDisplayLength } from '../../utils/lengthUnits';
import { speedMmMinToDisplay, speedUnitLabel } from '../../utils/speedUnits';
import { BslInputCheck } from './BslInputCheck';
import { BslUsbInspection } from './BslUsbInspection';
import { BslResult } from './BslResult';
import { ToolButton } from '../shared/ToolButton';
import { Button } from '../shared/Button';
import { BSL_CARD_TITLE, BslResultsSlot, useBslAccess } from './bslUi';

const failure = (error: unknown) => localizeBackendMessage(backendErrorMessage(error));

type FrameAction = 'frame' | 'artwork';
const FRAME_ACTION: FrameAction = 'frame';
const ARTWORK_ACTION: FrameAction = 'artwork';

/** Remembers whether the owner left the Service tools open. */
export const BSL_TOOLS_OPEN_KEY = 'beambench.g3ServiceToolsOpen';
function storedOpen(): boolean {
  try {
    return localStorage.getItem(BSL_TOOLS_OPEN_KEY) === '1';
  } catch {
    return false;
  }
}

function BslStopCheck({ disabled }: { disabled: boolean }) {
  const { t } = useTranslation();
  const [pending, setPending] = useState(false);
  const [message, setMessage] = useState('');
  async function check() {
    setPending(true);
    setMessage('');
    try {
      const result = await machineService.checkBslStop();
      if (result.outcome === 'finished') {
        setMessage(t('dialog.device_settings.bsl_wait_finished'));
      } else if (result.first_busy_ms === null) {
        setMessage(t('dialog.device_settings.bsl_wait_before_busy'));
      } else if (result.stop_to_idle_ms !== undefined) {
        setMessage(t('dialog.device_settings.bsl_stop_to_idle', { ms: result.stop_to_idle_ms }));
      } else {
        setMessage(t('dialog.device_settings.bsl_wait_stopped', { ms: result.elapsed_ms }));
      }
    } catch (error) {
      setMessage(failure(error));
    } finally {
      setPending(false);
    }
  }
  return <>
    <Button wrap disabled={disabled || pending} onClick={() => void check()}>
      {t('dialog.device_settings.bsl_wait_check')}
    </Button>
    {(pending || message) && <BslResult title={t('dialog.device_settings.bsl_tools_stop')}>
      <p role="status">{pending ? t('dialog.device_settings.bsl_wait_pending') : message}</p>
    </BslResult>}
  </>;
}

function BslAxisReadback() {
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
    <ToolButton label={t('dialog.device_settings.bsl_read_axes')} icon={<Ruler size={16} aria-hidden />}
      disabled={pending} onClick={() => void read()} />
    {(reading || error) && <BslResult title={t('dialog.device_settings.bsl_read_axes')}>
      {reading && <div role="status">
        {reading.report.axes.map((axis, index) => <p key={index}>{t('dialog.device_settings.bsl_axis_counter', {
          axis: index === reading.report.configured_z_axis ? `${index} (Z)` : String(index),
          pulses: axis.pulses_from_sdk_default.toLocaleString(i18n.language),
        })}</p>)}
        <time dateTime={reading.time.toISOString()} className="text-bb-text-muted">
          {t('dialog.device_settings.bsl_last_read', { time: reading.time.toLocaleTimeString(i18n.language) })}
        </time>
      </div>}
      {error && <p role="alert" className="text-bb-warning-fg">{error}</p>}
    </BslResult>}
  </>;
}

/** Mounted only in Connection Diagnostics in development builds. */
export function BslDeveloperTools() {
  const profile = useMachineStore((s) => s.profiles.find((p) => p.id === s.activeProfileId));
  const remote = useRemoteHostStore((s) => s.enabled);
  const session = useMachineStore((s) => s.sessionState);
  const bsl = useMachineStore((s) => s.runtimeControllerModel === 'bsl');
  const alarm = useMachineStore((s) => s.machineStatus?.run_state === 'alarm');
  const connected = bsl && session === 'ready';
  if (remote || (!bsl && session !== 'disconnected')) return null;
  // The timed test itself changes session state. Hide unavailable tools
  // without discarding the pending request or its result.
  return <BslBoardPanel key={profile?.id} connected={connected && !alarm} inactive={alarm || (!connected && session !== 'disconnected')}
    hasBslProfile={profile?.firmware_type.toLowerCase() === 'bsl' && !!profile.galvo} />;
}

export function BslBoardPanel({ hasBslProfile, connected, inactive = false }: {
  inactive?: boolean;
  hasBslProfile: boolean; connected: boolean;
}) {
  const { t, i18n } = useTranslation();
  const project = useProjectStore((state) => state.project);
  const displayUnit = useAppStore((state) => state.settings?.display_unit) ?? 'mm';
  const speedTimeUnit = useSpeedTimeUnit();
  const { status: canRead } = useBslAccess();
  const [open, setOpen] = useState(storedOpen);
  const toggle = () => {
    setOpen(!open);
    try {
      localStorage.setItem(BSL_TOOLS_OPEN_KEY, open ? '0' : '1');
    } catch {
      // The choice is simply not remembered.
    }
  };
  const [results, setResults] = useState<HTMLElement | null>(null);
  const [pending, setPending] = useState<FrameAction | null>(null);
  const [result, setResult] = useState<{
    project: typeof project;
    frame?: Awaited<ReturnType<typeof machineService.rehearseBslFrame>>;
    artwork?: Awaited<ReturnType<typeof machineService.rehearseBslArtwork>>;
    error?: string;
  } | null>(null);
  async function run(mode: FrameAction) {
    if (!project || pending) return;
    setPending(mode);
    setResult(null);
    try {
      if (mode === 'frame') {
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

  if (!inactive && !canRead && !connected && !(hasBslProfile && project)) return null;
  const reading = result?.project === project ? result : null;
  const frame = reading?.frame;
  const number = new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 2 });
  const pulseTime = new Intl.NumberFormat(i18n.language, { maximumSignificantDigits: 4 });
  const formatOffset = (mm: number) => roundDisplayLength(mmToDisplay(mm, displayUnit), displayUnit)
    .toLocaleString(i18n.language, { maximumFractionDigits: 4 });
  const practiceTitle = t('dialog.device_settings.bsl_tools_practice');
  const toolGroup = 'space-y-1.5 border-t border-bb-border pt-2';
  const toolRow = 'flex flex-wrap items-center justify-center gap-1.5';
  return <section hidden={inactive} className="rounded-bb-panel bg-bb-panel text-label shadow-bb-panel" aria-label={t('dialog.device_settings.bsl_service_tools')}>
    <Tooltip label={t('dialog.device_settings.bsl_service_tools_hint')}>
      <button type="button" aria-expanded={open} onClick={toggle}
        className="flex w-full items-center gap-2 rounded-bb-panel px-2.5 py-2 text-left hover:bg-bb-hover">
        <Wrench size={14} aria-hidden className="shrink-0 text-bb-text-muted" />
        <span className="min-w-0 flex-1 font-medium text-bb-text">{t('dialog.device_settings.bsl_service_tools')}</span>
        <ChevronRight size={14} aria-hidden className={`shrink-0 text-bb-text-muted transition-transform ${open ? 'rotate-90' : ''}`} />
      </button>
    </Tooltip>
    <div hidden={!open} className="space-y-2 px-2.5 pb-2.5">
      <BslResultsSlot.Provider value={results}>
        {(canRead || connected) && <div className={toolGroup}>
          <h4 className={BSL_CARD_TITLE}>{t('dialog.device_settings.bsl_tools_read')}</h4>
          <div className={toolRow}>
            {canRead && <BslUsbInspection hasSdk showDescriptors={false} />}
            {connected && <BslAxisReadback />}
            {connected && <BslInputCheck diagnostics />}
          </div>
        </div>}
        {project && <div className={toolGroup}>
          <h4 className={BSL_CARD_TITLE}>{practiceTitle}</h4>
          <div className={toolRow}>
            <ToolButton label={t('dialog.device_settings.bsl_rehearse_frame')} icon={<Frame size={16} aria-hidden />}
              disabled={!!pending} onClick={() => void run(FRAME_ACTION)} />
            <ToolButton label={t('dialog.device_settings.bsl_rehearse_artwork')} icon={<Route size={16} aria-hidden />}
              disabled={!!pending} onClick={() => void run(ARTWORK_ACTION)} />
          </div>
        </div>}
        {(connected || inactive) && <div className={toolGroup}>
          <h4 className={BSL_CARD_TITLE}>{t('dialog.device_settings.bsl_tools_stop')}</h4>
          <div className={toolRow}><BslStopCheck disabled={!connected} /></div>
        </div>}
        {reading && (reading.artwork || reading.frame || reading.error) && <BslResult title={practiceTitle}>
    {reading?.artwork && <div role="status">
      {reading.artwork.groups.length === 0 && <p>{t('dialog.device_settings.bsl_empty_artwork')}</p>}
      {reading.artwork.groups.map((group, i) => <div key={i}>
        <p>{t('dialog.device_settings.bsl_artwork_group', {
          source: group.source_id, strokes: number.format(group.strokes), segments: number.format(group.segments),
        })}</p>
        {group.source_output && <p>{t('dialog.device_settings.bsl_expected_source_output', {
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
        {group.estimated_pwm_high_us && <p>{t('dialog.device_settings.bsl_pwm_high_time', {
          range: [...new Set(group.estimated_pwm_high_us.map(time => pulseTime.format(time)))].join('–'),
        })}</p>}
      </div>)}
      {reading.artwork.warnings.map((warning, i) => <p key={i}>{warning.message}</p>)}
    </div>}
    {reading?.frame && <div role="status">
      {t('dialog.device_settings.bsl_rehearsed_frame', {
        width: number.format(reading.frame.width_mm),
        height: number.format(reading.frame.height_mm),
        moves: reading.frame.mirror_move_count,
      })}
      {reading.frame.calibration?.red && reading.frame.calibration.blue && <p>{t('dialog.device_settings.bsl_grid_verified', {
        red: number.format(reading.frame.calibration.red.work_area_mm),
        blue: number.format(reading.frame.calibration.blue.work_area_mm),
      })}</p>}
    </div>}
    {reading?.error && <p role="alert" className="text-bb-warning-fg">{reading.error}</p>}
    {frame && <dl className="[&>dd]:font-mono [&>dt]:mt-1 [&>dt]:text-bb-text-muted">
      <dt>{t('dialog.device_settings.bsl_outline_center')}</dt>
      <dd>{`X ${formatOffset(frame.outline_center_mm.x)}, Y ${formatOffset(frame.outline_center_mm.y)} ${lengthUnitLabel(displayUnit)}`}</dd>
      <dt>{t('panels.machine.laser.frame_speed')}</dt>
      <dd>{number.format(speedMmMinToDisplay(frame.speed_mm_min, displayUnit, speedTimeUnit))} {speedUnitLabel(displayUnit, speedTimeUnit)}</dd>
    </dl>}
        </BslResult>}
      </BslResultsSlot.Provider>
      <div className={toolGroup}>
        <h4 className={BSL_CARD_TITLE}>{t('dialog.device_settings.bsl_results')}</h4>
        <div ref={setResults} className="space-y-2 [&:not(:empty)+p]:hidden" data-testid="bsl-results" />
        <p className="text-bb-text-muted">{t('dialog.device_settings.bsl_results_empty')}</p>
      </div>
    </div>
  </section>;
}
