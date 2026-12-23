import { sourceDisplayName } from '../../canvas/previewSources';
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ChevronRight, Focus, Ruler, Save } from '../../icons';
import { backendErrorMessage, focusProblem, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import type { BslFocusReference, GalvoProfileSource as Source } from '../../types/machine';
import type { Project } from '../../types/project';
import { markingRows } from '../../utils/marking';
import { isMacPlatform, isWindowsPlatform } from '../../utils/platform';
import { focusCalibration } from './focusCapabilities';
import { Button } from '../shared/Button';
import { ToolButton } from '../shared/ToolButton';
import { useMachineStore } from '../../stores/machineStore';
import { Tooltip } from '../shared/Tooltip';
import { BSL_SUMMARY, BSL_SUMMARY_CARET, withFocusCamera } from './bslUi';

type Result = { text: string; failed: boolean; sourceId?: string; liftRevision?: number } | null;

// Use the same output entries as the marking summary. An omitted source
// inherits the first profile source, but an unrecognized ID never does.
function focusTarget(project: Project | null, sources: Source[]) {
  const used = new Set(project?.objects.filter(o => o.visible !== false).map(o => o.layer_id));
  const rows = markingRows(project?.layers ?? [], undefined, used);
  const ids = new Set(rows
    .filter(({ layer, entry }) => layer.entries[0]?.operation !== 'tool' && entry.operation !== 'tool')
    .map(({ entry }) => entry.galvo?.source_id ?? sources[0]?.id));
  if (!ids.size) return { target: sources[0], mixed: false };
  const active = sources.filter(source => ids.has(source.id));
  // Mixed G3 jobs use one lift height, regardless of pass or profile order.
  const mixed = ids.size > 1;
  const target = mixed ? active.find(source => source.kind === 'fiber') : active[0];
  return { target: active.length === ids.size ? target : undefined, mixed };
}

const STARTING_RECHECK_MS = 3000;

/** The service selects factory autofocus or the legacy saved-reference method. */
export function BslAutofocus({ project = null, sources, ready, liftRevision = 0, onMoved, onBusy, onSetup, manualControls }: {
  project?: Project | null;
  sources: Source[]; ready: boolean;
  // Called after a run that may have moved the lift, whether it succeeded or not.
  manualControls?: ReactNode;
  liftRevision?: number;
  onSetup?(): void;
  onMoved?(): void;
  onBusy?(busy: boolean): void;
}) {
  const { t, i18n } = useTranslation();
  const profileId = useMachineStore(s => s.activeProfileId);
  const [pending, setPending] = useState<'measure' | 'focus' | 'save' | 'confirm' | null>(null);
  const [lastResult, setResult] = useState<Result>(null);
  const [saveResult, setSaveResult] = useState<Result>(null);
  const [reading, setReading] = useState(false);
  const [referenceError, setReferenceError] = useState('');
  // Keep automatic movement unavailable until the selected source is known.
  const [reference, setReference] = useState<BslFocusReference | null>(null);
  const [open, setOpen] = useState(false);
  // Counts saves, so an older answer never replaces what a save just reported.
  const saves = useRef(0);
  const name = (source: Source) => sourceDisplayName(source, t) || source.id;
  const fibers = sources.filter(source => source.kind === 'fiber');

  // Reopening the card or finishing a jog only asks for the cached result.
  // Only an explicit retry should repeat the USB read on this connection.
  const [attempt, setAttempt] = useState(0);
  const lastAttempt = useRef(0);
  useEffect(() => {
    if (!ready) return;
    let current = true;
    setReading(true);
    const asked = saves.current;
    void (async () => {
      // A laser that was just switched on connects before its settings can be
      // read. Keep asking for as long as the service says it is starting.
      let starting: boolean;
      do {
        starting = false;
        try {
          const retry = attempt !== lastAttempt.current;
          lastAttempt.current = attempt;
          const found = await machineService.bslFocusReference(retry);
          if (current && saves.current === asked) {
            setReference(found);
            setReferenceError('');
          }
        } catch (error) {
          const message = backendErrorMessage(error);
          starting = focusProblem(message) === 'focus_starting';
          if (current && saves.current === asked) {
            setReference(null);
            setReferenceError(message);
          }
        } finally {
          if (current) setReading(false);
        }
        if (starting && current) await new Promise(resolve => setTimeout(resolve, STARTING_RECHECK_MS));
      } while (starting && current);
    })();
    return () => { current = false; };
  }, [ready, attempt]);

  const { target, mixed } = useMemo(() => focusTarget(project, sources), [project, sources]);
  const stale = (lastResult?.sourceId && lastResult.sourceId !== target?.id) ||
    (lastResult?.liftRevision !== undefined && lastResult.liftRevision !== liftRevision);
  const result = stale ? null : lastResult;
  const saved = (id: string) => focusCalibration(reference, id) === 'ready';

  const factory = reference?.factory_sources;
  const factoryMode = factory !== undefined;
  const needsConfirmation = reference?.confirm_controller;
  const blocked = !!needsConfirmation || !!reference?.controller_mismatch;
  const canFocus = ready && !reading && !pending && !blocked && reference?.height_table && target &&
    (factoryMode ? reference.imported_distance_mm != null && factory.includes(target.id) : saved(target.id));
  const focusLabel = t('panels.machine.camera.autofocus');

  async function confirmController() {
    if (!ready || pending || !needsConfirmation) return;
    onBusy?.(true);
    setPending('confirm');
    setSaveResult(null);
    setResult(null);
    try {
      const now = await machineService.confirmBslFocusController(needsConfirmation);
      saves.current += 1;
      setReference(now);
    } catch (e) {
      setResult({ text: localizeBackendMessage(backendErrorMessage(e)), failed: true });
    } finally {
      onBusy?.(false);
      setPending(null);
    }
  }

  const canMeasure = ready && !reading && !pending && factoryMode && !blocked && !!profileId
    && !!reference?.height_table && reference.imported_distance_mm != null && factory.length > 0;
  async function measure() {
    if (!canMeasure || !profileId) return;
    onBusy?.(true);
    setPending('measure');
    setResult(null);
    try {
      const reading = await withFocusCamera(() => machineService.bslHeightAction(profileId, { kind: 'measure' }));
      if (reading.kind === 'measured') {
        setResult({ text: t('panels.machine.camera.height_reading', { height: mm(reading.height_mm) }),
          liftRevision, failed: false });
      }
    } catch (e) {
      setResult({ text: localizeBackendMessage(backendErrorMessage(e)), liftRevision, failed: true });
    } finally {
      onBusy?.(false);
      setPending(null);
    }
  }

  async function focus() {
    if (!canFocus || !target) return;
    const source = target;
    onBusy?.(true);
    setPending('focus');
    setSaveResult(null);
    setResult(null);
    try {
      const report = await withFocusCamera(() => machineService.autofocusBsl(source.id));
      const error = Math.abs(report.residual_mm).toLocaleString(i18n.language, { maximumFractionDigits: 2 });
      const summary = factoryMode && !reference?.local_height && !report.test_reference
        ? t('panels.machine.camera.focus_factory_result', { source: name(source), error })
        : t('panels.machine.camera.focus_reference_result', { source: name(source), error });
      setResult({
        sourceId: source.id, liftRevision,
        text: `${summary} ${t('panels.machine.camera.focus_check')}`,
        failed: false,
      });
    } catch (e) {
      setResult({ sourceId: source.id, text: localizeBackendMessage(backendErrorMessage(e)), failed: true });
    } finally {
      onBusy?.(false);
      setPending(null);
      onMoved?.();
    }
  }

  async function save(source: Source, paired = false) {
    if (!ready || pending || !reference?.height_table) return;
    onBusy?.(true);
    setPending('save');
    setResult(null);
    setSaveResult(null);
    try {
      const now = await withFocusCamera(() => paired ? machineService.saveBslFocus(source.id, true) : machineService.saveBslFocus(source.id));
      saves.current += 1;
      setReference(now);
      setSaveResult({ text: t('panels.machine.camera.focus_saved', { source: name(source) }), failed: false });
    } catch (e) {
      setSaveResult({ text: localizeBackendMessage(backendErrorMessage(e)), failed: true });
    } finally {
      onBusy?.(false);
      setPending(null);
    }
  }

  const mm = (value: number) => value.toLocaleString(i18n.language, { maximumFractionDigits: 2 });
  // Highlight discrepancies larger than a full 2 mm autofocus step.
  // This is a visual warning only. Each source has its own camera offset.
  const imported = reference?.imported_distance_mm;
  const focusHint = reference?.local_height && target
    ? `${name(target)} · ${t('panels.machine.camera.height_local')}`
    : factoryMode && target && imported != null && factory.includes(target.id)
      ? `${name(target)} · ${t('panels.machine.camera.focus_imported', { distance: mm(imported) })}`
      : target ? `${focusLabel} · ${name(target)}` : focusLabel;
  const checkDistance = !factoryMode && imported != null && sources.some(source => {
    const height = reference?.saved_heights_mm?.[source.id];
    return height != null && Math.abs(height - imported) > 2;
  });
  const saveLabel = t('panels.machine.camera.focus_save');
  const savedNames = sources.filter(source => saved(source.id)).map(name);
  const noneSaved = !factoryMode && reference !== null && savedNames.length === 0;
  const missingTarget = !factoryMode && target && reference && !blocked && !saved(target.id);
  const incomplete = factoryMode && !blocked && (!reference?.height_table || imported == null);
  const issue = focusProblem(referenceError);
  const setup = incomplete || issue === 'focus_table_missing' || issue === 'focus_setup_required';
  const problem = incomplete
    ? t(reference?.height_table ? 'panels.machine.camera.focus_invalid_distance' : 'panels.machine.camera.focus_no_height_table')
    : referenceError && localizeBackendMessage(referenceError);
  return <div className="space-y-1.5">
    {reading && ready ? <p role="status" className="text-bb-text-muted">
      {t('dialog.device_settings.bsl_setup_reading')}
    </p> : problem && <div className="flex flex-wrap items-center justify-center gap-2">
      {issue === 'focus_starting'
        ? <p role="status" className="text-bb-text-muted">{problem}</p>
        : <p role="alert" className="text-bb-warning-fg">{problem}</p>}
      {setup && onSetup && <Button wrap disabled={!ready || !!pending} onClick={onSetup}>
        {t('dialog.device_settings.bsl_setup_this_laser')}
      </Button>}
      {!issue && !incomplete && <Button disabled={!ready || !!pending} onClick={() => {
        setReferenceError('');
        setReference(null);
        setAttempt(value => value + 1);
      }}>{t('dialog.onboarding.try_again')}</Button>}
    </div>}
    {missingTarget && !noneSaved &&
      <p className="text-bb-warning-fg">{name(target)} · {t('panels.machine.camera.focus_none_saved')}</p>}
    {needsConfirmation && <>
      <p role="note" className="text-bb-warning-fg">{t('panels.machine.camera.focus_confirm_help')}</p>
      <Button centered wrap disabled={!ready || pending !== null} onClick={() => void confirmController()}>
        {t('panels.machine.camera.focus_confirm')}
      </Button>
    </>}
    {reference?.controller_mismatch &&
      <p role="alert" className="text-bb-warning-fg">{t('panels.machine.camera.focus_other_laser')}</p>}
    {checkDistance && <p role="alert" className="text-bb-warning-fg">
      {t('panels.machine.camera.focus_compare')}
    </p>}
    {!target && <p role="alert" className="text-bb-warning-fg">{t('dialog.preview.source_unknown')}</p>}
    {target && mixed && <p className="text-bb-text-muted">{t('panels.machine.camera.focus_mixed')}</p>}
    {factoryMode && target && !blocked && !incomplete && !factory.includes(target.id) &&
      <p role="alert" className="text-bb-warning-fg">{reference?.separate_diode_focus && target.kind === 'diode'
        ? t('panels.machine.camera.focus_diode_manual')
        : t('panels.machine.camera.focus_factory_blocked')}</p>}
    <div className="flex flex-wrap items-center justify-center gap-1.5">
      <Tooltip label={focusHint}>
        <Button tone="tint" wrap disabled={!canFocus}
          icon={<Focus size={16} aria-hidden />} onClick={() => void focus()}>
          {focusLabel}
        </Button>
      </Tooltip>
      {factoryMode && <ToolButton label={t('panels.machine.camera.height_measure')}
        icon={<Ruler size={16} aria-hidden />} disabled={!canMeasure} busy={pending === 'measure'}
        onClick={() => void measure()} />}
      {manualControls}
    </div>
    {(pending === 'focus' || result) && <p role={result?.failed ? 'alert' : 'status'} className={result?.failed ? 'text-bb-warning-fg' : 'text-bb-text-muted'}>
      {pending === 'focus' ? t('panels.machine.camera.focus_measuring') : result?.text}
    </p>}
    {reference && !factoryMode && <details className="group space-y-1.5" open={open || noneSaved || blocked || !!missingTarget}
      onToggle={event => setOpen(event.currentTarget.open)}>
      <summary className={BSL_SUMMARY}>
        <ChevronRight size={12} aria-hidden className={BSL_SUMMARY_CARET} />
        {t('panels.machine.camera.focus_position')}
      </summary>
      {reference?.imported_distance_mm != null && !blocked && (
        <div className="space-y-1 text-bb-text-muted">
          <p>{t('panels.machine.camera.focus_imported', { distance: mm(reference.imported_distance_mm) })}</p>
          {sources.map(source => {
            const height = reference.saved_heights_mm?.[source.id];
            return height == null ? null : <p key={source.id}>
              {t('panels.machine.camera.focus_saved_height', { source: name(source), height: mm(height) })}
            </p>;
          })}
        </div>
      )}
      <p className="text-bb-text-muted">{t('panels.machine.camera.focus_position_help')}</p>
      {reference !== null && <p className="text-bb-text-muted">
        {savedNames.length > 0
          ? t('panels.machine.camera.focus_saved_for', { sources: savedNames.join(', ') })
          : t('panels.machine.camera.focus_none_saved')}
      </p>}
      {reference?.height_table === false
        ? <p role="note" className="text-bb-warning-fg">{t('panels.machine.camera.focus_no_height_table')}</p>
        : <>
          <p className="text-bb-text-muted">{saveLabel}</p>
          <div className="flex flex-wrap justify-center gap-1.5">
            {sources.map(source => <Button key={source.id} wrap disabled={!ready || pending !== null || !reference?.height_table}
              aria-label={`${saveLabel} · ${name(source)}`}
              icon={<Save size={14} aria-hidden />} onClick={() => void save(source)}>
              {name(source)}
            </Button>)}
          </div>
          {(isMacPlatform() || isWindowsPlatform()) && fibers.map(source => (
            <Button key={source.id} centered wrap disabled={!ready || pending !== null || !reference?.height_table || blocked}
              onClick={() => void save(source, true)}>
              {t('panels.machine.camera.focus_save_pair')}{fibers.length > 1 && ` · ${name(source)}`}
            </Button>
          ))}
        </>}
      <p role="status" className={saveResult?.failed ? 'text-bb-warning-fg' : 'text-bb-text-muted'}>
        {pending === 'save' ? t('panels.machine.camera.focus_saving') : saveResult?.text}
      </p>
    </details>}
  </div>;
}
