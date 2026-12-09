import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { machineService } from '../../services/machineService';
import { disposeBrowserCameraSession } from '../../services/browserCameraCapture';
import { useCameraStore } from '../../stores/cameraStore';

export function G3Autofocus({ sources, ready }: {
  sources: { id: string; name?: string }[]; ready: boolean;
}) {
  const { t, i18n } = useTranslation();
  const [pending, setPending] = useState(false);
  const [result, setResult] = useState('');
  async function focus(source: string) {
    if (!ready || pending) return;
    setPending(true);
    useCameraStore.setState({ autofocusing: true });
    setResult('');
    try {
      disposeBrowserCameraSession();
      const report = await machineService.autofocusG3(source);
      const error = Math.abs(report.residual_mm).toLocaleString(i18n.language, { maximumFractionDigits: 2 });
      setResult(t('panels.machine.camera.focus_verified', { error }));
    } catch (e) {
      setResult(String(e));
    } finally {
      useCameraStore.setState({ autofocusing: false });
      setPending(false);
    }
  }
  return <div className="space-y-1 text-xs">
    <div className="flex flex-wrap gap-2">
      {sources.map(source => <button key={source.id} type="button" disabled={!ready || pending}
        className="rounded border border-bb-border px-2 py-1 hover:bg-bb-hover disabled:opacity-60"
        onClick={() => void focus(source.id)}>
        {t('panels.machine.camera.autofocus')} · {source.name || source.id}
      </button>)}
    </div>
    <p role="status">{pending ? t('panels.machine.camera.focus_measuring') : result}</p>
  </div>;
}
