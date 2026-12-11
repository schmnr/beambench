import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { useAppStore } from '../../stores/appStore';
import { useMachineStore } from '../../stores/machineStore';
import type {
  G3ImportRecord, G3LibraryDir, G3SetupCandidates, G3SetupDraft,
} from '../../types/machine';
import { lengthUnitLabel, mmToDisplay, roundDisplayLength } from '../../utils/lengthUnits';
import { G3_BTN, G3_CARD, G3_PRIMARY_BTN } from './g3Ui';

const failure = (error: unknown) => localizeBackendMessage(backendErrorMessage(error));
const DEFAULT_NAME = 'Gweike G3';
const OTHER_LASER_NAME = 'BSL galvo laser';

/**
 * Adds a Gweike G3 as a machine. Where this computer can read the laser's own
 * saved settings it shows what it found and saves a complete machine. Where it
 * cannot, it still adds a named G3 with standard values. `onAdded` runs after
 * the machine is saved, so the caller can show where it went.
 *
 * The board cannot say which laser it is in. The owner of another laser with
 * the same board says so here, and that machine is saved as Experimental.
 */
export function G3Setup({ onClose, onAdded }: { onClose: () => void; onAdded?: () => void }) {
  const { t, i18n } = useTranslation();
  const displayUnit = useAppStore((state) => state.settings?.display_unit) ?? 'mm';
  const adoptG3Machine = useMachineStore((state) => state.adoptG3Machine);
  const [found, setFound] = useState<G3SetupCandidates | null>(null);
  const [draft, setDraft] = useState<G3SetupDraft | null>(null);
  const [library, setLibrary] = useState<G3LibraryDir | null>(null);
  const [name, setName] = useState(DEFAULT_NAME);
  const [otherLaser, setOtherLaser] = useState(false);
  const [busy, setBusy] = useState<'look' | 'read' | 'save' | null>('look');
  const [error, setError] = useState('');
  // Settings that cannot be read must not keep a laser from being added.
  const [readFailed, setReadFailed] = useState(false);
  const titleId = useId();
  const nameId = useId();
  const card = useRef<HTMLElement>(null);
  // A click must never look like it did nothing: keep the whole card in view,
  // again once it has grown to show what was found.
  useEffect(() => { card.current?.scrollIntoView?.({ block: 'nearest' }); }, [found, draft]);
  // Settings with one laser source are not a G3's: suggest the other name,
  // unless the owner typed their own.
  const draftSources = draft?.galvo.sources.length;
  useEffect(() => {
    if (draftSources === 1) setName((current) => (current === DEFAULT_NAME ? OTHER_LASER_NAME : current));
  }, [draftSources]);

  async function read(dir: string, libraryDir: string | null) {
    setBusy('read');
    setError('');
    setReadFailed(false);
    try {
      setDraft(await machineService.inspectG3Import(dir, libraryDir));
    } catch (e) {
      setError(failure(e));
      setReadFailed(true);
    } finally {
      setBusy(null);
    }
  }

  async function readLaser() {
    setBusy('read');
    setError('');
    setReadFailed(false);
    try {
      setDraft(await machineService.readG3FromBoard());
    } catch (e) {
      setError(failure(e));
      setReadFailed(true);
    } finally {
      setBusy(null);
    }
  }

  useEffect(() => {
    let current = true;
    void (async () => {
      try {
        const candidates = await machineService.discoverG3Setup();
        if (!current) return;
        const known = candidates.library_dirs[0] ?? null;
        setFound(candidates);
        setLibrary(known);
        // One set of saved settings needs no choice: read it straight away.
        if (candidates.import_supported && candidates.parameter_roots.length === 1) {
          const read = await machineService.inspectG3Import(candidates.parameter_roots[0].dir, known?.dir ?? null);
          if (current) setDraft(read);
        }
      } catch (e) {
        // Only reading can fail once the search has answered.
        if (current) { setError(failure(e)); setReadFailed(true); }
      } finally {
        if (current) setBusy(null);
      }
    })();
    return () => { current = false; };
  }, []);

  async function chooseLibrary() {
    setError('');
    try {
      const dir = await machineService.pickFolder(t('dialog.device_settings.g3_setup_library'));
      if (dir) setLibrary(await machineService.inspectG3Library(dir));
    } catch (e) {
      setError(failure(e));
    }
  }

  async function chooseSettings() {
    setError('');
    try {
      const dir = await machineService.pickFolder(t('dialog.device_settings.g3_setup'));
      if (dir) await read(dir, library?.dir ?? null);
    } catch (e) {
      setError(failure(e));
    }
  }

  async function save() {
    if (!found) return;
    setBusy('save');
    setError('');
    try {
      const libraryDir = found.jobs_supported ? library?.dir ?? null : null;
      const profile = draft
        ? await machineService.applyG3Import({ ...draft, library_dir: libraryDir ?? draft.library_dir ?? null }, name, isOtherLaser)
        : await machineService.addBasicG3(name, libraryDir, otherLaser);
      await adoptG3Machine(profile);
      onClose();
      onAdded?.();
    } catch (e) {
      setError(failure(e));
      setBusy(null);
    }
  }

  const k = (key: string) => `dialog.device_settings.g3_setup_${key}`;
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
  // Jobs need a lens map per source where the controller library does not
  // run them. Setup works one out unless the laser's table is of a kind
  // Beam Bench cannot follow yet, and then says why.
  const areaSources = [draft?.area?.red, draft?.area?.blue].filter((source) => source != null);
  const jobsLater = !!found && !found.jobs_supported && areaSources.some((source) => source.lens_map == null);
  // With a lens map for every source, jobs run directly over USB and the
  // controller library is optional.
  const libraryNeeded = !!draft && !(areaSources.length > 0 && areaSources.every((source) => source.lens_map != null));
  // Every G3 has two laser sources, so settings with one are another laser's.
  const oneSource = draft?.galvo.sources.length === 1;
  const isOtherLaser = otherLaser || oneSource;
  const canSave = !!found && busy === null && name.trim() !== '' && (!!draft || !found.import_supported || roots.length === 0 || readFailed);
  const addLabel = draft || isOtherLaser
    ? t('common.save')
    : t(found?.jobs_supported ? k('add') : k('add_status_only'));

  /** Swap the suggested name with the choice, unless the owner typed their own. */
  function chooseOtherLaser(other: boolean) {
    setOtherLaser(other);
    setName((current) => current === (other ? DEFAULT_NAME : OTHER_LASER_NAME)
      ? (other ? OTHER_LASER_NAME : DEFAULT_NAME)
      : current);
  }

  return <section ref={card} role="group" aria-labelledby={titleId} className={G3_CARD} data-testid="g3-setup">
    <h3 id={titleId} className="text-sm font-semibold text-bb-text">{t('dialog.device_settings.g3_setup')}</h3>
    {busy === 'look' && <p role="status">{t(k('looking'))}</p>}
    {busy === 'read' && <p role="status">{t(k('reading'))}</p>}

    {found && !draft && busy !== 'read' && <>
      {fromLaser && <div className="space-y-1">
        <button type="button" className={G3_PRIMARY_BTN} onClick={() => void readLaser()}>{t(k('read_laser'))}</button>
        <p className="text-bb-text-muted">{t(k('read_laser_hint'))}</p>
      </div>}
      {!found.import_supported && !fromLaser && <p className="text-bb-text-muted">
        {t(found.jobs_supported ? k('not_ready') : k('status_only'))}
      </p>}
      {found.import_supported && roots.length === 0 && <>
        {!fromLaser && <p className="text-bb-text-muted">{t(k('none_found'))}</p>}
        <button type="button" className={G3_BTN} onClick={() => void chooseSettings()}>{t(k('choose_folder'))}</button>
      </>}
      {/* One set is read without asking. It is listed only if that read failed, to try again. */}
      {found.import_supported && roots.length > 0 && <>
        {roots.length > 1 && <p>{t(k('choose_settings'))}</p>}
        <ul className="space-y-1">
          {roots.map((root) => <li key={root.dir}>
            <button type="button" className="flex w-full flex-col items-start rounded border border-bb-border bg-bb-surface-2 px-2 py-1.5 text-left text-xs text-bb-text hover:bg-bb-hover"
              onClick={() => void read(root.dir, library?.dir ?? null)}>
              <span className="break-all">{root.dir}</span>
              {root.modified && <time dateTime={root.modified} className="text-bb-text-muted">
                {new Date(root.modified).toLocaleString(i18n.language)}
              </time>}
            </button>
          </li>)}
        </ul>
        {readFailed && <p className="text-bb-text-muted">{t(k('read_failed'))}</p>}
      </>}
    </>}

    {draft && <>
      <p className="font-medium">{t(k('found'))}</p>
      <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5" data-testid="g3-setup-values">
        {rows.map(([label, value]) => <div key={label} className="contents">
          <dt className="text-bb-text-muted">{label}</dt>
          <dd>{value}</dd>
        </div>)}
      </dl>
      {draft.unresolved.length > 0 && <div>
        <p className="font-medium">{t(k('missing'))}</p>
        <ul className="font-mono text-bb-text-muted">
          {draft.unresolved.map((field) => <li key={field} className="break-all">{field}</li>)}
        </ul>
        <p className="text-bb-text-muted">{t(k('missing_hint'))}</p>
      </div>}
      {draft.warnings.map((warning, index) => <p key={index} className="text-bb-warning-fg">{warning}</p>)}
      {jobsLater && <p className="text-bb-text-muted">{t(k('jobs_later'))}</p>}
    </>}

    {found?.jobs_supported && busy !== 'look' && <div className="space-y-1">
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-bb-text-muted">{t(k('library'))}</span>
        <span className="min-w-0 flex-1 break-all">{library ? library.dir : missingValue}</span>
        <button type="button" className={G3_BTN} onClick={() => void chooseLibrary()}>{t(k('choose_folder'))}</button>
      </div>
      {!library && <p className="text-bb-text-muted">
        {t(libraryNeeded ? k('library_needed_jobs') : k('library_optional'))}
      </p>}
      {library && found.library_dirs.length > 0 && found.library_dirs[0].dir !== library.dir && (
        <p className="text-bb-text-muted">{t(k('library_restart'))}</p>
      )}
    </div>}

    {found && busy !== 'look' && <div className="space-y-1">
      <label className="flex items-center gap-2">
        <input type="checkbox" checked={isOtherLaser} disabled={oneSource}
          onChange={(event) => chooseOtherLaser(event.currentTarget.checked)} />
        <span>{t(k('other_laser'))}</span>
      </label>
      {isOtherLaser && <p className="text-bb-text-muted">
        {t(k('other_laser_note'), { menu: `${t('menus.help.label')} > ${t('dialog.feedback.title_bug')}` })}
      </p>}
    </div>}

    {found && busy !== 'look' && <label htmlFor={nameId} className="flex items-center gap-2">
      <span className="text-bb-text-muted">{t(k('name'))}</span>
      <input id={nameId} type="text" value={name} maxLength={80}
        onChange={(event) => setName(event.currentTarget.value)}
        className="min-w-0 flex-1 rounded border border-bb-border bg-bb-surface-2 px-1.5 py-1 text-bb-text" />
    </label>}

    {error && <p role="alert" className="text-bb-error-fg">{error}</p>}
    <div className="flex justify-end gap-1.5">
      <button type="button" className={G3_BTN} disabled={busy === 'save'} onClick={onClose}>{t('common.cancel')}</button>
      <button type="button" className={G3_PRIMARY_BTN} disabled={!canSave} aria-busy={busy === 'save'}
        onClick={() => void save()}>{addLabel}</button>
    </div>
  </section>;
}

/** Where each value of an imported G3 profile came from. Closed until asked for. */
export function G3ImportedValues({ record }: { record: G3ImportRecord }) {
  const { t } = useTranslation();
  const k = (key: string) => `dialog.device_settings.g3_setup_${key}`;
  return <details className="text-xs" data-testid="g3-imported-values">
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
