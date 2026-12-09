import { useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { machineService } from '../../services/machineService';

interface G3FramePreviewProps {
  projectId: string;
  ready: boolean;
  // A method signature: an arrow type before the return type reads as
  // untranslated text to the translation guard.
  stop(): Promise<void>;
}

export function G3FramePreview({ projectId, ready, stop }: G3FramePreviewProps) {
  const { t } = useTranslation();
  const inFlight = useRef(false);
  const [framing, setFraming] = useState(false);
  const [error, setError] = useState('');
  async function preview() {
    if (inFlight.current || !ready) return;
    inFlight.current = true;
    setError('');
    setFraming(true);
    try {
      await machineService.previewG3Frame(projectId);
    } catch (e) {
      setError(String(e));
    } finally {
      inFlight.current = false;
      setFraming(false);
    }
  }
  return <div className="space-y-1">
    <button type="button" disabled={!ready && !framing}
      className="rounded border border-bb-border px-3 py-2 hover:bg-bb-hover disabled:opacity-60"
      onClick={() => { if (framing) void stop().catch(e => setError(String(e))); else void preview(); }}>
      {framing ? t('panels.machine.laser.finish_framing') : t('panels.machine.laser.frame')}
    </button>
    {error && <p role="alert" className="text-bb-warning-fg">{error}</p>}
  </div>;
}
