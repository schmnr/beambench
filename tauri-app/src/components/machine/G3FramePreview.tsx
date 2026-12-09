import { useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Scan, Square } from 'lucide-react';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { G3_PRIMARY_BTN } from './g3Ui';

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
  const [error, setError] = useState('');
  const fail = (e: unknown) => setError(localizeBackendMessage(backendErrorMessage(e)));
  async function preview() {
    if (inFlight.current || !ready) return;
    inFlight.current = true;
    setError('');
    setFraming(true);
    try {
      await machineService.previewG3Frame(projectId);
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
    {error && <p role="alert" className="order-last basis-full text-bb-warning-fg">{error}</p>}
  </>;
}
