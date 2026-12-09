import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { G3Result } from './G3Result';
import { G3_BTN, useG3ResultsSlot } from './g3Ui';

/** An explicit descriptor read after the regular scan identified a BSL USB ID. */
export function BslUsbInspection({ hasSdk, showDescriptors = true }: { hasSdk: boolean; showDescriptors?: boolean }) {
  const { t, i18n } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [report, setReport] = useState('');
  const [error, setError] = useState('');
  const [readAt, setReadAt] = useState<Date | null>(null);
  const inTools = useG3ResultsSlot() !== null;

  async function readBoardStatus() {
    setReadAt(null);
    setBusy(true);
    setReport('');
    setError('');
    try {
      const board = await machineService.readBslBoardStatus();
      setReadAt(new Date());
      const buffer = board.connected
        ? t(board.cache_ready ? 'dialog.device_settings.bsl_buffer_ready' : 'dialog.device_settings.bsl_buffer_wait', { blocks: board.free_4k_blocks })
        : t('dialog.device_settings.bsl_disconnected');
      setReport(board.connected && board.list_state
        ? [buffer, t(`dialog.device_settings.bsl_list_${board.list_state}`)].join('\n')
        : buffer);
    } catch (err) {
      setError(localizeBackendMessage(backendErrorMessage(err)));
    } finally {
      setBusy(false);
    }
  }

  async function inspect() {
    setReadAt(null);
    setBusy(true);
    setError('');
    setReport('');
    try {
      const boards = await machineService.inspectBslUsb();
      setReport(boards.join('\n\n') || t('dialog.device_settings.no_discovery_candidates'));
    } catch (err) {
      setError(localizeBackendMessage(backendErrorMessage(err)));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className={inTools ? 'contents' : 'mt-2 space-y-1 text-xs'}>
      {showDescriptors && <button
        className="rounded border border-bb-border px-2 py-1 text-bb-text hover:bg-bb-hover disabled:opacity-60"
        disabled={busy}
        onClick={() => void inspect()}
      >
        {busy ? t('common.loading') : t('dialog.device_settings.inspect_bsl_usb')}
      </button>}
      {hasSdk && (
        <button
          className={inTools ? G3_BTN : 'rounded border border-bb-border px-2 py-1 text-bb-text hover:bg-bb-hover disabled:opacity-60'}
          disabled={busy}
          onClick={() => void readBoardStatus()}
        >
          {t('dialog.device_settings.read_bsl_board_status')}
        </button>
      )}
      {(report || error) && <G3Result title={t('dialog.device_settings.read_bsl_board_status')}>
        {report && <div role="status">
          <pre className="whitespace-pre-wrap break-all">{report}</pre>
          {readAt && <time dateTime={readAt.toISOString()} className="text-bb-text-muted">
            {t('dialog.device_settings.g3_last_read', { time: readAt.toLocaleTimeString(i18n.language) })}
          </time>}
        </div>}
        {error && <p role="alert" className="text-bb-warning-fg">{error}</p>}
      </G3Result>}
    </div>
  );
}
