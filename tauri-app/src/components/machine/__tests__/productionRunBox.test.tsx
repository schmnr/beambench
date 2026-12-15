import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import i18n from '../../../i18n';
import { ProductionRunBox } from '../ProductionRunBox';
import { JobProgressBar } from '../JobProgressBar';
import { useProjectStore } from '../../../stores/projectStore';
import { useMachineStore } from '../../../stores/machineStore';
import { projectService } from '../../../services/projectService';
import { makeProject } from '../../../test-utils/projectFixtures';
import { jobPartText, partDoneText, startPartText } from '../../../utils/partText';
import type { JobProgress } from '../../../types/machine';
import type { ProductionRun } from '../../../types/project';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const initialProject = useProjectStore.getState();
const initialMachine = useMachineStore.getState();

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useProjectStore.setState(initialProject, true);
  useMachineStore.setState(initialMachine, true);
});

function show(production?: ProductionRun) {
  useProjectStore.setState({
    project: { ...makeProject({ layers: [], objects: [], assets: [] }), production },
  });
  render(<ProductionRunBox />);
}

const t = i18n.t;

describe('Count parts in the Laser panel', () => {
  it('shows only the switch while counting is off', () => {
    show();
    expect(screen.getByTestId('count-parts-switch').getAttribute('aria-checked')).toBe('false');
    expect(screen.queryByTestId('parts-done')).toBeNull();
    expect(screen.queryByTestId('parts-wanted')).toBeNull();
  });

  it('shows nothing without a project', () => {
    render(<ProductionRunBox />);
    expect(screen.queryByTestId('production-run')).toBeNull();
  });

  it('switches counting on and keeps the count the backend returns', async () => {
    const set = vi.spyOn(projectService, 'setProductionRun')
      .mockResolvedValue({ parts_done: 0, parts_wanted: 0 });
    show();
    await act(async () => { fireEvent.click(screen.getByTestId('count-parts-switch')); });
    expect(screen.getByTestId('parts-done').textContent).toBe('0');
    expect(set).toHaveBeenCalledWith(true, 0);
    expect(useProjectStore.getState().project?.dirty).toBe(true);
  });

  it('shows the count, sets the target and resets', async () => {
    const set = vi.spyOn(projectService, 'setProductionRun')
      .mockResolvedValue({ parts_done: 3, parts_wanted: 20 });
    const reset = vi.spyOn(projectService, 'resetPartsDone')
      .mockResolvedValue({ parts_done: 0, parts_wanted: 20 });
    show({ parts_done: 3, parts_wanted: 5 });
    expect(screen.getByTestId('parts-done').textContent).toBe('3');

    const wanted = screen.getByTestId('parts-wanted');
    await act(async () => {
      fireEvent.change(wanted, { target: { value: '20' } });
      fireEvent.blur(wanted);
    });
    expect(set).toHaveBeenCalledWith(true, 20);

    await act(async () => { fireEvent.click(screen.getByTestId('reset-parts-done')); });
    expect(screen.getByTestId('parts-done').textContent).toBe('0');
    expect(reset).toHaveBeenCalledOnce();
  });

  it('switching off sends the switch off and hides the count', async () => {
    const set = vi.spyOn(projectService, 'setProductionRun').mockResolvedValue(null);
    show({ parts_done: 3, parts_wanted: 20 });
    await act(async () => { fireEvent.click(screen.getByTestId('count-parts-switch')); });
    expect(screen.queryByTestId('parts-done')).toBeNull();
    expect(set).toHaveBeenCalledWith(false, 20);
  });

  it('cannot be changed while a job runs', () => {
    useProjectStore.setState({
      project: {
        ...makeProject({ layers: [], objects: [], assets: [] }),
        production: { parts_done: 1, parts_wanted: 0 },
      },
    });
    render(<ProductionRunBox disabled />);
    expect((screen.getByTestId('count-parts-switch') as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId('reset-parts-done') as HTMLButtonElement).disabled).toBe(true);
  });

  it('takes a count reported by the backend without touching the preview', () => {
    show({ parts_done: 3, parts_wanted: 20 });
    const before = useProjectStore.getState().project;
    act(() => useProjectStore.getState().applyProductionRun({ parts_done: 4, parts_wanted: 20 }));
    expect(useProjectStore.getState().project?.production?.parts_done).toBe(4);
    expect(screen.getByTestId('parts-done').textContent).toBe('4');
    // The same count again changes nothing, so the project is not marked changed twice.
    const after = useProjectStore.getState().project;
    useProjectStore.getState().applyProductionRun({ parts_done: 4, parts_wanted: 20 });
    expect(useProjectStore.getState().project).toBe(after);
    expect(after).not.toBe(before);
  });
});

describe('part wording', () => {
  it('names the part with and without a target', () => {
    expect(startPartText(t, { number: 4, wanted: 20 })).toBe('Start part 4 of 20');
    expect(startPartText(t, { number: 4, wanted: 0 })).toBe('Start part 4');
    expect(jobPartText(t, { number: 4, wanted: 20 })).toBe('Part 4 of 20');
    expect(jobPartText(t, { number: 4, wanted: 0 })).toBe('Part 4');
    expect(partDoneText(t, { number: 4, wanted: 20 })).toBe('Part 4 of 20 done');
    expect(partDoneText(t, { number: 4, wanted: 0 })).toBe('Part 4 done');
  });

  it('says so when the last wanted part is done, and keeps counting past it', () => {
    expect(partDoneText(t, { number: 20, wanted: 20 })).toBe('All 20 parts done');
    expect(partDoneText(t, { number: 21, wanted: 20 })).toBe('Part 21 of 20 done');
  });

  it('shows the part in the job progress only for a counted job', () => {
    const progress: JobProgress = {
      state: 'running', total_lines: 10, queued_lines: 0, sent_lines: 5, acknowledged_lines: 5,
      elapsed_secs: 1, estimated_remaining_secs: 1, buffer_fill_bytes: 0,
    };
    useMachineStore.setState({ jobProgress: progress });
    const { rerender } = render(<JobProgressBar />);
    expect(screen.queryByTestId('job-part')).toBeNull();
    act(() => useMachineStore.setState({ jobProgress: { ...progress, part: { number: 4, wanted: 20 } } }));
    rerender(<JobProgressBar />);
    expect(screen.getByTestId('job-part').textContent).toBe('Part 4 of 20');
  });
});
