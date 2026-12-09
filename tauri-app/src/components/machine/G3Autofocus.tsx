import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Focus } from 'lucide-react';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { disposeBrowserCameraSession } from '../../services/browserCameraCapture';
import { useCameraStore } from '../../stores/cameraStore';
import { G3_BTN } from './g3Ui';

export function G3Autofocus({ sources, ready, onMoved }: {
  sources: { id: string; name?: string }[]; ready: boolean;
  // Called after a run that may have moved the lift, whether it succeeded or not.
  onMoved?(): void;
}) {
  const { t, i18n } = useTranslation();
  const [pending, setPending] = useState(false);
  const [result, setResult] = useState<{ text: string; failed: boolean } | null>(null);
  async function focus(source: string) {
    if (!ready || pending) return;
    setPending(true);
    useCameraStore.setState({ autofocusing: true });
    setResult(null);
    try {
      disposeBrowserCameraSession();
      const report = await machineService.autofocusG3(source);
      const error = Math.abs(report.residual_mm).toLocaleString(i18n.language, { maximumFractionDigits: 2 });
      setResult({ text: t('panels.machine.camera.focus_verified', { error }), failed: false });
    } catch (e) {
      setResult({ text: localizeBackendMessage(backendErrorMessage(e)), failed: true });
    } finally {
      useCameraStore.setState({ autofocusing: false });
      setPending(false);
      onMoved?.();
    }
  }
  const label = t('panels.machine.camera.autofocus');
  return <div className="space-y-1.5">
    <p className="text-bb-text-muted">{label}</p>
    <div className="flex flex-wrap gap-1.5">
      {sources.map(source => <button key={source.id} type="button" disabled={!ready || pending}
        aria-label={`${label} · ${source.name || source.id}`}
        className={`${G3_BTN} flex-1`} onClick={() => void focus(source.id)}>
        <Focus size={14} aria-hidden />
        {source.name || source.id}
      </button>)}
    </div>
    <p role="status" className={result?.failed ? 'text-bb-warning-fg' : 'text-bb-text-muted'}>
      {pending ? t('panels.machine.camera.focus_measuring') : result?.text}
    </p>
  </div>;
}
