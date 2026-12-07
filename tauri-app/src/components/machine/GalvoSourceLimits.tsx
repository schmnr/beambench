import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { sourceLabels } from '../../canvas/previewSources';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
import type { GalvoSourceLimitsInput, MachineProfile } from '../../types/machine';
import { NumberInput } from '../shared/NumberInput';

function limitsOf(profile: MachineProfile): GalvoSourceLimitsInput[] {
  return (profile.galvo?.sources ?? []).map((source) => ({
    id: source.id,
    max_power_percent: source.max_power_percent ?? 100,
    frequency_khz_min: source.frequency_khz_min ?? 20,
    frequency_khz_max: source.frequency_khz_max ?? 100,
    default_frequency_khz: source.default_frequency_khz ?? 30,
    adjustable_pulse_width: (source.pulse_widths_ns ?? []).length > 0,
  }));
}

/**
 * The limits of each laser source on a galvo machine profile. They are the
 * owner's to set from the source's documentation, and are saved on their own
 * because the profile editor does not carry galvo settings.
 */
export function GalvoSourceLimits({ profile }: { profile: MachineProfile }) {
  const { t } = useTranslation();
  const connected = useMachineStore((state) => state.sessionState !== 'disconnected');
  const loadProfiles = useMachineStore((state) => state.loadProfiles);
  const stored = JSON.stringify(limitsOf(profile));
  const [limits, setLimits] = useState(() => limitsOf(profile));
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState('');
  // Start again from the stored values when the profile itself changes.
  useEffect(() => {
    setLimits(JSON.parse(stored) as GalvoSourceLimitsInput[]);
  }, [profile.id, stored]);

  const sources = profile.galvo?.sources ?? [];
  if (sources.length === 0) return null;

  const update = (id: string, patch: Partial<GalvoSourceLimitsInput>) => {
    setSaved(false);
    setLimits((current) => current.map((entry) => (entry.id === id ? { ...entry, ...patch } : entry)));
  };

  async function save() {
    setBusy(true);
    setSaved(false);
    setError('');
    try {
      await machineService.setGalvoSourceLimits(profile.id, limits);
      await loadProfiles();
      setSaved(true);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="border-t border-bb-border pt-2 mt-3" data-testid="galvo-source-limits">
      <div className="text-xs font-semibold text-bb-text mb-1">
        {t('dialog.device_settings.galvo_sources_title')}
      </div>
      <p className="text-xs text-bb-text-muted mb-2">{t('dialog.device_settings.galvo_sources_hint')}</p>
      {sources.map((source) => {
        const entry = limits.find((candidate) => candidate.id === source.id);
        if (!entry) return null;
        return (
          <div key={source.id} className="space-y-2 mb-2">
            {sources.length > 1 && (
              <div className="text-xs text-bb-text">
                {t(sourceLabels[source.kind])}
                {source.id !== source.kind ? ` (${source.id})` : ''}
              </div>
            )}
            <NumberInput
              label={t('dialog.device_settings.galvo_source_max_power')}
              value={entry.max_power_percent}
              onChange={(value) => update(source.id, { max_power_percent: value })}
              min={1}
              max={100}
              commit="blur"
            />
            <NumberInput
              label={t('dialog.device_settings.galvo_source_frequency_min')}
              value={entry.frequency_khz_min}
              onChange={(value) => update(source.id, { frequency_khz_min: value })}
              min={0.1}
              commit="blur"
            />
            <NumberInput
              label={t('dialog.device_settings.galvo_source_frequency_max')}
              value={entry.frequency_khz_max}
              onChange={(value) => update(source.id, { frequency_khz_max: value })}
              min={0.1}
              commit="blur"
            />
            <NumberInput
              label={t('dialog.device_settings.galvo_source_frequency_default')}
              value={entry.default_frequency_khz}
              onChange={(value) => update(source.id, { default_frequency_khz: value })}
              min={0.1}
              commit="blur"
            />
            {source.kind === 'fiber' && (
              <label className="flex items-center gap-2 text-xs text-bb-text">
                <input
                  type="checkbox"
                  checked={entry.adjustable_pulse_width}
                  onChange={(event) => update(source.id, { adjustable_pulse_width: event.target.checked })}
                />
                <span>{t('dialog.device_settings.galvo_source_adjustable_pulse_width')}</span>
              </label>
            )}
          </div>
        );
      })}
      {connected && (
        <p className="text-xs text-bb-text-muted">
          {t('dialog.device_settings.galvo_sources_disconnect_first')}
        </p>
      )}
      <div className="flex items-center justify-end gap-2 mt-2">
        {saved && (
          <span role="status" className="text-xs text-bb-text-muted">
            {t('dialog.device_settings.galvo_sources_saved')}
          </span>
        )}
        <button
          type="button"
          className="rounded border border-bb-border bg-bb-bg px-2 py-1 text-xs text-bb-text hover:bg-bb-hover disabled:opacity-60"
          disabled={busy || connected}
          onClick={() => void save()}
        >
          {t('dialog.device_settings.galvo_sources_save')}
        </button>
      </div>
      {error && (
        <p role="alert" className="text-xs text-bb-warning-fg mt-1">
          {error}
        </p>
      )}
    </div>
  );
}
