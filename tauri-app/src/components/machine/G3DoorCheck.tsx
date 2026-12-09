import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
import { ToggleSwitch } from '../shared/ToggleSwitch';

/**
 * The owner's switch for the G3 door check. It is saved on the machine
 * profile and read by the job check, so it applies from the next job.
 */
export function G3DoorCheck({ profileId, enabled, disabled = false }: {
  profileId: string; enabled: boolean; disabled?: boolean;
}) {
  const { t } = useTranslation();
  const loadProfiles = useMachineStore((state) => state.loadProfiles);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  async function change() {
    setBusy(true);
    setError('');
    try {
      await machineService.setG3DoorCheck(profileId, !enabled);
      await loadProfiles();
    } catch (e) {
      setError(localizeBackendMessage(backendErrorMessage(e)));
    } finally {
      setBusy(false);
    }
  }

  return <div className="space-y-1 rounded border border-bb-border p-2 text-xs" data-testid="g3-door-check">
    <div className="flex items-center justify-between gap-2">
      <span className="font-medium">{t('dialog.device_settings.g3_door_check')}</span>
      <ToggleSwitch active={enabled} disabled={busy || disabled} onClick={() => void change()}
        aria-label={t('dialog.device_settings.g3_door_check')} testId="g3-door-check-switch" />
    </div>
    <p className={enabled ? 'text-bb-text-muted' : 'text-bb-warning-fg'}>
      {t(enabled ? 'dialog.device_settings.g3_door_check_on_hint' : 'dialog.device_settings.g3_door_check_off_warning')}
    </p>
    {error && <p role="alert" className="text-bb-warning-fg">{error}</p>}
  </div>;
}
