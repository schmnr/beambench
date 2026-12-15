import { afterEach, describe, expect, it, vi } from 'vitest';
import { useEffect, useState } from 'react';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import i18n from '../../../i18n';
import { ProductionRunBox } from '../ProductionRunBox';
import { JobProgressBar } from '../JobProgressBar';
import { useProjectStore } from '../../../stores/projectStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useAutoStartStore } from '../../../stores/autoStartStore';
import { useUiStore } from '../../../stores/uiStore';
import { projectService } from '../../../services/projectService';
import { makeProject, makeProjectObject, makeTextObjectData } from '../../../test-utils/projectFixtures';
import { setAppCommandDialogActions } from '../../../commands/appCommands';
import { TextPersonalizationDialog } from '../../dialogs/TextPersonalizationDialog';
import { BarcodeDialog } from '../../dialogs/BarcodeDialog';
import { useNotificationStore } from '../../../stores/notificationStore';
import { variableTextService } from '../../../services/variableTextService';
import { defaultVariableTextConfig } from '../../../utils/variableText';
import { jobPartText, partDoneText, startPartText } from '../../../utils/partText';
import type { JobProgress } from '../../../types/machine';
import type { ProductionRun } from '../../../types/project';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const initialProject = useProjectStore.getState();
const initialMachine = useMachineStore.getState();
const initialAutoStart = useAutoStartStore.getState();
const initialUi = useUiStore.getState();
const initialNotifications = useNotificationStore.getState();

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useProjectStore.setState(initialProject, true);
  useMachineStore.setState(initialMachine, true);
  useAutoStartStore.setState(initialAutoStart, true);
  useUiStore.setState(initialUi, true);
  useNotificationStore.setState(initialNotifications, true);
  setAppCommandDialogActions({});
});

function show(production?: ProductionRun) {
  useProjectStore.setState({
    project: { ...makeProject({ layers: [], objects: [], assets: [] }), production },
  });
  render(<ProductionRunBox />);
}

const t = i18n.t;

/** A project with a plain text and a text whose number steps after each job. */
function showSerialText(overrides: { locked?: boolean } = {}) {
  const config = defaultVariableTextConfig('SN-{Serial}', {
    mode: 'serial_number',
    source: { ...defaultVariableTextConfig('').source, current: 42, autoAdvance: true },
  });
  vi.spyOn(variableTextService, 'resolveVariableText').mockResolvedValue('SN-0042');
  useProjectStore.setState({
    project: makeProject({
      assets: [],
      objects: [
        makeProjectObject({ id: 'plain', data: makeTextObjectData({ content: 'Plain' }) }),
        makeProjectObject({ id: 'serial', ...overrides, data: makeTextObjectData({ content: 'SN-{Serial}', variable_text: config }) }),
      ],
    }),
  });
}

/** The two dialogs, opened the way the app window opens them. */
function SerialDialogs() {
  const [textId, setTextId] = useState<string | null>(null);
  const [barcode, setBarcode] = useState<{ layerId: string; objectId?: string } | null>(null);
  useEffect(() => setAppCommandDialogActions({
    openPersonalizeText: setTextId,
    openBarcode: (layerId, objectId) => setBarcode({ layerId, objectId }),
  }), []);
  return (
    <>
      {textId && <TextPersonalizationDialog objectId={textId} onClose={() => setTextId(null)} />}
      {barcode && <BarcodeDialog layerId={barcode.layerId} objectId={barcode.objectId} onClose={() => setBarcode(null)} />}
    </>
  );
}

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

describe('the next serial in the Laser panel', () => {
  it('shows what the next job engraves for a text that advances, with counting off', async () => {
    const config = defaultVariableTextConfig('SN-{Serial}', {
      mode: 'serial_number',
      source: { ...defaultVariableTextConfig('').source, current: 42, autoAdvance: true },
    });
    const resolve = vi.spyOn(variableTextService, 'resolveVariableText').mockResolvedValue('SN-0042');
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        assets: [],
        objects: [
          makeProjectObject({ id: 'plain', data: makeTextObjectData({ content: 'Plain' }) }),
          makeProjectObject({ id: 'serial', data: makeTextObjectData({ content: 'SN-{Serial}', variable_text: config }) }),
        ],
      }),
    });
    await act(async () => { render(<ProductionRunBox />); });
    expect(screen.getByTestId('next-serial').textContent).toBe('Next: SN-0042');
    expect(resolve).toHaveBeenCalledWith('serial', config, 0);
    expect(screen.queryByTestId('parts-done')).toBeNull();

    // Moving or selecting something keeps the setup object: nothing is asked again.
    act(() => { useProjectStore.setState({ selectedObjectIds: ['plain'] }); });
    expect(resolve).toHaveBeenCalledOnce();

    // Clicking the line opens Personalize Text for that text.
    const openPersonalizeText = vi.fn();
    setAppCommandDialogActions({ openPersonalizeText });
    await act(async () => { fireEvent.click(screen.getByTestId('next-serial')); });
    expect(useProjectStore.getState().selectedObjectIds).toEqual(['serial']);
    expect(openPersonalizeText).toHaveBeenCalledWith('serial');
  });

  it('says so when the number has passed its last value', async () => {
    const config = defaultVariableTextConfig('SN-{Serial}', {
      mode: 'serial_number',
      source: { ...defaultVariableTextConfig('').source, current: 21, autoAdvance: true, last: 20 },
    });
    vi.spyOn(variableTextService, 'resolveVariableText').mockResolvedValue('SN-21');
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        assets: [],
        objects: [makeProjectObject({ id: 'serial', data: makeTextObjectData({ content: 'SN-{Serial}', variable_text: config }) })],
      }),
    });
    await act(async () => { render(<ProductionRunBox />); });
    expect(screen.getByTestId('next-serial').textContent).toBe('Last number reached');
  });

  it('shows the next value of a serial barcode and opens the Barcode dialog for it', async () => {
    const config = defaultVariableTextConfig('SN-{Serial}', {
      mode: 'serial_number',
      source: { ...defaultVariableTextConfig('').source, current: 7, autoAdvance: true },
    });
    const resolve = vi.spyOn(variableTextService, 'resolveVariableText').mockResolvedValue('unused');
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        assets: [],
        objects: [
          makeProjectObject({ id: 'fixed', data: { type: 'barcode', barcode_type: 'qr_code', data: 'fixed', width: 10, height: 10 } }),
          makeProjectObject({ id: 'code', data: { type: 'barcode', barcode_type: 'code128', data: 'SN-7', width: 40, height: 15, variable_text: config } }),
        ],
      }),
    });
    await act(async () => { render(<ProductionRunBox />); });
    expect(screen.getByTestId('next-serial').textContent).toBe('Next: SN-7');
    // A barcode carries its value: nothing is asked of the backend.
    expect(resolve).not.toHaveBeenCalled();

    // Run mode is where the Laser panel is shown.
    useUiStore.setState({ workspaceMode: 'run' });
    const openBarcode = vi.fn();
    setAppCommandDialogActions({ openBarcode });
    await act(async () => { fireEvent.click(screen.getByTestId('next-serial')); });
    expect(useProjectStore.getState().selectedObjectIds).toEqual(['code']);
    // Names the barcode, so the dialog changes it instead of making a new one.
    expect(openBarcode).toHaveBeenCalledWith('layer-1', 'code');
  });

  it('opens Personalize Text from Run mode, where the Laser panel is shown', async () => {
    showSerialText();
    useUiStore.setState({ workspaceMode: 'run' });
    const openPersonalizeText = vi.fn();
    setAppCommandDialogActions({ openPersonalizeText });
    await act(async () => { render(<ProductionRunBox />); });
    await act(async () => { fireEvent.click(screen.getByTestId('next-serial')); });
    expect(openPersonalizeText).toHaveBeenCalledWith('serial');
  });

  it('opens nothing while a job runs', async () => {
    showSerialText();
    useUiStore.setState({ workspaceMode: 'run' });
    const openPersonalizeText = vi.fn();
    setAppCommandDialogActions({ openPersonalizeText });
    await act(async () => { render(<ProductionRunBox disabled />); });
    await act(async () => { fireEvent.click(screen.getByTestId('next-serial')); });
    expect(openPersonalizeText).not.toHaveBeenCalled();
  });

  it('says a locked text is locked instead of opening a window that cannot change it', async () => {
    showSerialText({ locked: true });
    useUiStore.setState({ workspaceMode: 'run' });
    const openPersonalizeText = vi.fn();
    setAppCommandDialogActions({ openPersonalizeText });
    await act(async () => { render(<ProductionRunBox />); });
    await act(async () => { fireEvent.click(screen.getByTestId('next-serial')); });
    expect(openPersonalizeText).not.toHaveBeenCalled();
    expect(useNotificationStore.getState().notifications.map((entry) => entry.message)).toContain('Object is locked');
  });

  it('a next number set from Run mode goes to the text the line shows', async () => {
    showSerialText();
    // Another object is selected: the line, not the selection, names the text.
    useProjectStore.setState({ selectedObjectIds: ['plain'] });
    useUiStore.setState({ workspaceMode: 'run' });
    vi.spyOn(variableTextService, 'generateBatchPreview').mockResolvedValue(['SN-0050']);
    const update = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({ updateObjectData: update });
    await act(async () => { render(<><ProductionRunBox /><SerialDialogs /></>); });
    await act(async () => { fireEvent.click(screen.getByTestId('next-serial')); });

    fireEvent.change(screen.getByLabelText('Next number'), { target: { value: '50' } });
    await screen.findByText('SN-0050');
    fireEvent.click(screen.getByRole('button', { name: 'Apply' }));
    await waitFor(() => expect(screen.queryByTestId('text-personalization-dialog')).toBeNull());
    expect(update).toHaveBeenCalledOnce();
    expect(update).toHaveBeenCalledWith('serial', expect.objectContaining({
      variable_text: expect.objectContaining({ source: expect.objectContaining({ current: 50, autoAdvance: true }) }),
    }));
  });

  it('a next number set from Run mode goes to the serial barcode, also inside a group', async () => {
    const config = defaultVariableTextConfig('SN-{Serial}', {
      mode: 'serial_number',
      source: { ...defaultVariableTextConfig('').source, current: 7, autoAdvance: true },
    });
    useProjectStore.setState({
      project: makeProject({
        assets: [],
        objects: [
          makeProjectObject({ id: 'code', data: { type: 'barcode', barcode_type: 'code128', data: 'SN-7', width: 40, height: 15, variable_text: config } }),
          makeProjectObject({ id: 'label', data: { type: 'group', children: ['code'] } }),
        ],
      }),
    });
    useUiStore.setState({ workspaceMode: 'run' });
    const update = vi.fn().mockResolvedValue(true);
    const add = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({ updateObjectData: update, addObject: add });
    await act(async () => { render(<><ProductionRunBox /><SerialDialogs /></>); });
    await act(async () => { fireEvent.click(screen.getByTestId('next-serial')); });
    // Selecting a grouped barcode selects its group.
    expect(useProjectStore.getState().selectedObjectIds).toEqual(['label']);

    fireEvent.change(screen.getByTestId('barcode-next-number'), { target: { value: '90' } });
    await act(async () => { fireEvent.click(screen.getByTestId('barcode-submit')); });
    expect(add).not.toHaveBeenCalled();
    expect(update).toHaveBeenCalledOnce();
    expect(update).toHaveBeenCalledWith('code', expect.objectContaining({
      type: 'barcode',
      variable_text: expect.objectContaining({ source: expect.objectContaining({ current: 90, autoAdvance: true }) }),
    }));
  });

  it('shows no next line when no text advances', async () => {
    const resolve = vi.spyOn(variableTextService, 'resolveVariableText').mockResolvedValue('x');
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        assets: [],
        objects: [makeProjectObject({ id: 'plain', data: makeTextObjectData({ content: 'Plain' }) })],
      }),
    });
    await act(async () => { render(<ProductionRunBox />); });
    expect(screen.queryByTestId('next-serial')).toBeNull();
    expect(resolve).not.toHaveBeenCalled();
  });
});

describe('batch time in the Laser panel', () => {
  it('shows nothing before a part is done', () => {
    show({ parts_done: 0, parts_wanted: 20 });
    expect(screen.queryByTestId('batch-time')).toBeNull();
  });

  it('shows the laser time so far and the time left for the parts still wanted', () => {
    show({ parts_done: 4, parts_wanted: 20, laser_ms: 240_000 });
    expect(screen.getByTestId('batch-time').textContent).toBe('Laser time 4:00, about 16:00 left');
  });

  it('shows only the time so far without a target', () => {
    show({ parts_done: 4, parts_wanted: 0, laser_ms: 240_000 });
    expect(screen.getByTestId('batch-time').textContent).toBe('Laser time 4:00');
  });

  it('counts the running part', () => {
    useMachineStore.setState({
      jobProgress: { state: 'running', elapsed_secs: 15, estimated_remaining_secs: 45, part: { number: 5, wanted: 20 } } as JobProgress,
    });
    show({ parts_done: 4, parts_wanted: 20, laser_ms: 240_000 });
    expect(screen.getByTestId('batch-time').textContent).toBe('Laser time 4:15, about 15:45 left');
  });
});

describe('the auto-start switch in the Laser panel', () => {
  it('is off, and needs a target before it can be switched on', () => {
    show({ parts_done: 0, parts_wanted: 0 });
    const toggle = screen.getByTestId('auto-start-switch') as HTMLButtonElement;
    expect(toggle.getAttribute('aria-checked')).toBe('false');
    expect(toggle.disabled).toBe(true);
    expect(screen.getByText('Set "Parts wanted" to use this.')).toBeTruthy();
    expect(screen.queryByTestId('auto-start-wait')).toBeNull();
  });

  it('is not offered while Count parts is off', () => {
    show();
    expect(screen.queryByTestId('auto-start-switch')).toBeNull();
  });

  it('switched on, shows the wait and a plain warning, and can always be switched off', () => {
    useProjectStore.setState({
      project: { ...makeProject({ layers: [], objects: [], assets: [] }), production: { parts_done: 0, parts_wanted: 5 } },
    });
    // As during a job: the rest of the box is locked.
    render(<ProductionRunBox disabled />);
    fireEvent.click(screen.getByTestId('auto-start-switch'));
    expect(useAutoStartStore.getState().enabled).toBe(true);
    expect((screen.getByTestId('auto-start-wait') as HTMLInputElement).value).toBe('5');
    expect(screen.getByTestId('auto-start-warning').textContent)
      .toBe('The laser fires without a button press. Stay clear of the work area during the countdown.');

    fireEvent.change(screen.getByTestId('auto-start-wait'), { target: { value: '12' } });
    fireEvent.blur(screen.getByTestId('auto-start-wait'));
    expect(useAutoStartStore.getState().delaySecs).toBe(12);

    fireEvent.click(screen.getByTestId('auto-start-switch'));
    expect(useAutoStartStore.getState().enabled).toBe(false);
  });

  it('adds the wait to the time left', () => {
    useAutoStartStore.setState({ enabled: true, delaySecs: 10 });
    show({ parts_done: 4, parts_wanted: 20, laser_ms: 240_000 });
    expect(screen.getByTestId('batch-time').textContent).toBe('Laser time 4:00, about 18:40 left');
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
