import { useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Scan, Square } from 'lucide-react';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { G3_BTN, G3_PRIMARY_BTN } from './g3Ui';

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
  return <>
    <button type="button" disabled={!ready && !framing} className={`${G3_PRIMARY_BTN} flex-1`}
      onClick={() => { if (framing) void stop(t('panels.machine.laser.framing_stopped')).catch(fail); else void preview(); }}>
      {framing ? <Square size={14} aria-hidden /> : <Scan size={14} aria-hidden />}
      {framing ? t('panels.machine.laser.finish_framing') : t('panels.machine.laser.frame')}
    </button>
    <button type="button" data-testid="g3-frame-mode-toggle" disabled={framing} aria-pressed={mode === 'rubber_band'}
      className={mode === 'rubber_band' ? `${G3_BTN} border-bb-accent bg-bb-accent text-bb-on-accent hover:bg-bb-accent-hover` : G3_BTN}
      title={t(mode === 'rectangular' ? 'panels.machine.laser.rectangular_frame' : 'panels.machine.laser.rubber_band_frame')}
      onClick={() => setMode(mode === 'rectangular' ? 'rubber_band' : 'rectangular')}>
      {t(mode === 'rectangular' ? 'panels.machine.laser.frame_mode_rect' : 'panels.machine.laser.frame_mode_hull')}
    </button>
    {error && <p role="alert" className="order-last basis-full text-bb-warning-fg">{error}</p>}
  </>;
}
