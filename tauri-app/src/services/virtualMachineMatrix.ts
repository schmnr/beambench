import { FAULTS, runFaultSuite, summarizeMatrix } from '../utils/virtualMachine';
import { virtualMachineService, type MatrixRow, type VirtualCatalog } from './virtualMachineService';

export interface MatrixReport extends Pick<VirtualCatalog, 'targets' | 'fixtures'> {
  simulation_only: true;
  generated_at: string;
  cancelled: boolean;
  summary: ReturnType<typeof summarizeMatrix>;
  rows: MatrixRow[];
  fault_suites: {
    target_id: string;
    fixture_id: string;
    scenarios: ReturnType<typeof runFaultSuite>;
    error?: string;
  }[];
}

/** Account for every requested cell, including missing replies and cancelled batches. */
export async function runMatrix(
  catalog: VirtualCatalog, signal: AbortSignal, progress: (done: number, total: number) => void,
): Promise<MatrixReport> {
  const { targets, fixtures } = catalog;
  const rows: MatrixRow[] = [];
  const families = targets.filter((target) => target.kind === 'controller');
  const fault_suites: MatrixReport['fault_suites'] = [];
  const total = targets.length + families.length;
  progress(0, total);
  for (let index = 0; index < targets.length; index += 12) {
    const batch = targets.slice(index, index + 12);
    let received: MatrixRow[] = [];
    let error = '';
    if (!signal.aborted) {
      try {
        received = await virtualMachineService.matrix(batch.map(({ id }) => id));
      } catch (e) {
        error = String(e);
      }
    }
    for (const target of batch) {
      for (const fixture of fixtures) {
        rows.push(received.find((r) => r.target_id === target.id && r.fixture_id === fixture.id) ?? {
          target_id: target.id, fixture_id: fixture.id, status: 'untested',
          scope: fixture.id === 'rotary' || fixture.id === 'focus' ? 'synthetic_accessory' : 'standard',
          detail: error, motions: 0, ms: 0, fidelity: '',
        });
      }
    }
    if (!signal.aborted) progress(index + batch.length, total);
  }
  for (const target of families) {
    const result = { target_id: target.id, fixture_id: 'vector' };
    try {
      if (signal.aborted) throw new Error('cancelled');
      const { motions } = await virtualMachineService.trace(target.id, result.fixture_id);
      fault_suites.push({ ...result, scenarios: runFaultSuite(target, motions) });
    } catch (e) {
      fault_suites.push({ ...result, error: String(e), scenarios: FAULTS.map((fault) => ({ fault, status: 'untested' })) });
    }
    if (!signal.aborted) progress(targets.length + fault_suites.length, total);
  }
  return { simulation_only: true, generated_at: new Date().toISOString(), cancelled: signal.aborted,
    targets, fixtures, rows, summary: summarizeMatrix(rows), fault_suites };
}
