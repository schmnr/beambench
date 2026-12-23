import { useEffect, useRef, useState } from 'react';
import { labels, faultNames } from './labels';
import { CircleCheck, CircleX, Download, Play } from '../../../icons';
import { runMatrix, type MatrixReport } from '../../../services/virtualMachineMatrix';
import { virtualMachineService, type MatrixRow, type VirtualCatalog, type VirtualTarget } from '../../../services/virtualMachineService';
import { FAULTS } from '../../../utils/virtualMachine';
import { DialogButton, DialogNotice } from '../../shared/DialogPrimitives';

const statusLabels = {
  passed: 'Pass',
  failed: 'Fail',
  unsupported: 'Unsupported',
  untested: 'Not run',
} as const;
const statuses = Object.keys(statusLabels) as MatrixRow['status'][];
const pageSize = 50;

function Outcome({ status }: { status: MatrixRow['status'] }) {
  return (
    <span className={`inline-flex items-center gap-1 font-medium ${
      status === 'passed' ? 'text-bb-success-fg' : status === 'failed' ? 'text-bb-error-fg' : 'text-bb-text-muted'
    }`}>
      {status === 'passed' && <CircleCheck size={14} aria-hidden />}
      {status === 'failed' && <CircleX size={14} aria-hidden />}
      {statusLabels[status]}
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
  const [filter, setFilter] = useState<MatrixRow['status']>();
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
  const matching = report?.rows.filter((row) => !filter || row.status === filter) ?? [];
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
          {statuses.map((status) => (
            <DialogButton key={status} aria-pressed={filter === status}
              className={filter === status ? 'ring-2 ring-bb-accent' : ''}
              onClick={() => { setFilter(filter === status ? undefined : status); setLimit(pageSize); }}>
              <Outcome status={status} /> {report.rows.filter((item) => item.status === status).length}
            </DialogButton>
          ))}
        </div>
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
                    <td>{target.name}<div className="text-hint text-bb-text-muted">{target.driver}</div></td>
                    <td>{fixtures.get(row.fixture_id)}</td>
                    <td className="max-w-md [overflow-wrap:anywhere]">
                      <Outcome status={row.status} /> {row.detail}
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
