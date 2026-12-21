import { beforeEach, afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen, act, waitFor, fireEvent, cleanup } from '@testing-library/react';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import { makeJobProgress, makeMachineProfile } from '../../../test-utils/projectFixtures';
import { machineService } from '../../../services/machineService';
import { feedbackService } from '../../../services/feedbackService';
import { invoke } from '../../../services/invoke';
import { ExperimentalDriverLink, FirstUsePanel } from '../FirstUsePanel';
import * as session from '../../../services/firstUse';
import type { MachineRuntimeState } from '../../../types/machine';

vi.mock('../../../services/invoke', () => ({ invoke: vi.fn() }));
const runtime: MachineRuntimeState = {
  controller_family: 'gcode',
  controller_model: null,
  controller_driver: 'grbl',
  controller_selection: null,
  experimental_mode: true,
  product_tier: 'experimental',
  evidence_state: 'emulated',
  session_state: 'ready',
  transport_kind: 'serial',
  capabilities: null,
};
const id = session.identity('p', runtime);
function click(name: RegExp) {
  fireEvent.click(screen.getByRole('button', { name }));
}
const start = () => session.begin('p', false);
beforeEach(() => {
  localStorage.clear();
  useMachineStore.setState({
    activeProfileId: 'p',
    profiles: [makeMachineProfile({ id: 'p' })],
    sessionState: 'ready',
    connectionPreview: false,
    activeJobPurpose: null,
    jobProgress: null,
    firstUseRuntime: runtime,
    connectedPort: 'COM18',
  });
  session.useFirstUse.setState({
    current: undefined,
    series: undefined,
    armed: undefined,
    traffic: undefined,
    review: undefined,
    reading: false,
    revision: 0,
  });
  vi.mocked(invoke).mockResolvedValue(null);
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});
describe('first-use driver check', () => {
  it('offers experimental drivers a dismissible route to Diagnostics without arming a recording', () => {
    const open = vi.fn();
    const view = render(<ExperimentalDriverLink onOpen={open} />);
    click(/Optional driver check/);
    expect(open).toHaveBeenCalledOnce();
    expect(session.useFirstUse.getState().armed).toBeUndefined();
    click(/Skip this offer/);
    expect(screen.queryByText('Optional driver check')).toBeNull();
    view.rerender(<FirstUsePanel diagnostics />);
    expect(screen.getByText('Optional driver check')).toBeTruthy();
  });

  it('centers the compact driver check and opens the offer without recording', () => {
    useMachineStore.setState({ firstUseRuntime: { ...runtime, product_tier: 'supported' } });
    const view = render(<FirstUsePanel />);
    expect(screen.queryByRole('button', { name: 'Optional driver check' })).toBeNull();
    view.rerender(<FirstUsePanel diagnostics />);
    const check = screen.getByRole('button', { name: 'Optional driver check' });
    expect(check.classList.contains('mx-auto')).toBe(true);
    expect(check.classList.contains('w-fit')).toBe(true);
    fireEvent.click(check);
    expect(screen.getByRole('button', { name: 'Record next job' })).toBeDefined();
    expect(session.useFirstUse.getState().armed).toBeUndefined();
  });

  it('records only one opted-in normal job, discards drafts and requires new consent for a retry', async () => {
    const view = render(<FirstUsePanel diagnostics />);
    const job = vi
      .spyOn(machineService, 'startJob')
      .mockResolvedValue(makeJobProgress({ state: 'running', sent_lines: 4 }));
    vi.spyOn(useProjectStore.getState(), 'advanceAutoVariableText').mockResolvedValue(false);
    click(/Record next job/);
    view.rerender(<><FirstUsePanel diagnostics /><FirstUsePanel /></>);
    expect(screen.getAllByRole('button', { name: 'Cancel recording' })).toHaveLength(1);
    expect(job).not.toHaveBeenCalled();
    act(() =>
      useMachineStore.setState({
        activeJobPurpose: 'frame',
        jobProgress: makeJobProgress({ state: 'completed' }),
      }),
    );
    expect(session.useFirstUse.getState().review).toBeUndefined();
    act(() => useMachineStore.setState({ activeJobPurpose: null }));
    await act(async () => useMachineStore.getState().startJob());
    expect(job).toHaveBeenCalledOnce();
    expect(screen.getAllByText('Recording driver diagnostics locally')).toHaveLength(1);
    expect(job.mock.calls[0][2]).toBe(session.useFirstUse.getState().current?.start);
    act(() =>
      useMachineStore.setState({
        jobProgress: makeJobProgress({ state: 'paused', sent_lines: 4 }),
      }),
    );
    await act(async () => {
      useMachineStore.setState({
        jobProgress: makeJobProgress({ state: 'completed', sent_lines: 4, acknowledged_lines: 4 }),
        activeJobPurpose: 'job',
      });
    });
    expect(session.useFirstUse.getState().review?.transitions.map((x) => x.state)).toEqual([
      'running',
      'paused',
      'completed',
    ]);
    expect(screen.getByText(/No job console samples/)).toBeTruthy();
    expect(screen.getByRole('button', { name: /ready for review in the Laser panel/ })).toBeTruthy();
    expect(vi.mocked(invoke).mock.calls.map((c) => c[0])).toEqual(['first_use_console']);
    click(/Discard draft/);
    expect(session.alreadyOffered(id)).toBe(true);
    expect(localStorage.getItem('bb.firstUse.pending.v1')).toBeNull();
    start();
    expect(session.useFirstUse.getState().current).toBeUndefined();
  });
  it('requires a preview and fresh approval after edits, saves or sends only on request', async () => {
    const preview = vi
      .spyOn(feedbackService, 'previewOnboardingReport')
      .mockResolvedValue({ safe: true });
    const submit = vi
      .spyOn(feedbackService, 'submitReport')
      .mockRejectedValueOnce(Error())
      .mockResolvedValue({ report_id: 'receipt-42' });
    const save = vi.spyOn(feedbackService, 'saveReport').mockResolvedValue({} as never);
    session.arm(id);
    start();
    session.progress(
      makeJobProgress({
        state: 'completed',
        sent_lines: 9,
        acknowledged_lines: 7,
        resent_line_batches: 1,
      }),
    );
    session.rememberDiscovery('linked-42');
    render(<FirstUsePanel />);
    await waitFor(() => expect(session.useFirstUse.getState().reading).toBe(false));
    click(/Link last discovery/);
    click(/Preview report/);
    const approve = await screen.findByRole('checkbox', { name: /I reviewed/ });
    click(/Send to Beam Bench/);
    expect(submit).not.toHaveBeenCalled();
    fireEvent.click(approve);
    fireEvent.click(screen.getByText('Review what you observed'));
    fireEvent.click(screen.getByRole('combobox',{name:/Placement/}));
    fireEvent.click(document.querySelector('[role="option"][data-value="different"]')!);
    expect(screen.queryByText(/Send to Beam Bench/)).toBeNull();
    fireEvent.click(screen.getByRole('combobox',{name:/How did the physical result look/}));
    fireEvent.click(document.querySelector('[role="option"][data-value="different"]')!);
    expect(screen.queryByText(/Send to Beam Bench/)).toBeNull();
    click(/Preview report/);
    fireEvent.click(await screen.findByRole('checkbox', { name: /I reviewed/ }));
    click(/Save locally/);
    await screen.findByText(/Saved locally/);
    expect(save).toHaveBeenCalledOnce();
    expect(submit).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('checkbox', { name: /I reviewed/ }));
    click(/Send to Beam Bench/);
    await screen.findByText(/No receipt/);
    expect(session.useFirstUse.getState().review).toBeDefined();
    fireEvent.click(screen.getByRole('checkbox', { name: /I reviewed/ }));
    click(/Send to Beam Bench/);
    await screen.findByText(/receipt-42/);
    const sent = submit.mock.calls[1][0];
    expect(sent).toEqual(preview.mock.calls[1][0]);
    expect(JSON.parse(sent.description!)).toMatchObject({
      observed: 'different',
      assessment: {status:'needsReview',physical:{position:'different'},verified:false},
      discovery: 'linked-42',
      expectations: { gap: 2 },
      maturity: { ownerReportsMatch: false, productionApproved: false },
    });
    expect(sent.include_project_file).toBe(false);
    expect(session.useFirstUse.getState().review).toBeUndefined();
  });
  it('keeps samples out of summaries and local storage, filters times and classifies errors', async () => {
    session.arm(id);
    start();
    const now = session.useFirstUse.getState().current!.start;
    const rows = session.traffic(
      [
        { timestamp: new Date(now - 1).toISOString(), direction: 'sent', content: 'old' },
        { timestamp: new Date(now).toISOString(), direction: 'sent', content: 'SECRET' },
        { timestamp: new Date(now + 15).toISOString(), direction: 'received', content: 'error:1' },
      ],
      now,
      now + 20,
    );
    expect(rows).toMatchObject({ sent: 1, received: 1, errors: 1, delaysMs: [15] });
    session.finish('failed', 'timeout PRIVATE');
    const r = session.useFirstUse.getState().review!;
    expect(r.errorClass).toBe('timeout');
    expect(JSON.stringify(localStorage)).not.toContain('PRIVATE');
    const report = (raw: boolean) =>
      session.reportInput(r, rows, 'matched', '', raw, '').description!;
    expect(report(false)).not.toContain('SECRET');
    expect(report(true)).toContain('SECRET');
    expect(report(true)).not.toContain('old');
    expect(JSON.parse(report(true)).maturity.ownerReportsMatch).toBe(false);
    await waitFor(() => expect(session.useFirstUse.getState().reading).toBe(false));
  });
  it('flags adjacent USB tag differences without assuming unrelated replies match', () => {
    const timestamp = new Date(1000).toISOString();
    const result = session.traffic(
      [
        { timestamp, direction: 'sent', channel: 'control', content: 'feff00148000aa05' },
        { timestamp, direction: 'received', channel: 'control', content: 'feff00288001aa05' },
        { timestamp, direction: 'sent', channel: 'list', content: 'feff002002000a00' },
        { timestamp, direction: 'received', channel: 'list', content: 'feff00140301fa01' },
      ],
      900,
      1200,
    );
    expect(result.checked).toBe(2);
    expect(result.mismatches).toBe(1);
  });
  it('does not activate for previews, another profile or a cancelled offer', () => {
    session.arm(id);
    session.begin('p', true);
    session.begin('q', false);
    expect(session.useFirstUse.getState().current).toBeUndefined();
    session.arm();
    start();
    expect(session.useFirstUse.getState().current).toBeUndefined();
  });
  it('captures disconnection, persists a summary and ignores later completion', async () => {
    session.arm(id);
    start();
    session.progress(makeJobProgress({ state: 'running' }));
    useMachineStore.setState({ sessionState: 'disconnected' });
    session.finish('completed');
    expect(session.useFirstUse.getState().review?.outcome).toBe('disconnected');
    expect(JSON.parse(localStorage.getItem('bb.firstUse.pending.v1')!).outcome).toBe(
      'disconnected',
    );
    await waitFor(() => expect(session.useFirstUse.getState().reading).toBe(false));
  });

  it('restores interrupted and cancelled summaries without raw lines', async () => {
    session.arm(id);
    start();
    session.machineEvent('running', 'run');
    session.machineEvent('alarm', 'alarm');
    session.progress(makeJobProgress({ state: 'running', sent_lines: 11 }));
    const interrupted = session.recover();
    expect(interrupted?.outcome).toBe('interrupted');
    expect(interrupted?.anomalies).toContain('unexpectedState');
    vi.mocked(invoke).mockResolvedValueOnce({
      entries: [{ timestamp: new Date().toISOString(), direction: 'received', content: 'PRIVATE' }],
    });
    session.progress(makeJobProgress({ state: 'cancelled', sent_lines: 11 }));
    await waitFor(() => expect(session.useFirstUse.getState().reading).toBe(false));
    const saved = session.recover()!;
    expect(saved.outcome).toBe('cancelled');
    expect(saved.consoleSummary?.received).toBe(1);
    expect(JSON.stringify(saved)).not.toContain('PRIVATE');
    const report = session.reportInput(saved, undefined, 'unobserved', '', false, '');
    expect(JSON.parse(report.description!).console.coverage).toBe('saved-summary');
  });
  it('deletes consent on connection changes before a job starts', () => {
    session.arm(id);
    session.connectionChanged();
    start();
    expect(session.captureArgs()).toEqual([]);
  });
  it('records generic start errors without retaining their text', async () => {
    session.arm(id);
    start();
    session.finish('startFailed', 'timeout: SECRET');
    expect(session.recover()?.errorClass).toBe('timeout');
    expect(JSON.stringify(session.recover())).not.toContain('SECRET');
    await waitFor(() => expect(session.useFirstUse.getState().reading).toBe(false));
  });
});

it('limits series consent to three reviewed experimental jobs and revokes it on disconnect',()=>{
  session.arm(id,true);
  for(let i=3;i>0;i--){
    expect(session.useFirstUse.getState().series?.left).toBe(i);
    start();
    session.finish('interrupted');
    expect(session.useFirstUse.getState().armed).toBeUndefined();
    session.discard('submitted');
  }
  expect(session.useFirstUse.getState().armed).toBeUndefined();
  session.arm(id,true);
  session.connectionChanged();
  expect(session.useFirstUse.getState().series).toBeUndefined();
});
