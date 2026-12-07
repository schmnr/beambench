import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { machineService } from '../../services/machineService';

/** An explicit descriptor read after the regular scan identified a BSL USB ID. */
export function BslUsbInspection() {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [report, setReport] = useState('');
  const [error, setError] = useState('');

  async function inspect() {
    setBusy(true);
    setError('');
    setReport('');
    try {
      const boards = await machineService.inspectBslUsb();
      setReport(boards.join('\n\n') || t('dialog.device_settings.no_discovery_candidates'));
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="mt-2 space-y-1 text-xs">
      <button
        className="rounded border border-bb-border px-2 py-1 text-bb-text hover:bg-bb-hover disabled:opacity-60"
        disabled={busy}
        onClick={() => void inspect()}
      >
        {busy ? t('common.loading') : t('dialog.device_settings.inspect_bsl_usb')}
      </button>
      {report && <pre role="status" className="whitespace-pre-wrap break-all">{report}</pre>}
      {error && <p role="alert" className="text-bb-warning-fg">{error}</p>}
    </div>
  );
}
