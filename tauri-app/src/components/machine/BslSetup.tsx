import { Toggle } from '../shared/Toggle';
import { BslParameters } from './BslParameters';
import { isAlignmentWithinLimits } from '../../services/bslAlignment';
import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { onboardingService } from '../../services/onboardingService';
import { refreshLaserCatalog } from '../../services/laserCatalog';
import { blankDossier } from '../../stores/onboardingStore';
import { GalvoFieldCalibrationDialog } from '../dialogs/GalvoFieldCalibrationDialog';
import { GalvoConfigImportReview } from './GalvoConfigImportReview';
import { useOnboardingHost } from '../dialogs/LaserOnboardingDialog';
import { useAppStore } from '../../stores/appStore';
import { useMachineStore } from '../../stores/machineStore';
import type {
  BslImportRecord, BslSetupCandidates, BslSetupDraft, GalvoConfigImportReport, GalvoProfileSource,
} from '../../types/machine';
import type { GalvoSetupRecord } from '../../types/onboarding';
import { lengthUnitLabel, mmToDisplay, roundDisplayLength } from '../../utils/lengthUnits';
import { BSL_CARD, BSL_CARD_TITLE } from './bslUi';
import { PresetMatches, type SetupHandler } from './PresetMatches';
import { Button } from '../shared/Button';
import { DIALOG_TONE, DialogNotice } from '../shared/DialogPrimitives';
import { TextInput } from '../shared/TextInput';
import { catalogText } from '../../utils/catalogText';
import { isUsbCaptureUnsupportedPlatform } from '../../utils/platform';

const failure = (error: unknown) => localizeBackendMessage(backendErrorMessage(error));
const GWEIKE_G3_NAME = 'Gweike G3';

/**
 * Adds a laser with a BSL galvo board, such as the Gweike G3, as a machine. It
 * reads the laser's own settings by itself, from where its software saved them
 * or from the laser over USB, shows what it found and saves a complete
 * machine. Where it cannot, it still adds a named laser with standard values.
 * `onAdded` runs after the machine is saved, so the caller can show where it went.
 *
 * The board cannot say which laser it is in, and the owner is not asked: every
 * Gweike G3 has two laser sources, so settings with one are another laser's, and
 * every Gweike G3 board calls itself SEA-LASER over USB, so a board with another name
 * is too. A laser picked from the machine presets (`presetName`) is another
 * laser as well. Another laser is saved as Experimental.
 */
export function BslSetup({ onClose, onAdded, onOnboard, onSetup, presetName, usbPath }: {
  usbPath?: string;
  onClose: () => void;
  onAdded?: () => void;
  onOnboard?: (model?: string) => void;
  onSetup?: SetupHandler;
  /** The name of the laser chosen from the machine presets, when it was. */
  presetName?: string;
}) {
  const { t, i18n } = useTranslation();
  const displayUnit = useAppStore((state) => state.settings?.display_unit) ?? 'mm';
  const adoptBslMachine = useMachineStore((state) => state.adoptBslMachine);
  const [found, setFound] = useState<BslSetupCandidates | null>(null);
  const [draft, setDraft] = useState<BslSetupDraft | null>(null);
  // A name the owner typed. Until then the name follows what was read.
  const [typedName, setTypedName] = useState<string | null>(null);
  const [busy, setBusy] = useState<'look' | 'read' | 'save' | null>('look');
  const [error, setError] = useState('');
  // Settings that cannot be read must not keep a laser from being added.
  const [readFailed, setReadFailed] = useState(false);
  // What the last read found, worked or failed, which can be sent to us.
  const [sendable, setSendable] = useState<GalvoSetupRecord | null>(null);
  const [fieldCalOpen, setFieldCalOpen] = useState(false);
  const [cfgImportReport, setCfgImportReport] = useState<GalvoConfigImportReport | null>(null);
  const [cfgImportError, setCfgImportError] = useState<string | null>(null);
  const { open: openOnboarding, openReview } = useOnboardingHost();
  // Changing the suggested name must not start a second concurrent USB read.
  const initialPreset = useRef(presetName);
  const titleId = useId();
  const card = useRef<HTMLElement>(null);
  // A click must never look like it did nothing: keep the whole card in view,
  // again once it has grown to show what was found.
  useEffect(() => { card.current?.scrollIntoView?.({ block: 'nearest' }); }, [found, draft]);
  // Galvo setup uses what is known about lasers: look for newer facts.
  useEffect(() => { refreshLaserCatalog(); }, []);

  const readSeq = useRef(0);
  const makeRecordId = () => `bsl-setup-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;

  async function checkSendable(recordId: string | undefined, seq: number) {
    try {
      const record = await onboardingService.galvoSetup(recordId);
      if (readSeq.current === seq) {
        setSendable(record);
      }
    } catch {
      // Nothing to offer: the read itself already said what went wrong.
    }
  }

  async function read(dir: string) {
    const seq = ++readSeq.current;
    setBusy('read');
    setDraft(null);
    setSendable(null);
    setError('');
    setReadFailed(false);
    const attemptId = makeRecordId();
    let recordId: string | undefined = attemptId;
    try {
      const result = await machineService.inspectBslImport(dir, attemptId);
      if (readSeq.current !== seq) return;
      recordId = result.record_id ?? attemptId;
      setDraft(result);
    } catch (e) {
      if (readSeq.current !== seq) return;
      setError(failure(e));
      setReadFailed(true);
    } finally {
      if (readSeq.current === seq) {
        setBusy(null);
        void checkSendable(recordId, seq);
      }
    }
  }

  const [backup, setBackup] = useState<string | null>(null);
  async function backupBoard() {
    setBusy('read');
    setBackup(null);
    setError('');
    try { setBackup(await machineService.backupBslBoard(usbPath)); }
    catch (e) { setError(failure(e)); }
    finally { setBusy(null); }
  }

  async function readLaser() {
    const seq = ++readSeq.current;
    setBusy('read');
    setDraft(null);
    setSendable(null);
    setError('');
    setReadFailed(false);
    const attemptId = makeRecordId();
    let recordId: string | undefined = attemptId;
    try {
      const result = await machineService.readBslFromBoard(usbPath, attemptId);
      if (readSeq.current !== seq) return;
      recordId = result.record_id ?? attemptId;
      setDraft(result);
    } catch (e) {
      if (readSeq.current !== seq) return;
      setError(failure(e));
      setReadFailed(true);
    } finally {
      if (readSeq.current === seq) {
        setBusy(null);
        void checkSendable(recordId, seq);
      }
    }
  }

  useEffect(() => {
    const seq = ++readSeq.current;
    let current = true;
    let tried = false;
    let recordId: string | undefined;
    void (async () => {
      try {
        const candidates = await machineService.discoverBslSetup();
        if (!current || readSeq.current !== seq) return;
        setFound(candidates);
        // Saved settings on this computer may be another laser's, such as a
        // Gweike G3's: a laser known not to be a Gweike G3 is read itself.
        const notBsl = !!usbPath || !!initialPreset.current || !!candidates.other_board;
        // One set of saved settings needs no choice: read it straight away.
        if (!notBsl && candidates.import_supported && candidates.parameter_roots.length === 1) {
          setBusy('read');
          tried = true;
          const attemptId = makeRecordId();
          recordId = attemptId;
          const read = await machineService.inspectBslImport(candidates.parameter_roots[0].dir, attemptId);
          recordId = read.record_id ?? attemptId;
          if (current && readSeq.current === seq) setDraft(read);
        } else if ((notBsl || candidates.parameter_roots.length === 0) && candidates.board_read_supported) {
          // No saved settings to choose from: read the laser itself.
          setBusy('read');
          tried = true;
          const attemptId = makeRecordId();
          recordId = attemptId;
          const read = await machineService.readBslFromBoard(usbPath, attemptId);
          recordId = read.record_id ?? attemptId;
          if (current && readSeq.current === seq) setDraft(read);
        }
      } catch (e) {
        // Only reading can fail once the search has answered.
        if (current && readSeq.current === seq) { setError(failure(e)); setReadFailed(true); }
      } finally {
        if (current && readSeq.current === seq) setBusy(null);
        if (current && tried && readSeq.current === seq) void checkSendable(recordId, seq);
      }
    })();
    return () => {
      current = false;
      readSeq.current += 1;
    };
  }, [usbPath]);

  async function chooseSettings() {
    setError('');
    try {
      const dir = await machineService.pickFolder(t('dialog.device_settings.bsl_setup'));
      if (dir) await read(dir);
    } catch (e) {
      setError(failure(e));
    }
  }

  async function importGalvoConfig() {
    setCfgImportError(null);
    setError('');
    try {
      const path = await machineService.pickGalvoConfigFilePath();
      if (!path) return;
      const report = await machineService.importGalvoConfigFile(path);
      setCfgImportReport(report);
    } catch (e) {
      setError(failure(e));
    }
  }

  function applyConfigReportToDraft(report: GalvoConfigImportReport) {
    const imported = report.config;
    const baseGalvo = draft?.galvo ?? {
      field_width_mm: imported.field_width_mm,
      field_height_mm: imported.field_height_mm,
      swap_xy: false,
      flip_x: false,
      flip_y: false,
      pointer_offset_x_mm: 0,
      pointer_offset_y_mm: 0,
      sources: [],
      timing: {},
    };
    const nextSources: GalvoProfileSource[] = [...baseGalvo.sources];
    if (imported.source_kind) {
      const existingIndex = nextSources.findIndex((s) => s.kind === imported.source_kind);
      const minKhz = imported.frequency_khz_min ?? (imported.source_kind === 'fiber' ? 20 : 1);
      const maxKhz = imported.frequency_khz_max ?? (imported.source_kind === 'co2' ? 100 : 200);
      const defKhz = Math.min(maxKhz, Math.max(minKhz, imported.default_frequency_khz ?? 30));
      const mopaWidths =
        imported.source_kind === 'fiber' && imported.mopa_pulse_width_capable
          ? [1, 2, 4, 6, 9, 13, 20, 30, 45, 55, 60, 80, 100, 150, 200, 250]
          : [];
      if (existingIndex >= 0) {
        const cur = nextSources[existingIndex];
        nextSources[existingIndex] = {
          ...cur,
          frequency_khz_min: imported.frequency_khz_min ?? cur.frequency_khz_min,
          frequency_khz_max: imported.frequency_khz_max ?? cur.frequency_khz_max,
          default_frequency_khz: imported.default_frequency_khz ?? cur.default_frequency_khz,
          pulse_widths_ns:
            imported.source_kind === 'fiber' && imported.mopa_pulse_width_capable != null
              ? (imported.mopa_pulse_width_capable
                  ? (cur.pulse_widths_ns?.length ? cur.pulse_widths_ns : mopaWidths)
                  : [])
              : cur.pulse_widths_ns,
        };
      } else {
        const defaultName =
          imported.source_kind === 'co2'
            ? 'CO2'
            : imported.source_kind === 'uv'
              ? 'UV'
              : 'Fiber';
        nextSources.push({
          id: `source-${nextSources.length + 1}`,
          name: defaultName,
          kind: imported.source_kind,
          max_power_percent: 100,
          frequency_khz_min: minKhz,
          frequency_khz_max: maxKhz,
          default_frequency_khz: defKhz,
          pulse_widths_ns: mopaWidths,
        });
      }
    }
    const nextTiming = { ...(baseGalvo.timing ?? {}) };
    if (imported.timing.jump_speed_mm_min != null) nextTiming.jump_speed_mm_min = imported.timing.jump_speed_mm_min;
    if (imported.timing.jump_delay_short_us != null) nextTiming.jump_delay_short_us = imported.timing.jump_delay_short_us;
    if (imported.timing.jump_delay_long_us != null) nextTiming.jump_delay_long_us = imported.timing.jump_delay_long_us;
    if (imported.timing.jump_delay_long_distance_mm != null) nextTiming.jump_delay_long_distance_mm = imported.timing.jump_delay_long_distance_mm;
    if (imported.timing.laser_on_delay_us != null) nextTiming.laser_on_delay_us = imported.timing.laser_on_delay_us;
    if (imported.timing.laser_off_delay_us != null) nextTiming.laser_off_delay_us = imported.timing.laser_off_delay_us;
    if (imported.timing.mark_end_delay_us != null) nextTiming.mark_end_delay_us = imported.timing.mark_end_delay_us;
    if (imported.timing.polygon_delay_us != null) nextTiming.polygon_delay_us = imported.timing.polygon_delay_us;

    const nextWarnings = [...(draft?.warnings ?? []), ...report.warnings];
    if (imported.referenced_cor_file) {
      nextWarnings.push(
        t('dialog.galvo_config_import.cor_file_next_step', { file: imported.referenced_cor_file }),
      );
    }

    setDraft({
      schema_version: draft?.schema_version ?? 1,
      ...(draft ?? {}),
      galvo: {
        ...baseGalvo,
        field_width_mm: imported.field_width_mm,
        field_height_mm: imported.field_height_mm,
        swap_xy: imported.swap_xy ?? baseGalvo.swap_xy,
        flip_x: imported.flip_x ?? baseGalvo.flip_x,
        flip_y: imported.flip_y ?? baseGalvo.flip_y,
        pointer_offset_x_mm: imported.pointer_offset_x_mm ?? baseGalvo.pointer_offset_x_mm,
        pointer_offset_y_mm: imported.pointer_offset_y_mm ?? baseGalvo.pointer_offset_y_mm,
        timing: nextTiming,
        sources: nextSources,
      },
      provenance: [
        ...(draft?.provenance ?? []),
        ...report.fields.map((entry) => ({
          field: entry.field,
          file: report.file_name,
          key: entry.source_key,
          kind: 'copied' as const,
        })),
      ],
      unresolved: draft?.unresolved ?? [],
      warnings: nextWarnings,
    });
    setCfgImportReport(null);
  }

  function sendDetails() {
    if (!sendable || !name.trim()) return;
    const dossier = {
      ...blankDossier(),
      brand_and_model: name.trim() === t(k('default_name')) ? '' : name.trim(),
      motion_kind: draft || sendable.fingerprint || usbPath ? ('galvo' as const) : ('unknown' as const),
      laser_sources: draft ? draft.galvo.sources.map((source) => source.name).join(', ') : '',
    };
    if (onSetup) {
      openReview(dossier, sendable.fingerprint ?? null, sendable.record_id ?? null, onSetup);
    } else if (sendable.record_id) {
      openReview(dossier, sendable.fingerprint ?? null, sendable.record_id);
    } else {
      openReview(dossier, sendable.fingerprint ?? null);
    }
  }

  async function save() {
    if (!found) return;
    setBusy('save');
    setError('');
    try {
      const profile = draft
        ? await machineService.applyBslImport(draft, name, isOtherLaser)
        : await machineService.addBasicBsl(name, isOtherLaser);
      await adoptBslMachine(profile);
      onClose();
      onAdded?.();
    } catch (e) {
      setError(failure(e));
      setBusy(null);
    }
  }

  const k = (key: string) => `dialog.device_settings.bsl_setup_${key}`;
  const number = new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 2 });
  const length = (mm: number) => number.format(roundDisplayLength(mmToDisplay(mm, displayUnit), displayUnit));
  const foundValue = t(k('found_value'));
  const missingValue = t(k('not_found_value'));
  const galvo = draft?.galvo;
  const rows: [string, ReactNode][] = galvo ? [
    [t(k('lens_field')), `${length(galvo.field_width_mm)} x ${length(galvo.field_height_mm)} ${lengthUnitLabel(displayUnit)}`],
    [t(k('lens_correction')), draft.area ? foundValue : missingValue],
    [t(k('height_table')), draft.height_table ? foundValue : missingValue],
    [t(k('camera_calibration')), draft.camera_calibration ? foundValue : missingValue],
    ...galvo.sources.map((source): [string, ReactNode] => [
      source.name || source.id,
      [
        t(k('frequency_range'), {
          min: number.format(source.frequency_khz_min ?? 0),
          max: number.format(source.frequency_khz_max ?? 0),
        }),
        ...(source.pwm_duty_map_percent || source.fiber_power_map_percent ? [t(k('power_curve'))] : []),
      ].join(', '),
    ]),
    [t(k('lift')), galvo.g3_z_axis_index != null && galvo.g3_lift_half_mm_pulses != null ? foundValue : missingValue],
    [t(k('door_input')), galvo.cover_input_bit != null ? t(k('input_n'), { n: galvo.cover_input_bit + 1 }) : missingValue],
    [t(k('source_switch')), galvo.g3_source_selector ? t(k('output_n'), { n: galvo.g3_source_selector.output_bit + 1 }) : missingValue],
  ] : [];

  const roots = found?.parameter_roots ?? [];
  const fromLaser = !!found?.board_read_supported;
  // Jobs need a lens map per source. Setup works one out unless the laser's
  // table is of a kind Beam Bench cannot follow yet, and then says why.
  const areaSources = [draft?.area?.red, draft?.area?.blue].filter((source) => source != null);
  const jobsLater = areaSources.some((source) => source.lens_map == null);
  const notices = draft?.notices ?? [];
  // A laser update turned jobs off: promise no later jobs.
  const jobsOff = notices.some((notice) => notice.kind === 'catalog_refused');
  // Every Gweike G3 has two laser sources, a door input and a switch between the
  // sources, so settings without one of them are another laser's. So is a
  // laser whose board does not give the Gweike G3 board's name.
  // A Gweike G3 has two sources, a door input and a switch, and saves only
  // the MOPA fiber (3) and PWM diode (0) laser types.
  const bslSettings = !!draft && draft.galvo.sources.length > 1 &&
    draft.galvo.cover_input_bit != null && draft.galvo.g3_source_selector != null &&
    draft.galvo.sources.every((source) => source.g3_laser_mode == null || source.g3_laser_mode === 0 || source.g3_laser_mode === 3);
  const boardName = draft?.shape?.board_name;
  const otherBoard = boardName ? boardName !== 'SEA-LASER' : !!found?.other_board;
  const isOtherLaser = !!presetName || (!!draft && !bslSettings) || otherBoard;
  const name = typedName ?? presetName ?? (bslSettings && !isOtherLaser ? GWEIKE_G3_NAME : t(k('default_name')));
  const alignmentValid = areaSources.every((source) =>
    !source.alignment || !source.profile || isAlignmentWithinLimits(source.profile, source.alignment),
  );
  const canSave = !!found && busy === null && name.trim() !== '' && alignmentValid &&
    (!!draft || !found.import_supported || roots.length === 0 || readFailed);
  const addLabel = draft ? t('common.save') : t(k('add_status_only'));

  const windowsCaptureUnavailable = isUsbCaptureUnsupportedPlatform();
  const canOpenCapture = !windowsCaptureUnavailable && (Boolean(onOnboard) || typeof openOnboarding === 'function');
  function openCaptureWizard() {
    const model = name.trim() === t(k('default_name')) ? undefined : name.trim() || undefined;
    if (onOnboard) {
      onOnboard(model);
      return;
    }
    openOnboarding?.(() => {}, undefined, model);
  }

  return <section ref={card} role="group" aria-labelledby={titleId} className={BSL_CARD} data-testid="bsl-setup">
    <h3 id={titleId} className={BSL_CARD_TITLE}>{t('dialog.device_settings.bsl_setup')}</h3>
    {busy === 'look' && <p role="status">{t(k('looking'))}</p>}
    {busy === 'read' && <p role="status">{t(k('reading'))}</p>}

    {fromLaser && busy === null && <div className="space-y-1">
        <Button tone={draft ? 'default' : 'primary'} wrap onClick={() => void readLaser()}>{t(k('read_laser'))}</Button>
        <p className="text-bb-text-muted">{t(k('read_laser_hint'))}</p>
        <Button wrap onClick={() => void backupBoard()}>{t(k('backup_board'))}</Button>
        {backup && <p role="status" className="break-all">{t('dialog.onboarding.evidence.draftResult_save')} {backup}</p>}
    </div>}
    {found && !draft && busy !== 'read' && <>
      {!found.import_supported && !fromLaser && <p className="text-bb-text-muted">{t(k('status_only'))}</p>}
      {found.import_supported && roots.length === 0 && <>
        {!fromLaser && <p className="text-bb-text-muted">{t(k('none_found'))}</p>}
      </>}
      {/* One set is read without asking. It is listed only if that read failed, to try again. */}
      {found.import_supported && roots.length > 0 && <>
        {roots.length > 1 && <p>{t(k('choose_settings'))}</p>}
        <ul className="space-y-1">
          {roots.map((root) => <li key={root.dir}>
            <Button wrap className="w-full" onClick={() => void read(root.dir)}>
              <span className="flex min-w-0 flex-1 flex-col items-start text-left font-normal">
                <span className="break-all">{root.dir}</span>
                {root.modified && <time dateTime={root.modified} className="text-bb-text-muted">
                  {new Date(root.modified).toLocaleString(i18n.language)}
                </time>}
              </span>
            </Button>
          </li>)}
        </ul>
        {readFailed && <p className="text-bb-text-muted">{t(k('read_failed'))}</p>}
      </>}
    </>}

    <div className="flex flex-wrap gap-1.5">
      {found?.import_supported && busy === null &&
        <Button wrap onClick={() => void chooseSettings()}>{t(k('choose_folder'))}</Button>}
      {found && busy === null &&
        <Button wrap onClick={() => void importGalvoConfig()} data-testid="bsl-import-config">
          {t('dialog.galvo_config_import.button')}
        </Button>}
    </div>
    {draft && <>
      <p className="font-medium">{t(k('found'))}</p>
      <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5" data-testid="bsl-setup-values">
        {rows.map(([label, value]) => <div key={label} className="contents">
          <dt className="text-bb-text-muted">{label}</dt>
          <dd>{value}</dd>
        </div>)}
      </dl>
      {draft.pen_timing && <Toggle label={t('dialog.device_settings.bsl_use_pen_timing')}
        checked={!!draft.use_pen_timing} disabled={busy !== null}
        onChange={use_pen_timing => setDraft({ ...draft, use_pen_timing })} />}
      <BslParameters galvo={draft.use_pen_timing && draft.pen_timing ? { ...draft.galvo, timing: draft.pen_timing } : draft.galvo} area={draft.area} onAlign={(key, alignment) => {
        setDraft(current => {
          const side = current?.area?.[key];
          if (!current || !side) return current;
          return { ...current, area: { ...current.area, [key]: { ...side, alignment } } };
        });
      }} />
      {draft.unresolved.length > 0 && <div>
        <p className="font-medium">{t(k('missing'))}</p>
        <ul className="font-mono text-bb-text-muted">
          {draft.unresolved.map((field) => <li key={field} className="break-all">{field}</li>)}
        </ul>
        <p className="text-bb-text-muted">{t(k('missing_hint'))}</p>
      </div>}
      {draft.warnings.map((warning, index) => <p key={index} className="text-bb-warning-fg">{warning}</p>)}
      {notices.map((notice, index) => <p key={index} className="text-bb-warning-fg">
        {notice.kind === 'catalog_refused'
          ? t('dialog.device_settings.bsl_setup_notice_catalog_refused', { note: catalogText(notice.note, i18n.language) })
          : notice.kind === 'power_curve_missing'
            ? t('dialog.device_settings.bsl_setup_notice_power_curve_missing', { source: notice.source })
            : t('dialog.device_settings.bsl_setup_notice_power_curve_not_plain', { source: notice.source })}
      </p>)}
      {jobsLater && !jobsOff && <p className="text-bb-text-muted">{t(k('jobs_later'))}</p>}
    </>}

    {found && busy !== 'look' && isOtherLaser && <p className="text-bb-text-muted">
      {t(k('other_laser_note'), { menu: t(k('send_details')) })}
    </p>}

    {found && busy !== 'look' && <TextInput label={t(k('name'))} value={name} maxLength={80}
      onChange={setTypedName} inputWidthClassName="min-w-0 flex-1" />}
    {found && busy !== 'look' && !draft && typedName !== null && (
      <PresetMatches
        query={typedName}
        setup={onSetup ? (target) => {
          onClose();
          onSetup(target);
        } : undefined}
        galvo
        disabled={busy !== null}
      />
    )}

    {error && <p role="alert" className="text-bb-error-fg">{error}</p>}
    {readFailed && busy === null && (
      <DialogNotice tone={DIALOG_TONE.warning} testId="bsl-setup-escalation">
        <div className="space-y-2">
          <p>{t(k(windowsCaptureUnavailable ? 'read_failed_non_windows' : 'read_failed_windows'))}</p>
          {canOpenCapture && (
            <div className="flex flex-wrap gap-1.5">
              <Button tone="primary" onClick={openCaptureWizard} data-testid="bsl-setup-open-capture">
                {t(k('open_capture_wizard'))}
              </Button>
            </div>
          )}
        </div>
      </DialogNotice>
    )}
    <div className="flex flex-wrap justify-end gap-1.5">
      {sendable && busy === null && <Button className="mr-auto" disabled={!name.trim()} onClick={sendDetails}>
        {t('dialog.device_settings.bsl_setup_send_details')}
      </Button>}
      <Button disabled={busy !== null} onClick={() => setFieldCalOpen(true)} data-testid="bsl-open-field-cal">
        {t('dialog.galvo_field_cal.open_button')}
      </Button>
      <Button disabled={busy === 'save'} onClick={onClose}>{t('common.cancel')}</Button>
      <Button tone="primary" disabled={!canSave} busy={busy === 'save'}
        onClick={() => void save()}>{addLabel}</Button>
    </div>
    {fieldCalOpen && (
      <GalvoFieldCalibrationDialog
        onClose={() => setFieldCalOpen(false)}
        initialFieldWidthMm={draft?.galvo.field_width_mm ?? 110}
        initialFieldHeightMm={draft?.galvo.field_height_mm ?? 110}
        swapXy={draft?.galvo.swap_xy ?? false}
        flipX={draft?.galvo.flip_x ?? false}
        flipY={draft?.galvo.flip_y ?? false}
      />
    )}
    {cfgImportReport && (
      <GalvoConfigImportReview
        report={cfgImportReport}
        applying={false}
        error={cfgImportError}
        onCancel={() => {
          setCfgImportReport(null);
          setCfgImportError(null);
        }}
        onConfirm={() => applyConfigReportToDraft(cfgImportReport)}
      />
    )}
  </section>;
}

/** Where each value of an imported galvo profile came from. Closed until asked for. */
export function BslImportedValues({ record }: { record: BslImportRecord }) {
  const { t } = useTranslation();
  const k = (key: string) => `dialog.device_settings.bsl_setup_${key}`;
  return <details className="text-label" data-testid="bsl-imported-values">
    <summary className="cursor-pointer text-bb-text-muted">{t(k('imported_values'))}</summary>
    <ul className="mt-1 space-y-1">
      {record.provenance.map((entry) => <li key={`${entry.field}/${entry.key}`}>
        <span className="font-mono break-all">{entry.field}</span>
        <span className="block text-bb-text-muted break-all">
          {entry.file}, {entry.key}{entry.units ? ` (${entry.units})` : ''}, {t(k(entry.kind))}
        </span>
      </li>)}
    </ul>
    {record.unresolved.length > 0 && <>
      <p className="mt-1 font-medium">{t(k('missing'))}</p>
      <ul className="font-mono text-bb-text-muted">
        {record.unresolved.map((field) => <li key={field} className="break-all">{field}</li>)}
      </ul>
    </>}
  </details>;
}
