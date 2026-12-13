import { useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Scan, Square } from '../../icons';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { Button } from '../shared/Button';
import { Tooltip } from '../shared/Tooltip';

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
  // Around the job's bounds, or stretched tight around its shapes.
  const [mode, setMode] = useState<'rectangular' | 'rubber_band'>('rectangular');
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
  const modeWord = t(mode === 'rectangular' ? 'panels.machine.laser.frame_mode_rect' : 'panels.machine.laser.frame_mode_hull');
  const modeTitle = t(mode === 'rectangular' ? 'panels.machine.laser.rectangular_frame' : 'panels.machine.laser.rubber_band_frame');
  return <>
    <Button tone="primary" fill wrap disabled={!ready && !framing}
      icon={framing ? <Square size={14} aria-hidden /> : <Scan size={14} aria-hidden />}
      onClick={() => { if (framing) void stop(t('panels.machine.laser.framing_stopped')).catch(fail); else void preview(); }}>
      {framing ? t('panels.machine.laser.finish_framing') : t('panels.machine.laser.frame')}
    </Button>
    <Tooltip label={modeTitle}>
      <Button data-testid="g3-frame-mode-toggle" tone={mode === 'rubber_band' ? 'tint' : 'default'} disabled={framing}
        aria-pressed={mode === 'rubber_band'} aria-label={`${modeWord}: ${modeTitle}`}
        onClick={() => setMode(mode === 'rectangular' ? 'rubber_band' : 'rectangular')}>
        {modeWord}
      </Button>
    </Tooltip>
    {error && <p role="alert" className="order-last basis-full text-bb-warning-fg">{error}</p>}
  </>;
}
