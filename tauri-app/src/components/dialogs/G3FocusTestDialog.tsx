import { testPenControls } from '../../commands/testPenControls';
import { draftControls, inRange } from '../../commands/dialogControl';
import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { sourceDisplayName } from '../../canvas/previewSources';
import { useSpeedTimeUnit } from '../../hooks/useSpeedTimeUnit';
import { RotateCcw, Save } from '../../icons';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { useAppStore } from '../../stores/appStore';
import { useMachineStore } from '../../stores/machineStore';
import { useProjectStore } from '../../stores/projectStore';
import type { FocusTestStatus, GalvoProfileSettings, MachineProfile, QualityTestRequest } from '../../types/machine';
import type { GalvoEntrySettings } from '../../types/project';
import { labelWithUnit, lengthUnitLabel } from '../../utils/lengthUnits';
import { displaySpeedToMmMin, speedInputValue, speedStepForUnit, speedUnitLabel } from '../../utils/speedUnits';
import { withFocusCamera } from '../machine/bslUi';
import { GalvoEntryControls } from '../properties/GalvoEntryControls';
import { Button } from '../shared/Button';
import { NumberInput } from '../shared/NumberInput';
import { Select } from '../shared/Select';
import { QUALITY_TEST_FIELD_GRID, QualityTestShell } from './QualityTestShell';

type Props = { profile: MachineProfile; galvo: GalvoProfileSettings; onClose: () => void };
const saveAction = 'save_test';
const rowAction = 'use_test_row';
const resetAction = 'reset_test';
type ReferenceAction = typeof saveAction | typeof resetAction | typeof rowAction;

// A schematic for matching the seven rows to a card at a glance.
// The exact 0.20–0.03 mm line spacing is visible in the zoomable preview.
function FocusRow() {
  return <svg aria-hidden="true" width="96" height="12" viewBox="0 0 96 12" fill="currentColor">
    {[3, 4, 5, 7, 9].map((count, column) => <g key={count}>
      {Array.from({ length: count }, (_, line) => <rect key={line}
        x={column * 16} y={11 * line / (count - 1)} width="12" height="1" />)}
    </g>)}
    <rect x="84" width="12" height="12" />
  </svg>;
}

export function G3FocusTestDialog({ profile, galvo, onClose }: Props) {
  const { t, i18n } = useTranslation();
  const units = useAppStore(s => s.settings?.display_unit) ?? 'mm';
  const speedUnit = useSpeedTimeUnit();
  const ready = useMachineStore(s => s.sessionState === 'ready' && s.machineStatus?.run_state === 'idle');
  const pitch = 2 * Math.abs(galvo.g3_lift_half_mm_pulses ?? 0);
  const steps = [0.1, 0.2, 0.5].filter(step => Math.floor(pitch * step) >= 400);
  const [step, setStep] = useState(steps.includes(0.2) ? 0.2 : steps[0]);
  // Copy only the pen of a visible output line. Pass counts, offsets,
  // wobble, waits and geometry never carry into the test.
  const [seed] = useState(() => {
    const project = useProjectStore.getState().project;
    const used = new Set(project?.objects.filter(o => o.visible !== false).map(o => o.layer_id));
    return project?.layers.filter(l => l.enabled && !l.is_tool_layer && used.has(l.id))
      .flatMap(l => l.entries).find(e => e.output_enabled && e.operation === 'line'
        && (!e.galvo?.source_id || galvo.sources.some(s => s.id === e.galvo?.source_id)));
  });
  const [pen, setPen] = useState<GalvoEntrySettings>({
    source_id: seed?.galvo?.source_id ?? galvo.sources[0]?.id,
    frequency_khz: seed?.galvo?.frequency_khz,
    pulse_width_ns: seed?.galvo?.pulse_width_ns,
  });
  const [speed, setSpeed] = useState(seed?.speed_mm_min ?? 60000);
  const [power, setPower] = useState(seed?.power_percent ?? Math.min(30, profile.max_power_percent));
  const [widthError, setWidthError] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<ReferenceAction | null>(null);
  const [saving, setSaving] = useState(false);
  const [result, setResult] = useState('');
  const source = galvo.sources.find(s => s.id === pen.source_id);
  const name = source ? sourceDisplayName(source, t) || source.id : '';
  const mm = (v: number) => v.toLocaleString(i18n.language, { maximumFractionDigits: 2 });
  const jobState = useMachineStore(s => s.jobProgress?.state);
  const idle = ready && jobState !== 'running' && jobState !== 'paused' && jobState !== 'preparing';
  const [status, setStatus] = useState<FocusTestStatus | null>(null);
  const [selected, setSelected] = useState<{ id: string; row: number } | null>(null);
  const lastTest = useRef<string | undefined>(undefined);
  const [statusError, setStatusError] = useState('');
  const sourceId = source?.id;
  useEffect(() => {
    if (!idle || !sourceId || saving) return;
    let current = true;
    void machineService.bslHeightAction(profile.id, { kind: 'test_status', source: sourceId })
      .then(answer => {
        if (!current || answer?.kind !== 'test_status') return;
        setStatus(answer);
        setStatusError('');
        if (answer.test && answer.test.id !== lastTest.current) {
          setResult('');
          setStep(answer.test.step_mm);
        }
        lastTest.current = answer.test?.id;
      })
      .catch(e => {
        if (!current) return;
        setStatus(null);
        setStatusError(localizeBackendMessage(backendErrorMessage(e)));
      });
    return () => { current = false; };
  }, [idle, profile.id, sourceId, saving, jobState]);
  const test = idle && status?.test?.step_mm === step ? status.test : null;
  const message = result || statusError || (status?.height_mm != null
    ? t('panels.machine.camera.focus_saved_height', { source: name, height: mm(status.height_mm) }) : '');
  const row = test && selected?.id === test.id ? selected.row : null;
  const offset = (n: number) => (n < 4 ? '+' : '') + mm((4 - n) * step);
  const request: QualityTestRequest = { kind: 'g3_focus', profile_id: profile.id,
    step_mm: step, speed_mm_min: speed, power_percent: power, galvo: pen };
  const limit = Math.min(profile.max_power_percent, source?.max_power_percent ?? 100, 100);
  // Mirror the controller's whole-percent fiber settings for both patches.
  const effectivePower = (value: number) => source?.kind === 'fiber'
    ? Math.min(Math.round(value), Math.floor(limit)) : value;
  const squarePower = effectivePower(power / 2);
  const invalid = !source || !steps.includes(step) || !(speed > 0 && power > 0 && power <= limit)
    || squarePower <= 0 || squarePower >= effectivePower(power);

  async function changeTarget(action: ReferenceAction) {
    if (!idle || !source || saving) return;
    const request = action === 'use_test_row'
      ? test && row ? { kind: action, source: source.id, row, test_id: test.id } : null
      : { kind: action, source: source.id };
    if (!request) return;
    setSaving(true);
    setResult('');
    try {
      const answer = await withFocusCamera(() => machineService.bslHeightAction(profile.id, request));
      if (answer.kind === 'saved') setResult(t('panels.machine.camera.focus_saved_height',
        { source: name, height: mm(answer.height_mm) }));
      if (answer.kind === 'restored') setResult([name, t('dialog.focus_test.reset'), '✓'].join(' · '));
    } catch (e) {
      setResult(localizeBackendMessage(backendErrorMessage(e)));
    } finally {
      setSelected(null);
      setStatus(null);
      setSaving(false);
      setConfirm(null);
    }
  }

  const updatePen = (next: GalvoEntrySettings) => {
    if (next.source_id !== sourceId) { setStatus(null); setSelected(null); setResult(''); }
    setPen(next);
  };
  return <QualityTestShell
      controls={testPenControls(draftControls({ speed, power, step, pen, status, result, statusError }, saving || confirm ? {} : {
        speed: v => setSpeed(Math.max(1, v)), power: v => setPower(inRange(v, 0, limit)),
        step: v => { setStep(v); setSelected(null); },
      }, undefined, { step: steps }), saving || confirm ? null : galvo, pen, updatePen)} title={t('dialog.focus_test.title')} toolKind="focus"
    buildRequest={() => request} onClose={() => { if (!saving) onClose(); }} closeDisabled={saving}
    outputActionsGateReason={() => widthError ?? (invalid ? t('dialog.focus_test.check') : null)}
    liveActionsGateReason={() => (saving || confirm) ? (saving ? t('common.loading') : t('dialog.focus_test.pending')) : null}>
    <fieldset className="min-w-0 space-y-2" disabled={saving || !!confirm}>
      <GalvoEntryControls bsl profile={galvo} settings={pen} onWidthError={setWidthError}
        onChange={updatePen} />
      <div className={QUALITY_TEST_FIELD_GRID}>
        <NumberInput label={labelWithUnit(t('dialog.focus_test.speed'), speedUnitLabel(units, speedUnit))}
          value={speedInputValue(speed, units, speedUnit)}
          onChange={v => setSpeed(displaySpeedToMmMin(v, units, speedUnit))}
          min={speedInputValue(1, units, speedUnit)} step={speedStepForUnit(units, speedUnit)} />
        <NumberInput label={t('dialog.focus_test.power')} value={power} onChange={setPower} min={0} max={limit} step={1} />
      </div>
      <Select label={t('panels.machine.jog.step_size_mm')} value={String(step)} onChange={v => { setStep(Number(v)); setSelected(null); }}
        options={steps.map(v => ({ value: String(v), label: [mm(v), lengthUnitLabel()].join(' ') }))} />
    </fieldset>
    <div className="flex items-center gap-4 rounded-bb-control border border-bb-border bg-bb-bg p-3">
      <ol className="grid shrink-0 gap-0.5 font-mono text-hint tabular-nums">
        {Array.from({ length: 7 }, (_, i) => {
          const n = i + 1;
          const content = <><span className="w-4 text-right">{n}</span>
            <FocusRow />
            <span className="w-16 text-right">{offset(n)} {lengthUnitLabel()}</span></>;
          return <li key={n} className={i === 0 ? 'mb-3' : ''}>
            {test ? <Button tone="quiet" aria-pressed={n === row} disabled={saving || !!confirm}
              className="border border-transparent hover:border-bb-border aria-pressed:border-bb-accent aria-pressed:text-bb-accent"
              onClick={() => setSelected(n === row ? null : { id: test.id, row: n })}>
              {content}
            </Button> : <span className={'flex items-center gap-2 ' + (n === 4 ? 'text-bb-accent' : 'text-bb-text-soft')}>
              {content}
            </span>}
          </li>;
        })}
      </ol>
      <p className="text-label text-bb-text-soft">{test ? t('dialog.focus_test.choose') : t('dialog.focus_test.sweep', {
        span: mm(step * 3), power: mm(squarePower),
      })}</p>
    </div>
    {source && <div className="space-y-2 border-t border-bb-border pt-2">
      {confirm && <p className="text-label">{confirm === 'use_test_row' && row
        ? t('dialog.focus_test.move_save', { source: name, row, offset: offset(row) })
        : t(confirm === 'reset_test' ? 'dialog.focus_test.reset_here' : 'dialog.focus_test.save_here', { source: name })}</p>}
      <div className="flex flex-wrap justify-center gap-2">
        {confirm ? <>
          <Button disabled={saving} onClick={() => setConfirm(null)}>{t('common.cancel')}</Button>
          <Button tone="primary" busy={saving} disabled={!idle || saving || (confirm === 'use_test_row' && !row)} onClick={() => void changeTarget(confirm)}>
            {confirm === 'reset_test' ? t('dialog.focus_test.reset') : t('common.save')}
          </Button>
        </> : <>
          {test && <Button disabled={!row} tone="primary" onClick={() => setConfirm(rowAction)}>
            {t('dialog.focus_test.use_row')}
          </Button>}
          {!row && <Button icon={<Save size={14} />} disabled={!idle} onClick={() => setConfirm(saveAction)}>
            {t('panels.machine.camera.focus_save')}
          </Button>}
          <Button icon={<RotateCcw size={14} />} disabled={!idle} onClick={() => setConfirm(resetAction)}>
            {t('dialog.focus_test.reset')}
          </Button>
        </>}
      </div>
      {!confirm && !saving && idle && message &&
        <p role="status" className="text-center text-label">{message}</p>}
    </div>}
  </QualityTestShell>;
}
