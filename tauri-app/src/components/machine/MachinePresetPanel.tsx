import { useEffect, useMemo, useState } from 'react';
import { wrapBackendError } from '../../i18n/errors';
import { useTranslation } from 'react-i18next';
import { machineService } from '../../services/machineService';
import { useNotificationStore } from '../../stores/notificationStore';
import { useMachineStore } from '../../stores/machineStore';
import { openFeedbackReport } from '../../feedbackEvents';
import type { MachineProfile, MachineProfilePreset, ProfileFieldDiff } from '../../types/machine';
import { Select } from '../shared/Select';
import { DIALOG_TONE, DialogButton } from '../shared/DialogPrimitives';

interface MachinePresetPanelProps {
  onOnboard?: () => void;
  profile: MachineProfile;
  profileExists: boolean;
  dirty: boolean;
  onApplied: (profile: MachineProfile) => void;
  /**
   * Set when a section heading already names the panel (the Devices dialog):
   * the picker keeps "Machine preset" as its accessible name but does not
   * show it again, and the panel drops its own top rule.
   */
  inSection?: boolean;
  /**
   * Opens the galvo laser setup with a machine's name filled in. Where it is
   * given, the list also offers the galvo lasers that setup adds.
   */
  onGalvoSetup?: (name: string) => void;
}

/**
 * Galvo lasers added by reading the laser's own settings, never by applying
 * preset values. Each is listed after the other machines of its make.
 */
const GALVO_SETUP_PRESETS = [{ id: 'acmer_pm', name: 'ACMER PM', after: 'acmer_' }] as const;

function formatValue(value: unknown, t: (key: string) => string): string {
  if (value === null || value === undefined) return t('panels.machine.preset.none');
  if (typeof value === 'string') return value === '' ? t('panels.machine.preset.empty') : value;
  return JSON.stringify(value);
}

export function MachinePresetPanel({
  profile,
  profileExists,
  dirty,
  onApplied,
  onOnboard,
  inSection = false,
  onGalvoSetup,
}: MachinePresetPanelProps) {
  const { t } = useTranslation();
  const pushNotification = useNotificationStore((s) => s.push);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const canShareTest = profileExists && !dirty && activeProfileId === profile.id;
  const [presets, setPresets] = useState<MachineProfilePreset[]>([]);
  const [selectedPresetId, setSelectedPresetId] = useState<string>('');
  const [diff, setDiff] = useState<ProfileFieldDiff[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    machineService
      .getMachineProfilePresets()
      .then((items) => {
        if (cancelled) return;
        const nextPresets = Array.isArray(items) ? items : [];
        setPresets(nextPresets);
        setSelectedPresetId((current) => current || profile.preset_id || nextPresets[0]?.id || '');
      })
      .catch((e) => {
        if (!cancelled) setError(wrapBackendError(String(e)));
      });
    return () => {
      cancelled = true;
    };
  }, [profile.preset_id]);

  useEffect(() => {
    setDiff(null);
    setError(null);
  }, [profile.id, selectedPresetId]);

  const selectedPreset = useMemo(
    () => presets.find((preset) => preset.id === selectedPresetId) ?? null,
    [presets, selectedPresetId],
  );

  const offersGalvo = !!onGalvoSetup;
  const selectedGalvo = offersGalvo
    ? GALVO_SETUP_PRESETS.find((preset) => preset.id === selectedPresetId) ?? null
    : null;
  const options = useMemo(() => {
    const list = presets.map((preset) => ({ value: preset.id, label: preset.name }));
    for (const galvo of offersGalvo ? GALVO_SETUP_PRESETS : []) {
      const lastOfMake = list.reduce((last, option, index) => (option.value.startsWith(galvo.after) ? index : last), -1);
      list.splice(lastOfMake + 1, 0, { value: galvo.id, label: galvo.name });
    }
    return list;
  }, [presets, offersGalvo]);

  const disabledReason = !profileExists
    ? t('panels.machine.preset.save_profile_before_applying')
    : dirty
      ? t('panels.machine.preset.save_or_discard_before_applying')
      : null;

  const loadDiff = async () => {
    if (!selectedPresetId || disabledReason) return null;
    setLoading(true);
    setError(null);
    try {
      const nextDiff = await machineService.getMachineProfilePresetDiff(
        profile.id,
        selectedPresetId,
      );
      setDiff(nextDiff);
      return nextDiff;
    } catch (e) {
      const msg = String(e);
      setError(msg);
      pushNotification(t('panels.machine.preset.failed_to_preview', { detail: msg }), 'error');
      return null;
    } finally {
      setLoading(false);
    }
  };

  const applyPreset = async () => {
    if (!selectedPresetId || disabledReason || diff === null) return;
    setLoading(true);
    setError(null);
    try {
      const result = await machineService.applyMachineProfilePreset(
        profile.id,
        selectedPresetId,
        true,
      );
      setDiff(result.diff);
      onApplied(result.profile);
      pushNotification(t('panels.machine.preset.applied'), 'success');
    } catch (e) {
      const msg = String(e);
      setError(msg);
      pushNotification(t('panels.machine.preset.failed_to_apply', { detail: msg }), 'error');
    } finally {
      setLoading(false);
    }
  };

  return (
    <div className={inSection ? 'space-y-2' : 'space-y-2 border-t border-bb-border pt-3'} data-testid="machine-preset-panel">
      {/* Outside a section, the panel's heading is the preset picker's own label. */}
      <Select
        label={t('panels.machine.preset.title')}
        hideLabel={inSection}
        value={selectedPresetId}
        options={options}
        onChange={setSelectedPresetId}
        disabled={presets.length === 0 || loading}
        selectClassName="min-w-[12rem]"
        testId="machine-preset-select"
      />
      {profile.preset_id && (
        <div className="text-right text-hint text-bb-text-muted">
          {profile.preset_id}
          {profile.preset_version ? ` v${profile.preset_version}` : ''}
        </div>
      )}
      <div className="space-y-2">
        {/* A galvo laser is added by its own setup, which reads the laser. */}
        {selectedGalvo && onGalvoSetup && <>
          <div className="flex flex-wrap justify-end gap-1.5">
            <DialogButton tone={DIALOG_TONE.primary} onClick={() => onGalvoSetup(selectedGalvo.name)}>
              {t('dialog.device_settings.bsl_setup_this_laser')}
            </DialogButton>
          </div>
          <div className="text-hint text-bb-text-muted">
            {t(`panels.machine.preset.catalog.${selectedGalvo.id}.description`)}
          </div>
        </>}
        {!selectedGalvo && <div className="flex flex-wrap justify-end gap-1.5">
          <DialogButton
            disabled={!selectedPresetId || loading || Boolean(disabledReason)}
            onClick={() => void loadDiff()}
            data-testid="machine-preset-preview"
          >
            {t('panels.machine.preset.preview')}
          </DialogButton>
          <DialogButton
            tone="primary"
            disabled={!selectedPresetId || loading || Boolean(disabledReason) || diff === null}
            onClick={() => void applyPreset()}
            data-testid="machine-preset-apply"
          >
            {t('common.apply')}
          </DialogButton>
        </div>}
        {selectedPreset && (
          <div className="text-hint text-bb-text-muted">
            {t(`panels.machine.preset.catalog.${selectedPreset.id}.description`, {
              defaultValue: selectedPreset.description,
            })}
          </div>
        )}
        {selectedPreset?.advisory_text && (
          <div className="rounded-bb-control border border-bb-warning-border bg-bb-warning-bg px-2.5 py-1.5 text-hint text-bb-warning-fg">
            {t(`panels.machine.preset.catalog.${selectedPreset.id}.advisory`, {
              defaultValue: selectedPreset.advisory_text,
            })}
          </div>
        )}
        {disabledReason && !selectedGalvo && <div className="text-hint text-bb-warning-fg">{disabledReason}</div>}
        <div className="space-y-1 border-t border-bb-border pt-2">
          <p className="text-hint text-bb-text-muted">{t('panels.machine.preset.community_help')}</p>
          <div className="flex flex-wrap gap-1.5">
            <DialogButton
              onClick={onOnboard}
              data-testid="machine-preset-laser-not-listed"
            >
              {t('panels.machine.preset.laser_not_listed')}
            </DialogButton>
            <DialogButton
              onClick={() => openFeedbackReport({
                kind: 'connectivity',
                presentation: 'machine_request',
                sourceContext: { source: 'machine_preset_panel', feature: 'machine_preset_request' },
              })}
            >
              {t('dialog.feedback.title_machine_request')}
            </DialogButton>
            <DialogButton
              disabled={!canShareTest}
              onClick={() => {
                if (!canShareTest) return;
                openFeedbackReport({
                  kind: 'connectivity',
                  presentation: 'machine_test',
                  title: profile.name,
                  sourceContext: { source: 'machine_preset_panel', feature: 'machine_test_report' },
                });
              }}
            >
              {t('dialog.feedback.title_machine_test')}
            </DialogButton>
          </div>
          {!canShareTest && <p className="text-hint text-bb-text-muted">{t('panels.machine.preset.report_active_profile')}</p>}
        </div>
        {error && <div className="text-hint text-bb-error-fg">{error}</div>}
        {diff && (
          <div className="max-h-32 overflow-y-auto rounded-bb-control border border-bb-border">
            {diff.length === 0 ? (
              <div className="px-2 py-1 text-hint text-bb-text-muted">
                {t('panels.machine.preset.no_changes')}
              </div>
            ) : (
              <table className="w-full text-left text-hint text-bb-text-muted">
                <tbody>
                  {diff.map((entry) => (
                    <tr key={entry.field} className="border-t border-bb-border first:border-t-0">
                      <td className="w-36 px-2 py-1 font-medium text-bb-text">{entry.field}</td>
                      <td className="px-2 py-1">{formatValue(entry.old, t)}</td>
                      <td className="px-2 py-1 text-bb-text">{formatValue(entry.new, t)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
