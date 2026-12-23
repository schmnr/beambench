import { useEffect, useRef, useState } from 'react';
import { labels, faultNames } from './labels';
import { CircleCheck, CircleX, Download, Play } from '../../../icons';
import { runMatrix, type MatrixReport } from '../../../services/virtualMachineMatrix';
import { virtualMachineService, type UnsupportedReason, type VirtualCatalog, type VirtualTarget } from '../../../services/virtualMachineService';
import { FAULTS, matrixOutcome, matrixReason } from '../../../utils/virtualMachine';
import { DialogButton, DialogNotice } from '../../shared/DialogPrimitives';

type Result = ReturnType<typeof matrixOutcome>;
const resultLabels = {
  standard_passed: 'Standard pass',
  synthetic_passed: 'Accessory pass',
  failed: 'Fail',
  unsupported: 'Unsupported',
  untested: 'Not run',
} satisfies Record<Result, string>;
const reasonLabels = {
  hardware_limit: 'Hardware limit',
  driver_unsupported: 'Driver limitation',
  simulator_gap: 'Simulator gap',
  unverified: 'Unverified',
  mode_restriction: 'Mode restriction',
} satisfies Record<UnsupportedReason, string>;
const outcomes = Object.keys(resultLabels) as Result[];
const reasons = Object.keys(reasonLabels) as UnsupportedReason[];
const pageSize = 50;

function Outcome({ status }: { status: Result | 'passed' }) {
  const passed = status === 'passed' || status === 'standard_passed' || status === 'synthetic_passed';
  const label = status === 'passed' ? 'Pass' : resultLabels[status];
  return (
    <span className={`inline-flex items-center gap-1 font-medium ${
      passed ? 'text-bb-success-fg' : status === 'failed' ? 'text-bb-error-fg' : 'text-bb-text-muted'
    }`}>
      {passed && <CircleCheck size={14} aria-hidden />}
      {status === 'failed' && <CircleX size={14} aria-hidden />}
      {label}
    </span>
  );
}

export function ReleaseMatrix({ catalog, inspect }: {
  catalog: VirtualCatalog;
  inspect: (target: VirtualTarget, fixture: string) => void;
}) {
  const [report, setReport] = useState<MatrixReport>();
  const [progress, setProgress] = useState<{ done: number; total: number }>();
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState('');
  const [filter, setFilter] = useState<Result>();
  const [reason, setReason] = useState<UnsupportedReason>();
  const [limit, setLimit] = useState(pageSize);
  const running = useRef<AbortController | null>(null);
  useEffect(() => () => { running.current?.abort(); running.current = null; }, []);

  const run = async () => {
    if (running.current) return;
    const controller = new AbortController();
    running.current = controller;
    setReport(undefined);
    setError('');
    setSaved(false);
    setFilter(undefined);
    setReason(undefined);
    setLimit(pageSize);
    try {
      const next = await runMatrix(catalog, controller.signal, (done, total) => setProgress({ done, total }));
      if (running.current === controller) setReport(next);
    } catch (e) {
      setError(String(e));
    } finally {
      running.current = null;
      setProgress(undefined);
    }
  };
  const saveReport = async () => {
    setSaving(true);
    setSaved(false);
    setError('');
    try { setSaved(await virtualMachineService.saveReport(report)); }
    catch (e) { setError(String(e)); }
    finally { setSaving(false); }
  };
  const targets = new Map(catalog.targets.map((target) => [target.id, target]));
  const fixtures = new Map(catalog.fixtures.map((fixture) => [fixture.id, fixture.name]));
  const matching = report?.rows.filter((row) =>
    (!filter || matrixOutcome(row) === filter) && (!reason || matrixReason(row) === reason)) ?? [];
  const faults = report?.fault_suites.flatMap((suite) => suite.scenarios) ?? [];
  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-bb-panel bg-bb-panel p-3 shadow-bb-panel">
        <div>
          <h3 className="text-title">{labels.matrix}</h3>
          <p className="mt-1 text-bb-text-muted">
            {`${targets.size} targets × ${fixtures.size} jobs · ${FAULTS.length} fault checks per controller`}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {report && (
            <DialogButton icon={<Download size={15} />} disabled={saving} onClick={() => void saveReport()}>
              {labels.saveReportToFile}
            </DialogButton>
          )}
          {progress ? (
            <DialogButton onClick={() => running.current?.abort()}>{labels.cancel}</DialogButton>
          ) : (
            <DialogButton tone="primary" disabled={saving} icon={<Play size={14} />} onClick={() => void run()}>
              {labels.simulate}
            </DialogButton>
          )}
        </div>
      </div>
      <p className="text-bb-text-muted">{labels.coverage}</p>
      {progress && <div className="flex items-center gap-3" role="status">
        <progress className="flex-1 accent-bb-accent" aria-label={labels.matrix} max={progress.total} value={progress.done} />
        {progress.done} / {progress.total}
      </div>}
      {error && <DialogNotice tone="error" role="alert">{error}</DialogNotice>}
      {saved && <DialogNotice tone="success">{labels.saved}</DialogNotice>}
      {report?.cancelled && <DialogNotice tone="warning">{labels.cancelled}</DialogNotice>}
      {!report && !progress && (
        <div className="grid gap-3" style={{ gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))' }}>
          <section className="rounded-bb-panel bg-bb-panel p-3 shadow-bb-panel">
            <h4 className="mb-2 text-title">{labels.fixture}</h4>
            {catalog.fixtures.map((item) => <div className="border-t border-bb-border py-2" key={item.id}>{item.name}</div>)}
          </section>
          <section className="rounded-bb-panel bg-bb-panel p-3 shadow-bb-panel">
            <h4 className="mb-2 text-title">{labels.faults}</h4>
            {FAULTS.map((fault) => <div className="border-t border-bb-border py-2" key={fault}>{faultNames[fault]}</div>)}
          </section>
          <section className="rounded-bb-panel bg-bb-panel p-3 shadow-bb-panel">
            <h4 className="mb-2 text-title">{labels.controller}</h4>
            {catalog.targets.filter((item) => item.kind === 'controller').map((item) =>
              <div className="border-t border-bb-border py-2" key={item.id}>{item.name}</div>)}
          </section>
        </div>
      )}
      {report && <>
        <details className="rounded-bb-panel bg-bb-panel p-3 shadow-bb-panel"
          open={faults.some((row) => row.status !== 'passed')}>
          <summary className="cursor-pointer font-medium">
            {labels.faults} · {faults.filter((s) => s.status === 'passed').length} / {faults.length}
          </summary>
          {report.fault_suites.map((suite) => (
            <section key={suite.target_id} className="mt-2 border-t border-bb-border pt-2">
              <h4 className="font-semibold">{targets.get(suite.target_id)?.name}</h4>
              {suite.error && <p className="break-words text-bb-error-fg">{suite.error}</p>}
              <dl className="mt-1 grid gap-x-5 gap-y-1" style={{ gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))' }}>
                {suite.scenarios.map((item) => (
                  <div key={item.fault} className="flex justify-between gap-1">
                    <dt>{faultNames[item.fault]}</dt><dd><Outcome status={item.status} /></dd>
                  </div>
                ))}
              </dl>
            </section>
          ))}
        </details>
        <div className="flex flex-wrap gap-2">
          {outcomes.map((status) => (
            <DialogButton key={status} aria-pressed={filter === status}
              className={filter === status ? 'ring-2 ring-bb-accent' : ''}
              disabled={!report.summary[status]}
              onClick={() => { setFilter(filter === status ? undefined : status); setReason(undefined); setLimit(pageSize); }}>
              <Outcome status={status} /> {report.summary[status]}
            </DialogButton>
          ))}
        </div>
        {filter === 'unsupported' && (
          <div className="flex flex-wrap items-center gap-2" role="group" aria-label={labels.exclusions}>
            {reasons.filter((key) => report.summary.by_reason[key]).map((key) => (
              <DialogButton key={key} aria-pressed={reason === key}
                tone={reason === key ? 'primary' : 'secondary'}
                onClick={() => { setReason(reason === key ? undefined : key); setLimit(pageSize); }}>
                {reasonLabels[key]} · {report.summary.by_reason[key]}
              </DialogButton>
            ))}
          </div>
        )}
        <div className="overflow-x-auto rounded-bb-panel bg-bb-panel px-3 shadow-bb-panel">
          <table className="w-full text-left text-label">
            <thead className="text-bb-text-muted"><tr>
              <th className="py-2">{labels.machine}</th>
              <th>{labels.fixture}</th>
              <th>{labels.report}</th>
              <th>{labels.trace}</th>
            </tr></thead>
            <tbody>
              {matching.slice(0, limit).map((row) => {
                const target = targets.get(row.target_id)!;
                return (
                  <tr className="border-t border-bb-border [&>td]:py-2 [&>td]:pr-3" key={JSON.stringify([row.target_id, row.fixture_id])}>
                    <td>{target.name}<div className="text-hint text-bb-text-muted">
                      {target.driver}{target.preset_name && target.preset_name !== target.name && ` · ${target.preset_name}`}
                    </div></td>
                    <td>{fixtures.get(row.fixture_id)}
                      {row.scope === 'synthetic_accessory' && <div className="text-hint text-bb-text-muted">{labels.accessory}</div>}
                    </td>
                    <td className="max-w-md [overflow-wrap:anywhere]">
                      <Outcome status={matrixOutcome(row)} />
                      {row.status === 'unsupported' && <span className="font-medium">{` · ${reasonLabels[matrixReason(row)]}`}</span>}
                      {row.detail && <div>{row.detail}</div>}
                      <div className="text-hint text-bb-text-muted">{row.fidelity}</div>
                    </td>
                    <td><DialogButton disabled={!row.motions} onClick={() => inspect(target, row.fixture_id)}>
                      {`Steps · ${row.motions}`} · {`${(row.ms / 1000).toFixed(2)} s`}
                    </DialogButton></td>
                  </tr>
                );
              })}
            </tbody>
          </table>
          {matching.length > limit && <DialogButton className="my-2" onClick={() => setLimit(limit + pageSize)}>
            {labels.next} · {limit} / {matching.length}
          </DialogButton>}
        </div>
      </>}
    </div>
  );
}
