import { useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Scan, Square } from '../../icons';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import type { FrameMode } from '../../types/machine';
import { Button } from '../shared/Button';
import { SegmentedControl } from '../shared/SegmentedControl';
import { Tooltip } from '../shared/Tooltip';

// Around the job's bounds, stretched tight around its shapes, or along the
// real edges of each shape.
const SHAPES: ReadonlyArray<{ value: FrameMode; word: string; title: string }> = [
  { value: 'rectangular', word: 'panels.machine.laser.frame_mode_rect', title: 'panels.machine.laser.rectangular_frame' },
  { value: 'rubber_band', word: 'panels.machine.laser.frame_mode_hull', title: 'panels.machine.laser.rubber_band_frame' },
  { value: 'contour', word: 'panels.machine.laser.frame_mode_trace', title: 'panels.machine.laser.trace_frame' },
];

interface G3FramePreviewProps {
  projectId: string;
  ready: boolean;
  // A method signature: an arrow type before the return type reads as
  // untranslated text to the translation guard.
  stop(sentMessage?: string): Promise<void>;
}

export function G3FramePreview({ projectId, ready, stop }: G3FramePreviewProps) {
  const { t } = useTranslation();
  const inFlight = useRef(false);
  const [framing, setFraming] = useState(false);
  const [mode, setMode] = useState<FrameMode>('rectangular');
  const [error, setError] = useState('');
  const fail = (e: unknown) => setError(localizeBackendMessage(backendErrorMessage(e)));
  async function preview() {
    if (inFlight.current || !ready) return;
    inFlight.current = true;
    setError('');
    setFraming(true);
    try {
      await machineService.previewG3Frame(projectId, mode);
    } catch (e) {
      fail(e);
    } finally {
      inFlight.current = false;
      setFraming(false);
    }
  }
  return <>
    <Button fill wrap disabled={!ready && !framing}
      icon={framing ? <Square size={14} aria-hidden /> : <Scan size={14} aria-hidden />}
      onClick={() => { if (framing) void stop(t('panels.machine.laser.framing_stopped')).catch(fail); else void preview(); }}>
      {framing ? t('panels.machine.laser.finish_framing') : t('panels.machine.laser.frame')}
    </Button>
    <div data-testid="g3-frame-mode-toggle" className="shrink-0">
      <SegmentedControl label={t('panels.machine.laser.frame_mode')} value={mode} onChange={setMode} disabled={framing}
        options={SHAPES.map(({ value, word, title }) => ({
          value,
          label: <Tooltip label={t(title)}><span>{t(word)}</span></Tooltip>,
        }))} />
    </div>
    {error && <p role="alert" className="order-last basis-full text-bb-warning-fg">{error}</p>}
  </>;
}
