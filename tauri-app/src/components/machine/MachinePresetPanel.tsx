import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { wrapBackendError } from '../../i18n/errors';
import { useTranslation } from 'react-i18next';
import { machineService } from '../../services/machineService';
import { isPresetSearchActive, MatchList, useGalvoPresets, type GalvoOption } from './PresetMatches';
import { E3Preview } from './E3Diagnostics';
import { LoklikOrientation } from './LoklikOrientation';
import { NumberStepper } from '../shared/NumberStepper';
import { TextInput } from '../shared/TextInput';
import { useNotificationStore } from '../../stores/notificationStore';
import { useMachineStore } from '../../stores/machineStore';
import { openFeedbackReport } from '../../feedbackEvents';
import type { MachineProfile, MachineProfilePreset, ProfileFieldDiff } from '../../types/machine';
import { Select } from '../shared/Select';
import { DIALOG_TONE, DialogButton } from '../shared/DialogPrimitives';
import { catalogText } from '../../utils/catalogText';

interface MachinePresetPanelProps {
  onOnboard?: (model: string, select: (id: string) => void) => void;
  /** Each setup request can repeat the same preset after a different search. */
  presetRequest?: Pick<MachineProfilePreset, 'id'>;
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
 * Put each galvo laser after the last option whose id starts with its
 * `after`, or at the end when that matches nothing.
 */
function placeGalvo(list: { value: string; label: string }[], galvo: GalvoOption) {
  const after = galvo.after;
  const last = after ? list.reduce((found, option, index) => (option.value.startsWith(after) ? index : found), -1) : -1;
  list.splice(last < 0 ? list.length : last + 1, 0, { value: galvo.id, label: galvo.name });
}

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
  presetRequest,
  inSection = false,
  onGalvoSetup,
}: MachinePresetPanelProps) {
  const { t, i18n } = useTranslation();
  const pushNotification = useNotificationStore((s) => s.push);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const canShareTest = profileExists && !dirty && activeProfileId === profile.id;
  const [presets, setPresets] = useState<MachineProfilePreset[]>([]);
  const [selectedPresetId, setSelectedPresetId] = useState(presetRequest?.id ?? '');
  const [orientationConfirmed, setOrientationConfirmed] = useState(false);
  const needsOrientation = selectedPresetId === 'loklik_iengrave_10w';
  const selectionRevision = useRef(0);
  const [diff, setDiff] = useState<ProfileFieldDiff[] | null>(null);
  const [previewing, setPreviewing] = useState(false);
  const [applying, setApplying] = useState(false);
  const loading = previewing || applying;
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState('');
  const searching = isPresetSearchActive(query);
  const galvoPresets = useGalvoPresets(!!onGalvoSetup, presets);

  useLayoutEffect(() => {
    if (!presetRequest) return;
    setSelectedPresetId(presetRequest.id);
    setQuery('');
  }, [presetRequest]);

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

  // Setup can change the selection even while the picker's controls are disabled.
  // Invalidate pending results before the next selection can be applied.
  useLayoutEffect(() => {
    // A preview is read-only. An apply still owns its write until it settles.
    setPreviewing(false);
    setDiff(null);
    setError(null);
    return () => { selectionRevision.current += 1; };
  }, [profile.id, selectedPresetId]);

  // A draft edit can also overtake an apply for the same selection.
  useLayoutEffect(() => {
    if (dirty || !profileExists) {
      selectionRevision.current += 1;
      setPreviewing(false);
      if (diff) setDiff(null);
    }
  }, [dirty, profileExists, diff]);

  const selectedPreset = useMemo(
    () => presets.find((preset) => preset.id === selectedPresetId) ?? null,
    [presets, selectedPresetId],
  );

  const guidanceKey = selectedPreset?.guidance_key ?? selectedPreset?.id;
  const selectedGalvo = galvoPresets.find((preset) => preset.id === selectedPresetId) ?? null;
  const options = useMemo(() => {
    const list = presets.map((preset) => ({
      value: preset.id,
      label: preset.name,
    }));
    for (const galvo of galvoPresets) placeGalvo(list, galvo);
    return list;
  }, [presets, galvoPresets]);

  const disabledReason = !profileExists
    ? t('panels.machine.preset.save_profile_before_applying')
    : dirty
      ? t('panels.machine.preset.save_or_discard_before_applying')
      : null;

  const loadDiff = async () => {
    if (!selectedPresetId || disabledReason) return null;
    const revision = selectionRevision.current;
    setPreviewing(true);
    setError(null);
    try {
      const nextDiff = await machineService.getMachineProfilePresetDiff(
        profile.id,
        selectedPresetId,
      );
      if (revision !== selectionRevision.current) return null;
      setDiff(nextDiff);
      return nextDiff;
    } catch (e) {
      if (revision !== selectionRevision.current) return null;
      const msg = String(e);
      setError(msg);
      pushNotification(t('panels.machine.preset.failed_to_preview', { detail: msg }), 'error');
      return null;
    } finally {
      if (selectionRevision.current === revision) setPreviewing(false);
    }
  };

  useLayoutEffect(() => {
    setOrientationConfirmed(false);
  }, [profile.id, selectedPresetId, dirty, profileExists, searching]);

  const orientationRequired = needsOrientation && (!orientationConfirmed ||
    selectedPreset?.origin !== 'top_left' || selectedPreset.bed_width_mm !== 300 || selectedPreset.bed_height_mm !== 300);

  const applyPreset = async () => {
    if (!selectedPresetId || disabledReason || diff === null || orientationRequired) return;
    const revision = selectionRevision.current;
    setApplying(true);
    setError(null);
    try {
      const result = await machineService.applyMachineProfilePreset(
        profile.id,
        selectedPresetId,
        true,
      );
      if (revision === selectionRevision.current) {
        setDiff(result.diff);
        onApplied(result.profile);
      } else {
        // The backend saved the previous selection. Refresh the list without
        // replacing the profile or draft now open in the editor.
        void useMachineStore.getState().loadProfiles();
      }
      pushNotification(t('panels.machine.preset.applied'), 'success');
    } catch (e) {
      const msg = String(e);
      if (revision === selectionRevision.current) setError(msg);
      pushNotification(t('panels.machine.preset.failed_to_apply', { detail: msg }), 'error');
    } finally {
      setApplying(false);
    }
  };

  return (
    <div className={inSection ? 'space-y-2' : 'space-y-2 border-t border-bb-border pt-3'} data-testid="machine-preset-panel">
      <TextInput stacked label={t('dialog.onboarding.search_preset')} value={query} onChange={setQuery}
        maxLength={200} disabled={loading} placeholder={t('dialog.onboarding.field_brand_model_placeholder')} />
      {searching && <MatchList search query={query} presets={presets} galvos={galvoPresets}
        disabled={loading} onChoose={p => { setSelectedPresetId(p.id); setQuery(''); }} />}
      {!searching && <>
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
            {selectedGalvo.description
              ? catalogText(selectedGalvo.description, i18n.language)
              : t(`panels.machine.preset.catalog.${selectedGalvo.id}.description`)}
          </div>
        </>}
        {needsOrientation && selectedPreset && (
          <LoklikOrientation key={JSON.stringify([profile.id, dirty, profileExists])} confirmed={orientationConfirmed}
            onConfirm={setOrientationConfirmed} disabled={loading || Boolean(disabledReason)} />
        )}
        {selectedPresetId === 'mecpow_x1_galvo' && <X1HeightPreview />}
        {selectedPreset && (selectedPresetId === 'xlaserlab_e3_10w_70mm' || selectedPresetId === 'xlaserlab_e3_10w_150mm') && (
          <E3Preview key={selectedPresetId} field={selectedPresetId === 'xlaserlab_e3_10w_70mm' ? 70 : 150} />
        )}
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
            disabled={!selectedPresetId || loading || Boolean(disabledReason) || diff === null || orientationRequired}
            onClick={() => void applyPreset()}
            data-testid="machine-preset-apply"
          >
            {t('common.apply')}
          </DialogButton>
        </div>}
        {selectedPreset && (
          <div className="text-hint text-bb-text-muted">
            {t(`panels.machine.preset.catalog.${guidanceKey}.description`, {
              defaultValue: selectedPreset.description,
            })}
          </div>
        )}
        {selectedPreset?.advisory_text && (
          <div className="rounded-bb-control border border-bb-warning-border bg-bb-warning-bg px-2.5 py-1.5 text-hint text-bb-warning-fg">
            {t(`panels.machine.preset.catalog.${guidanceKey}.advisory`, {
              defaultValue: selectedPreset.advisory_text,
              width: selectedPreset.bed_width_mm,
              height: selectedPreset.bed_height_mm,
              scale: String(selectedPreset.s_value_max),
              baud: String(selectedPreset.default_baud_rate),
            })}
          </div>
        )}
        {disabledReason && !selectedGalvo && <div className="text-hint text-bb-warning-fg">{disabledReason}</div>}
      </div>
      </>}
      <div className="space-y-2">
        <div className="space-y-1 border-t border-bb-border pt-2">
          <p className="text-hint text-bb-text-muted">{t('panels.machine.preset.community_help')}</p>
          <div className="flex flex-wrap gap-1.5">
            <DialogButton
              tone={DIALOG_TONE.primary}
              onClick={() => onOnboard?.(query.trim(), id => { setSelectedPresetId(id); setQuery(''); })}
              data-testid="machine-preset-laser-not-listed"
            >
              {t('dialog.onboarding.title_scan')}
            </DialogButton>
            <DialogButton
              tone={DIALOG_TONE.quiet}
              onClick={() => openFeedbackReport({
                ...(query.trim() ? { title: query.trim() } : {}),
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
                  machineTestController: profile.firmware_type === 'aliencell_wifi' ? 'aliencell_wifi'
                    : profile.preset_id === 'loklik_iengrave_10w' ? 'lef01'
                    : profile.preset_id === 'xlaserlab_e3_10w_70mm' || profile.preset_id === 'xlaserlab_e3_10w_150mm' ? 'e3_10w'
                    : profile.preset_id === 'monport_reno45_pro' || profile.preset_id === 'monport_reno65_pro' ? 'topwisdom'
                    : undefined,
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
        {!searching && diff && (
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

function X1HeightPreview() {
  const { t } = useTranslation();
  const [height, setHeight] = useState('10');
  const steps = Number(height) * 10;
  // Zero has no confirmed factory encoding. Only preview unambiguous heights.
  const valid = Number.isInteger(steps) && steps >= 1 && steps <= 800;
  return <details className="space-y-2 rounded-bb-control border border-bb-border p-2 text-hint">
    <summary className="cursor-pointer font-medium">{t('laserChecks.x1_preview')}</summary>
    <p>{t('laserChecks.focus_unverified')}</p>
    <label className="block">{t('laserChecks.height')} · {0.1}–{80}
      <NumberStepper containerClassName="w-full" className="w-full rounded-bb-control border border-bb-control-border bg-bb-input p-1"
        min={0.1} max={80} step={0.1} value={height}
        onChange={e => setHeight(e.target.value)} />
    </label>
    {valid ? <output>{t('laserChecks.height_steps', { steps })}</output>
      : <div role="alert">{t('presetChecks.invalid')}</div>}
  </details>;
}
