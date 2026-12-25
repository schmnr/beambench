import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Crosshair, Scan, Square } from '../../icons';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { startPointerFrame, useMachineStore } from '../../stores/machineStore';
import type { FrameMode } from '../../types/machine';
import { Button } from '../shared/Button';
import { SegmentedControl } from '../shared/SegmentedControl';
import { Toggle } from '../shared/Toggle';
import { FrameShapeRow } from './FrameShapeRow';
import { Tooltip } from '../shared/Tooltip';

// Around the job's bounds, stretched tight around its shapes, or along the
// real edges of each shape.
const SHAPES: ReadonlyArray<{ value: FrameMode; word: string; title: string }> = [
  { value: 'rectangular', word: 'panels.machine.laser.frame_mode_rect', title: 'panels.machine.laser.rectangular_frame' },
  { value: 'rubber_band', word: 'panels.machine.laser.frame_mode_hull', title: 'panels.machine.laser.rubber_band_frame' },
  { value: 'contour', word: 'panels.machine.laser.frame_mode_trace', title: 'panels.machine.laser.trace_frame' },
];

interface BslFramePreviewProps {
  projectId: string;
  ready: boolean;
  hasArtwork?: boolean;
  // A method signature: an arrow type before the return type reads as
  // untranslated text to the translation guard.
  stop(sentMessage?: string): Promise<void>;
}

export function BslFramePreview({
  projectId,
  ready,
  hasArtwork = false,
  stop,
}: BslFramePreviewProps) {
  const { t } = useTranslation();
  // The frame and its shape live in the store: the frame keeps running, and
  // keeps following the artwork, while this panel is closed.
  const framing = useMachineStore((s) => s.bslFrame !== null);
  const crosshairFraming = useMachineStore((s) => s.bslFrame?.pointer === 'crosshair');
  const artworkFrame = useMachineStore((s) => s.bslFrame && !s.bslFrame.pointer);
  const mode = useMachineStore((s) => s.frameMode);
  const setMode = useMachineStore((s) => s.setFrameMode);
  const startFrame = useMachineStore((s) => s.startBslFrame);
  const notice = useMachineStore((s) => s.frameNotice);
  const selectedOnly = useMachineStore((s) => s.frameSelectedOnly);
  const setSelectedOnly = useMachineStore((s) => s.setFrameSelectedOnly);
  const [crosshairBusy, setCrosshairBusy] = useState(false);
  const [error, setError] = useState('');
  const fail = (e: unknown) => setError(localizeBackendMessage(backendErrorMessage(e)));
  const startError = useMachineStore((s) => s.bslFrameError);

  function preview() {
    if (framing || crosshairFraming || !ready) return;
    setError('');
    void startFrame(projectId);
  }

  async function toggleCrosshair() {
    if (crosshairBusy) return;
    setError('');
    if (crosshairFraming) {
      setCrosshairBusy(true);
      try {
        await stop(t('panels.machine.laser.framing_stopped'));
      } catch (e) {
        fail(e);
      } finally {
        setCrosshairBusy(false);
      }
      return;
    }
    if (framing || !ready) return;
    setCrosshairBusy(true);
    try {
      await startPointerFrame('crosshair', () =>
        machineService.galvoFrameCenterCrosshair(hasArtwork ? 'job_center' : 'field_center'),
      );
    } catch (e) {
      fail(e);
    } finally {
      setCrosshairBusy(false);
    }
  }

  const anyFraming = framing || crosshairFraming;
  const crosshairHint = hasArtwork
    ? t('panels.machine.laser.frame_crosshair_job_hint')
    : t('panels.machine.laser.frame_crosshair_field_hint');

  return <>
    <div className="flex flex-wrap justify-end gap-1.5">
      <Tooltip label={crosshairHint}>
        <div>
          <Button
            size="compact"
            tone={crosshairFraming ? 'tint' : 'default'}
            data-testid="galvo-crosshair-frame-button"
            icon={crosshairFraming ? <Square size={14} aria-hidden /> : <Crosshair size={14} aria-hidden />}
            disabled={crosshairBusy || (!crosshairFraming && (!ready || framing))}
            onClick={() => void toggleCrosshair()}
          >
            {crosshairFraming
              ? t('panels.machine.laser.stop_crosshair')
              : t('panels.machine.laser.frame_crosshair')}
          </Button>
        </div>
      </Tooltip>
      <Button wrap disabled={!ready && !anyFraming}
        icon={anyFraming ? <Square size={14} aria-hidden /> : <Scan size={14} aria-hidden />}
        onClick={() => {
          if (anyFraming) {
            void stop(t('panels.machine.laser.framing_stopped')).catch(fail);
          } else {
            preview();
          }
        }}>
        {anyFraming ? t('panels.machine.laser.finish_framing') : t('panels.machine.laser.frame')}
      </Button>
    </div>
    <FrameShapeRow testId="bsl-frame-mode-toggle">
      <SegmentedControl label={t('panels.machine.laser.frame_mode')} value={mode} onChange={setMode}
        options={SHAPES.map(({ value, word, title }) => ({
          value,
          label: <Tooltip label={t(title)}><span>{t(word)}</span></Tooltip>,
        }))} />
    </FrameShapeRow>
    <Tooltip label={t('panels.machine.laser.frame_selection_only_hint')}>
      <div>
        <Toggle asSwitch label={t('panels.machine.laser.frame_selection_only')} testId="bsl-frame-selection-toggle"
          checked={selectedOnly} onChange={setSelectedOnly} />
      </div>
    </Tooltip>
    {artworkFrame && (
      <p
        role="status"
        data-testid="galvo-live-frame-hint"
        className="m-0 text-hint text-bb-text-muted"
      >
        {t('panels.machine.laser.galvo_live_frame_hint')}
      </p>
    )}
    {(error || startError || notice) && (
      <p role="alert" className="text-bb-warning-fg">{error || startError || notice}</p>
    )}
  </>;
}
