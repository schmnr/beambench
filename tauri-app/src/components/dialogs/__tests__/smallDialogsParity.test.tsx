/**
 * Small dialogs parity: every control, message and gate of the fourteen small
 * dialogs must survive the stage 4 restyle with its name, test id and handler,
 * and each dialog must keep what Escape, a backdrop click and its close button
 * do. Queries use role and accessible name, label, text or test id, never
 * classes, so the dialogs can be restyled without weakening this file.
 *
 * Dismissal, as recorded before the restyle:
 *   Unsaved changes      Escape cancels, backdrop does nothing, Cancel cancels
 *   Delete duplicates    Escape cancels, backdrop does nothing, Cancel / OK cancel
 *   Dock                 Escape closes, backdrop closes, Close closes
 *   Resize slots         Escape closes, backdrop closes, Cancel closes
 *   Close paths          Escape does nothing, backdrop closes, Cancel closes
 *   Artwork bounds       Escape dismisses, backdrop does nothing, Cancel dismisses
 *   Nest                 Escape closes, backdrop closes, Cancel closes
 *   Copy along path      Escape closes, backdrop closes, Close closes
 *   Print                Escape closes (even while printing), backdrop closes
 *                        unless printing, Cancel closes (disabled while printing)
 *   Barcode              Escape closes, backdrop closes, Cancel closes
 *   Text personalization Escape closes unless busy, backdrop does nothing,
 *                        Cancel closes (disabled while busy)
 *   Boolean assistant    Escape closes, backdrop closes, Cancel closes
 *   PDF page picker      Escape cancels, backdrop does nothing, Cancel cancels
 *   Recovery             Escape closes, backdrop closes, Close closes
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { renderDialog } from '../../../test-utils/renderDialog';
import { chooseOptionByValue, optionLabels } from '../../../test-utils/selectHelpers';
import {
  makeAppSettings,
  makeProject,
  makeProjectObject,
  makeTextObjectData,
} from '../../../test-utils/projectFixtures';
import { useProjectStore } from '../../../stores/projectStore';
import { useUiStore } from '../../../stores/uiStore';
import { useAppStore } from '../../../stores/appStore';
import { usePreviewStore } from '../../../stores/previewStore';
import { useUnsavedGuardStore } from '../../../stores/unsavedGuardStore';
import { usePdfPagePickerStore } from '../../../stores/pdfPagePickerStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import { projectService } from '../../../services/projectService';
import { previewService } from '../../../services/previewService';
import { printService } from '../../../services/printService';
import { vectorService } from '../../../services/vectorService';
import { variableTextService } from '../../../services/variableTextService';
import { clearCanvasViewportSize, setCanvasViewportSize } from '../../../canvas/canvasViewportRegistry';
import { nestSelected } from '../../../commands/arrangeActions';
import { open as openFileDialog } from '@tauri-apps/plugin-dialog';
import type { RecoveryInfo } from '../../../services/persistenceService';
import { UnsavedChangesDialog } from '../UnsavedChangesDialog';
import { DeleteDuplicatesDialog } from '../DeleteDuplicatesDialog';
import { DockDialog } from '../DockDialog';
import { ResizeSlotsDialog } from '../ResizeSlotsDialog';
import { CloseSelectedPathsWithToleranceDialog } from '../CloseSelectedPathsWithToleranceDialog';
import { ArtworkBoundsDialog } from '../ArtworkBoundsDialog';
import { NestDialog } from '../NestDialog';
import { CopyAlongPathDialog } from '../CopyAlongPathDialog';
import { PrintDialog } from '../PrintDialog';
import { BarcodeDialog } from '../BarcodeDialog';
import { TextPersonalizationDialog } from '../TextPersonalizationDialog';
import { BooleanAssistantDialog } from '../BooleanAssistantDialog';
import { PdfPagePickerDialog } from '../../import/PdfPagePickerDialog';
import { RecoveryDialog } from '../../settings/RecoveryDialog';

const mockInvoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn().mockResolvedValue(null), save: vi.fn() }));
vi.mock('../../../commands/arrangeActions', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../../../commands/arrangeActions')>()),
  nestSelected: vi.fn().mockResolvedValue(undefined),
}));

const initial = {
  project: useProjectStore.getState(),
  ui: useUiStore.getState(),
  app: useAppStore.getState(),
  preview: usePreviewStore.getState(),
  notifications: useNotificationStore.getState(),
};

beforeEach(() => {
  mockInvoke.mockReset();
  mockInvoke.mockResolvedValue(null);
});

afterEach(() => {
  // Unmount first, so resetting the stores below re-renders nothing.
  cleanup();
  useUnsavedGuardStore.setState({ pendingAction: null });
  usePdfPagePickerStore.setState({ request: null });
  useProjectStore.setState(initial.project, true);
  useUiStore.setState(initial.ui, true);
  useAppStore.setState(initial.app, true);
  usePreviewStore.setState(initial.preview, true);
  useNotificationStore.setState(initial.notifications, true);
  clearCanvasViewportSize();
  vi.restoreAllMocks();
});

const button = (name: string | RegExp) => screen.getByRole('button', { name });
const checkbox = (name: string | RegExp) => screen.getByRole('checkbox', { name });
const spin = (name: string | RegExp) => screen.getByRole('spinbutton', { name });
const radio = (name: string | RegExp) => screen.getByRole('radio', { name });
const dialogNamed = (name: string | RegExp) => screen.getByRole('dialog', { name });

/** The dialog's backdrop: every small dialog sits in the shared frame. */
function backdropOf(element: HTMLElement): HTMLElement {
  const frame = element.closest<HTMLElement>('[data-bb-dialog-frame]');
  if (!frame) throw new Error('Dialog is not in the shared dialog frame');
  return frame;
}

function pressEscape() {
  fireEvent.keyDown(document.activeElement ?? document.body, { key: 'Escape' });
}

function clickBackdrop(element: HTMLElement) {
  fireEvent.click(backdropOf(element));
}

const otherProject = () => makeProject({
  metadata: {
    format_version: '1', app_version: '0.1.0', project_id: 'other',
    project_name: 'Other Project', created_at: '', modified_at: '',
  },
});

// ---------------------------------------------------------------------------

describe('Unsaved changes', () => {
  function park(cancel?: () => void) {
    const execute = vi.fn();
    useUnsavedGuardStore.getState().request({ execute, cancel });
    return execute;
  }

  it('closing the window: message, Cancel, Don\'t Save and Save', async () => {
    const save = vi.fn(async () => { useProjectStore.setState({ project: makeProject({ dirty: false }) }); });
    useProjectStore.setState({ project: makeProject({ dirty: true }), saveProject: save });
    const execute = park();
    renderDialog(<UnsavedChangesDialog />);

    expect(dialogNamed('Unsaved Changes')).toBeInTheDocument();
    expect(screen.getByText('Your project has unsaved changes. Save them before continuing?')).toBeInTheDocument();
    expect(button('Cancel')).toHaveAttribute('data-testid', 'unsaved-changes-cancel');
    expect(button("Don't Save")).toHaveAttribute('data-testid', 'unsaved-changes-discard');
    expect(button('Save')).toHaveAttribute('data-testid', 'unsaved-changes-save');

    await act(async () => { fireEvent.click(button('Save')); });
    expect(save).toHaveBeenCalledOnce();
    expect(execute).toHaveBeenCalledOnce();
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('Don\'t Save runs the pending action without saving', () => {
    useProjectStore.setState({ project: makeProject({ dirty: true }) });
    const execute = park();
    renderDialog(<UnsavedChangesDialog />);
    fireEvent.click(button("Don't Save"));
    expect(execute).toHaveBeenCalledOnce();
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('disables every button while a save is running', async () => {
    let finish: () => void = () => {};
    const save = vi.fn(() => new Promise<void>((resolve) => { finish = resolve; }));
    useProjectStore.setState({ project: makeProject({ dirty: true }), saveProject: save });
    park();
    renderDialog(<UnsavedChangesDialog />);
    fireEvent.click(button('Save'));
    expect(button('Cancel')).toBeDisabled();
    expect(button("Don't Save")).toBeDisabled();
    expect(button('Save')).toBeDisabled();
    await act(async () => { finish(); });
    expect(button('Save')).toBeEnabled();
  });

  it('with an update pending: Escape and Cancel cancel it, the backdrop does nothing', () => {
    useProjectStore.setState({ project: makeProject({ dirty: true }) });
    const cancel = vi.fn();
    const execute = park(cancel);
    renderDialog(<UnsavedChangesDialog />);

    clickBackdrop(dialogNamed('Unsaved Changes'));
    expect(cancel).not.toHaveBeenCalled();
    expect(dialogNamed('Unsaved Changes')).toBeInTheDocument();

    pressEscape();
    expect(cancel).toHaveBeenCalledOnce();
    expect(execute).not.toHaveBeenCalled();
    expect(screen.queryByRole('dialog')).toBeNull();

    act(() => { park(cancel); });
    fireEvent.click(button('Cancel'));
    expect(cancel).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole('dialog')).toBeNull();
  });
});

// ---------------------------------------------------------------------------

describe('Delete duplicates', () => {
  it('several duplicates: message, Cancel and Delete Them', () => {
    const onCancel = vi.fn();
    const onConfirm = vi.fn();
    renderDialog(<DeleteDuplicatesDialog duplicateCount={3} onCancel={onCancel} onConfirm={onConfirm} />);
    expect(dialogNamed('Delete Duplicates')).toBeInTheDocument();
    expect(screen.getByText('3 duplicate objects were detected. Delete them?')).toBeInTheDocument();
    expect(button('Delete Them')).toHaveAttribute('data-testid', 'delete-duplicates-confirm');
    fireEvent.click(button('Delete Them'));
    expect(onConfirm).toHaveBeenCalledOnce();
    fireEvent.click(button('Cancel'));
    expect(onCancel).toHaveBeenCalledOnce();
  });

  it('one duplicate says Delete It', () => {
    renderDialog(<DeleteDuplicatesDialog duplicateCount={1} onCancel={vi.fn()} onConfirm={vi.fn()} />);
    expect(screen.getByText('1 duplicate object was detected. Delete it?')).toBeInTheDocument();
    expect(button('Delete It')).toBeInTheDocument();
  });

  it('no duplicates: message and OK only', () => {
    const onCancel = vi.fn();
    renderDialog(<DeleteDuplicatesDialog duplicateCount={0} onCancel={onCancel} onConfirm={vi.fn()} />);
    expect(screen.getByText('No duplicate objects were detected.')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Cancel' })).toBeNull();
    expect(button('OK')).toHaveAttribute('data-testid', 'delete-duplicates-ok');
    fireEvent.click(button('OK'));
    expect(onCancel).toHaveBeenCalledOnce();
  });

  it('Escape cancels, the backdrop does nothing', () => {
    const onCancel = vi.fn();
    renderDialog(<DeleteDuplicatesDialog duplicateCount={2} onCancel={onCancel} onConfirm={vi.fn()} />);
    clickBackdrop(dialogNamed('Delete Duplicates'));
    expect(onCancel).not.toHaveBeenCalled();
    pressEscape();
    expect(onCancel).toHaveBeenCalledOnce();
  });
});

// ---------------------------------------------------------------------------

describe('Dock', () => {
  it('with objects: four directions, two options, padding and Close', async () => {
    const dockObjects = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({ project: makeProject(), dockObjects });
    const onClose = vi.fn();
    renderDialog(<DockDialog objectIds={['obj-1']} onClose={onClose} />);

    expect(dialogNamed('Dock')).toBeInTheDocument();
    for (const name of ['Dock Left', 'Dock Right', 'Dock Up', 'Dock Down']) expect(button(name)).toBeInTheDocument();
    // Opens on its first control, as it always has.
    expect(button('Dock Left')).toHaveFocus();
    expect(checkbox('Move as group')).not.toBeChecked();
    expect(checkbox('Lock inner objects')).toBeInTheDocument();
    expect(spin('Padding (mm)')).toBeInTheDocument();
    expect(button('Close')).toBeInTheDocument();

    fireEvent.click(checkbox('Move as group'));
    await act(async () => { fireEvent.click(button('Dock Up')); });
    expect(dockObjects).toHaveBeenCalledWith(['obj-1'], 'up', expect.objectContaining({ moveAsGroup: true }));
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('shows padding in inches when the display unit is inches', () => {
    useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches' }) });
    useProjectStore.setState({ project: makeProject() });
    renderDialog(<DockDialog objectIds={['obj-1']} onClose={vi.fn()} />);
    expect(spin('Padding (in)')).toBeInTheDocument();
  });

  it('without objects: a direction just closes', async () => {
    const dockObjects = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({ project: makeProject(), dockObjects });
    const onClose = vi.fn();
    renderDialog(<DockDialog objectIds={[]} onClose={onClose} />);
    await act(async () => { fireEvent.click(button('Dock Left')); });
    expect(dockObjects).not.toHaveBeenCalled();
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('Escape, the backdrop and Close all close it', () => {
    useProjectStore.setState({ project: makeProject() });
    const onClose = vi.fn();
    renderDialog(<DockDialog objectIds={['obj-1']} onClose={onClose} />);
    pressEscape();
    expect(onClose).toHaveBeenCalledTimes(1);
    clickBackdrop(dialogNamed('Dock'));
    expect(onClose).toHaveBeenCalledTimes(2);
    fireEvent.click(button('Close'));
    expect(onClose).toHaveBeenCalledTimes(3);
  });

  it('closes when the project changes', async () => {
    useProjectStore.setState({ project: makeProject() });
    const onClose = vi.fn();
    renderDialog(<DockDialog objectIds={['obj-1']} onClose={onClose} />);
    await act(async () => { useProjectStore.setState({ project: otherProject() }); });
    expect(onClose).toHaveBeenCalled();
  });
});

// ---------------------------------------------------------------------------

describe('Resize slots', () => {
  it('three lengths, three options, validation, Cancel, Apply and OK', async () => {
    const resizeSlots = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({ project: makeProject(), resizeSlots });
    const onClose = vi.fn();
    renderDialog(<ResizeSlotsDialog objectIds={['obj-1']} onClose={onClose} />);

    expect(dialogNamed('Resize Slots')).toBeInTheDocument();
    expect(spin('Old Material Thickness (mm)')).toHaveFocus();
    expect(spin('New Thickness (mm)')).toBeInTheDocument();
    expect(spin('Tolerance (mm)')).toBeInTheDocument();
    for (const name of ['Adjust Slot Depth', 'Adjust Slot Width', 'Adjust Tab Height']) expect(checkbox(name)).toBeChecked();
    expect(screen.queryByText(/must be greater than 0/)).toBeNull();

    fireEvent.click(checkbox('Adjust Slot Width'));
    await act(async () => { fireEvent.click(button('Apply')); });
    expect(resizeSlots).toHaveBeenCalledWith(['obj-1'], expect.objectContaining({ adjustSlotWidth: false }));
    expect(onClose).not.toHaveBeenCalled();
    await act(async () => { fireEvent.click(button('OK')); });
    expect(resizeSlots).toHaveBeenCalledTimes(2);
    expect(onClose).toHaveBeenCalledOnce();

    fireEvent.change(spin('New Thickness (mm)'), { target: { value: '0' } });
    expect(screen.getByText('Old Material Thickness and New Thickness must be greater than 0. Tolerance must be 0 or greater.')).toBeInTheDocument();
    expect(button('Apply')).toBeDisabled();
    expect(button('OK')).toBeDisabled();
    expect(button('Cancel')).toBeEnabled();
  });

  it('Escape, the backdrop and Cancel all close it', () => {
    useProjectStore.setState({ project: makeProject() });
    const onClose = vi.fn();
    renderDialog(<ResizeSlotsDialog objectIds={['obj-1']} onClose={onClose} />);
    pressEscape();
    expect(onClose).toHaveBeenCalledTimes(1);
    clickBackdrop(dialogNamed('Resize Slots'));
    expect(onClose).toHaveBeenCalledTimes(2);
    fireEvent.click(button('Cancel'));
    expect(onClose).toHaveBeenCalledTimes(3);
  });
});

// ---------------------------------------------------------------------------

describe('Close selected paths with tolerance', () => {
  beforeEach(() => {
    vi.spyOn(projectService, 'countOpenPathsWithTolerance').mockResolvedValue({ openShapesFound: 3, shapesClosed: 1, remainingOpen: 2, objectIds: [] });
    vi.spyOn(projectService, 'closeSelectedPathsWithTolerance').mockResolvedValue({ openShapesFound: 3, shapesClosed: 3, remainingOpen: 0, objectIds: [] });
  });

  it('threshold slider, two modes, the counts, Cancel and Apply', async () => {
    useProjectStore.setState({ loadProject: vi.fn().mockResolvedValue(undefined) });
    renderDialog(<CloseSelectedPathsWithToleranceDialog objectIds={['obj-1']} onClose={vi.fn()} />);

    expect(dialogNamed('Close Selected Paths With Tolerance')).toBeInTheDocument();
    expect(screen.getByRole('slider', { name: 'Distance Threshold' })).toHaveValue('0.5');
    expect(screen.getByRole('slider', { name: 'Distance Threshold' })).toHaveFocus();
    expect(screen.getByText('0.50 mm')).toBeInTheDocument();
    // The slider's range ends, in the display unit.
    expect(screen.getByText('0.01')).toBeInTheDocument();
    expect(screen.getByText('5')).toBeInTheDocument();
    expect(radio('Move Ends Together')).toBeChecked();
    expect(radio('Join With Line')).not.toBeChecked();
    expect(await screen.findByText('Open shapes found: 3')).toBeInTheDocument();
    expect(screen.getByText('Shapes closed: 1')).toBeInTheDocument();
    expect(screen.getByText('Remaining open: 2')).toBeInTheDocument();

    fireEvent.click(radio('Join With Line'));
    fireEvent.change(screen.getByRole('slider', { name: 'Distance Threshold' }), { target: { value: '1.5' } });
    await act(async () => { fireEvent.click(button('Apply')); });
    expect(projectService.closeSelectedPathsWithTolerance).toHaveBeenCalledWith(['obj-1'], 1.5, 'join_with_line');
    expect(await screen.findByText('Shapes closed: 3')).toBeInTheDocument();
  });

  it('Escape does nothing; the backdrop and Cancel close it', async () => {
    const onClose = vi.fn();
    renderDialog(<CloseSelectedPathsWithToleranceDialog objectIds={['obj-1']} onClose={onClose} />);
    await screen.findByText('Open shapes found: 3');
    pressEscape();
    expect(onClose).not.toHaveBeenCalled();
    clickBackdrop(dialogNamed('Close Selected Paths With Tolerance'));
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.click(button('Cancel'));
    expect(onClose).toHaveBeenCalledTimes(2);
  });
});

// ---------------------------------------------------------------------------

describe('Artwork bounds', () => {
  async function open(design = true, bounds = { min: { x: 1200, y: 30 }, max: { x: 1220, y: 70 } }) {
    const project = makeProject({
      workspace: { bed_width_mm: 100, bed_height_mm: 80, origin: 'bottom_left' },
      objects: [makeProjectObject({ id: 'a', name: 'Petal', bounds })],
    });
    const edit = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project, selectedObjectIds: [], updateObjectBoundsBatch: edit });
    useUiStore.setState({ workspaceMode: design ? 'design' : 'run' });
    vi.spyOn(previewService, 'generatePreview').mockRejectedValue({
      details: { kind: 'bounds_exceeded', violation: { axis: 'x', boundary: 'max', amount_mm: 1120, source_object_id: 'a' } },
    });
    setCanvasViewportSize({ width: 800, height: 600 });
    await usePreviewStore.getState().generatePreview();
    renderDialog(<ArtworkBoundsDialog />);
    return edit;
  }

  it('summary, sizes, Cancel, Show artwork and Move inside', async () => {
    const edit = await open();
    expect(dialogNamed('Artwork outside the workspace')).toBeInTheDocument();
    expect(screen.getByText(/“Petal” extends/)).toBeInTheDocument();
    expect(screen.getByText('Machine workspace')).toBeInTheDocument();
    expect(screen.getByText('100 × 80 mm')).toBeInTheDocument();
    expect(button('Cancel')).toBeInTheDocument();
    expect(button('Show artwork')).toBeInTheDocument();
    fireEvent.click(button('Move inside'));
    expect(edit).toHaveBeenCalledOnce();
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('outside Design mode it only shows the artwork', async () => {
    await open(false);
    expect(screen.getByText('Automatic placement is unavailable for this artwork.')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Move inside' })).toBeNull();
    fireEvent.click(button('Show artwork'));
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('Escape and Cancel dismiss it, the backdrop does nothing', async () => {
    await open();
    clickBackdrop(dialogNamed('Artwork outside the workspace'));
    expect(dialogNamed('Artwork outside the workspace')).toBeInTheDocument();
    pressEscape();
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('Cancel dismisses it', async () => {
    await open();
    fireEvent.click(button('Cancel'));
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('artwork too big to fit shows the scaled size and Scale to fit scales it', async () => {
    // 200 x 40 mm on a 100 x 80 mm bed: halved to 100 x 20 mm.
    const edit = await open(true, { min: { x: 1200, y: 30 }, max: { x: 1400, y: 70 } });
    expect(screen.getByText('200 × 40 mm')).toBeInTheDocument();
    expect(screen.getByText('→ 100 × 20 mm')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Move inside' })).toBeNull();
    fireEvent.click(button('Scale to fit'));
    expect(edit).toHaveBeenCalledWith([{ id: 'a', bounds: { min: { x: 0, y: 30 }, max: { x: 100, y: 50 } } }]);
    expect(screen.queryByRole('dialog')).toBeNull();
  });
});

// ---------------------------------------------------------------------------

describe('Nest', () => {
  it('spacing, three options, Cancel and Nest', async () => {
    useProjectStore.setState({ project: makeProject() });
    const onClose = vi.fn();
    renderDialog(<NestDialog objectIds={['obj-1']} onClose={onClose} />);
    expect(dialogNamed('Nest Selected')).toBeInTheDocument();
    expect(spin('Minimum spacing (mm)')).toBeInTheDocument();
    expect(checkbox('Allow rotation')).toBeInTheDocument();
    expect(checkbox('Keep contained objects with parent')).toBeInTheDocument();
    expect(checkbox('Allow mirror')).toBeInTheDocument();
    expect(button('Cancel')).toBeInTheDocument();
    fireEvent.click(checkbox('Allow mirror'));
    await act(async () => { fireEvent.click(button('Nest')); });
    expect(onClose).toHaveBeenCalledOnce();
    expect(nestSelected).toHaveBeenCalledWith(expect.objectContaining({ allowMirror: !initial.ui.nestSettings.allowMirror }), ['obj-1']);
  });

  it('Ctrl+Enter nests; Nest is disabled while nesting runs', async () => {
    useProjectStore.setState({ project: makeProject() });
    const onClose = vi.fn();
    const { unmount } = renderDialog(<NestDialog objectIds={['obj-1']} onClose={onClose} />);
    await act(async () => { fireEvent.keyDown(window, { key: 'Enter', ctrlKey: true }); });
    expect(nestSelected).toHaveBeenCalled();
    unmount();
    useUiStore.setState({ nestingInProgress: true });
    renderDialog(<NestDialog objectIds={['obj-1']} onClose={onClose} />);
    expect(button('Nest')).toBeDisabled();
  });

  it('Escape, the backdrop and Cancel all close it', () => {
    useProjectStore.setState({ project: makeProject() });
    const onClose = vi.fn();
    renderDialog(<NestDialog objectIds={['obj-1']} onClose={onClose} />);
    pressEscape();
    expect(onClose).toHaveBeenCalledTimes(1);
    clickBackdrop(dialogNamed('Nest Selected'));
    expect(onClose).toHaveBeenCalledTimes(2);
    fireEvent.click(button('Cancel'));
    expect(onClose).toHaveBeenCalledTimes(3);
  });
});

// ---------------------------------------------------------------------------

describe('Copy along path', () => {
  it('copies, rotate, scale, final scale gate, Close and Apply', async () => {
    const copyAlongPath = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({ project: makeProject(), copyAlongPath });
    const onClose = vi.fn();
    renderDialog(<CopyAlongPathDialog objectIds={['obj-1']} pathObjectId="path-1" onClose={onClose} />);
    expect(dialogNamed('Copy Along Path')).toBeInTheDocument();
    expect(spin('Number of Copies')).toHaveValue(6);
    expect(checkbox('Rotate Copies')).toBeChecked();
    expect(checkbox('Scale Copies')).not.toBeChecked();
    expect(spin('Final Scale %')).toBeDisabled();
    fireEvent.click(checkbox('Scale Copies'));
    expect(spin('Final Scale %')).toBeEnabled();
    expect(button('Close')).toBeInTheDocument();
    expect(button('Apply')).toHaveAttribute('data-testid', 'copy-along-path-submit');
    await act(async () => { fireEvent.click(button('Apply')); });
    expect(copyAlongPath).toHaveBeenCalledWith(['obj-1'], 'path-1', { count: 6, rotateCopies: true, scaleCopies: true, finalScalePercent: 100 });
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('Escape, the backdrop and Close all close it', () => {
    useProjectStore.setState({ project: makeProject() });
    const onClose = vi.fn();
    renderDialog(<CopyAlongPathDialog objectIds={['obj-1']} pathObjectId="path-1" onClose={onClose} />);
    pressEscape();
    expect(onClose).toHaveBeenCalledTimes(1);
    clickBackdrop(dialogNamed('Copy Along Path'));
    expect(onClose).toHaveBeenCalledTimes(2);
    fireEvent.click(button('Close'));
    expect(onClose).toHaveBeenCalledTimes(3);
  });
});

// ---------------------------------------------------------------------------

describe('Print', () => {
  it('two choice groups with their test ids, description, Cancel and Print', async () => {
    const printProject = vi.spyOn(printService, 'printProject').mockResolvedValue(undefined);
    const onClose = vi.fn();
    renderDialog(<PrintDialog onClose={onClose} />);
    expect(dialogNamed('Print')).toBeInTheDocument();
    expect(screen.getByText('Choose how the project should appear, then continue in the system print dialog.')).toBeInTheDocument();
    const color = screen.getByRole('radiogroup', { name: 'Color' });
    const appearance = screen.getByRole('radiogroup', { name: 'Artwork Appearance' });
    expect(within(color).getByRole('radio', { name: 'Black' })).toBeChecked();
    expect(within(color).getByRole('radio', { name: 'Layer Colors' })).toHaveAttribute('data-testid', 'print-option-color');
    expect(within(color).getByRole('radio', { name: 'Black' })).toHaveAttribute('data-testid', 'print-option-black');
    expect(within(appearance).getByRole('radio', { name: 'By Layer Operation' })).toHaveAttribute('data-testid', 'print-option-operation');
    expect(within(appearance).getByRole('radio', { name: 'Outlines Only' })).toHaveAttribute('data-testid', 'print-option-outline');
    fireEvent.click(radio('Layer Colors'));
    expect(radio('Layer Colors')).toBeChecked();
    expect(button('Cancel')).toBeInTheDocument();
    await act(async () => { fireEvent.click(button('Print...')); });
    expect(printProject).toHaveBeenCalledWith('color', 'operation');
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('shows a print failure as an alert and stays open', async () => {
    vi.spyOn(printService, 'printProject').mockRejectedValue('printer on fire');
    const onClose = vi.fn();
    renderDialog(<PrintDialog onClose={onClose} />);
    await act(async () => { fireEvent.click(button('Print...')); });
    expect(screen.getByRole('alert')).toHaveTextContent('printer on fire');
    expect(onClose).not.toHaveBeenCalled();
  });

  it('Escape, the backdrop and Cancel close it; while printing only Escape does', async () => {
    let finish: () => void = () => {};
    vi.spyOn(printService, 'printProject').mockImplementation(() => new Promise<void>((resolve) => { finish = resolve; }));
    const onClose = vi.fn();
    renderDialog(<PrintDialog onClose={onClose} />);
    pressEscape();
    expect(onClose).toHaveBeenCalledTimes(1);
    clickBackdrop(dialogNamed('Print'));
    expect(onClose).toHaveBeenCalledTimes(2);
    fireEvent.click(button('Cancel'));
    expect(onClose).toHaveBeenCalledTimes(3);

    fireEvent.click(button('Print...'));
    expect(button('Preparing...')).toBeDisabled();
    expect(button('Cancel')).toBeDisabled();
    clickBackdrop(dialogNamed('Print'));
    expect(onClose).toHaveBeenCalledTimes(3);
    pressEscape();
    expect(onClose).toHaveBeenCalledTimes(4);
    await act(async () => { finish(); });
  });
});

// ---------------------------------------------------------------------------

describe('Barcode', () => {
  const ONE_D = ['code128', 'code39', 'code93', 'codabar', 'standard_2_of_5', 'ean13', 'ean8', 'upc_a'];
  const ALL = [...ONE_D, 'qr_code', 'data_matrix', 'pdf417'];

  it('offers every code type, QR first by default', () => {
    renderDialog(<BarcodeDialog layerId="layer-1" onClose={vi.fn()} />);
    expect(dialogNamed('Create Barcode')).toBeInTheDocument();
    expect(optionLabels('Type')).toEqual([
      'Code 128', 'Code 39', 'Code 93', 'CodaBar', 'Standard 2 of 5', 'EAN-13', 'EAN-8', 'UPC-A', 'QR Code', 'DataMatrix', 'PDF417',
    ]);
    expect(screen.getByRole('combobox', { name: 'Type' })).toHaveTextContent('QR Code');
  });

  it.each(ALL)('%s shows its own fields', async (type) => {
    renderDialog(<BarcodeDialog layerId="layer-1" onClose={vi.fn()} />);
    await chooseOptionByValue('Type', type);
    expect(screen.getByRole('textbox', { name: 'Data' })).toBeInTheDocument();
    expect(spin('Width (mm)')).toBeInTheDocument();
    expect(spin('Height (mm)')).toBeInTheDocument();
    const isQr = type === 'qr_code';
    expect(screen.queryByRole('checkbox', { name: 'Show Text' }) !== null).toBe(ONE_D.includes(type));
    expect(screen.queryByRole('checkbox', { name: 'Force Square' }) !== null).toBe(type === 'data_matrix');
    expect(screen.queryByRole('combobox', { name: 'QR Error' }) !== null).toBe(isQr);
    expect(screen.queryByRole('radiogroup', { name: 'Mode' }) !== null).toBe(isQr);
    expect(button('Cancel')).toBeInTheDocument();
    expect(button('Create')).toHaveAttribute('data-testid', 'barcode-submit');
    expect(button('Create')).toBeDisabled();
  });

  it('QR WIFI and Contact modes swap in their own fields', () => {
    renderDialog(<BarcodeDialog layerId="layer-1" onClose={vi.fn()} />);
    expect(radio('Text')).toBeChecked();
    fireEvent.click(radio('WIFI'));
    expect(screen.queryByRole('textbox', { name: 'Data' })).toBeNull();
    expect(screen.getByRole('textbox', { name: 'SSID' })).toBeInTheDocument();
    expect(screen.getByRole('textbox', { name: 'Password' })).toBeInTheDocument();
    expect(optionLabels('Security')).toEqual(['WPA/WPA2', 'WEP', 'None']);
    fireEvent.click(radio('Contact'));
    for (const name of ['Name', 'Organization', 'Phone', 'Email']) expect(screen.getByRole('textbox', { name })).toBeInTheDocument();
    expect(optionLabels('QR Error')).toEqual(['Low', 'Medium', 'Quartile', 'High']);
  });

  it('creates a 1D code with its show-text option', async () => {
    const addObject = vi.spyOn(useProjectStore.getState(), 'addObject').mockResolvedValue(makeProjectObject());
    const onClose = vi.fn();
    renderDialog(<BarcodeDialog layerId="layer-1" onClose={onClose} />);
    await chooseOptionByValue('Type', 'ean13');
    fireEvent.click(checkbox('Show Text'));
    fireEvent.change(screen.getByRole('textbox', { name: 'Data' }), { target: { value: '123' } });
    await act(async () => { fireEvent.click(button('Create')); });
    expect(addObject).toHaveBeenCalledWith('Barcode (EAN-13)', 'layer-1',
      expect.objectContaining({ barcode_type: 'ean13', data: '123', options: expect.objectContaining({ show_text: false }) }),
      expect.any(Object));
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('Escape, the backdrop and Cancel all close it', () => {
    const onClose = vi.fn();
    renderDialog(<BarcodeDialog layerId="layer-1" onClose={onClose} />);
    pressEscape();
    expect(onClose).toHaveBeenCalledTimes(1);
    clickBackdrop(dialogNamed('Create Barcode'));
    expect(onClose).toHaveBeenCalledTimes(2);
    fireEvent.click(button('Cancel'));
    expect(onClose).toHaveBeenCalledTimes(3);
  });
});

// ---------------------------------------------------------------------------

describe('Text personalization', () => {
  const object = makeProjectObject({ id: 'label', data: makeTextObjectData({ content: 'SN', variable_text: undefined }) });

  beforeEach(() => {
    useProjectStore.setState({ project: makeProject({ objects: [object] }), selectedObjectIds: [object.id] });
    vi.spyOn(variableTextService, 'generateBatchPreview').mockImplementation(async (_id, config) =>
      Array.from({ length: config.source.totalCopies }, (_, index) => `Preview ${index + 1}`));
  });

  it('serial controls, template, copies, spacing, preview and the three buttons', async () => {
    renderDialog(<TextPersonalizationDialog objectId="label" onClose={vi.fn()} />);
    expect(dialogNamed('Personalize Text...')).toBeInTheDocument();
    expect(screen.getByRole('combobox', { name: 'Mode' })).toHaveTextContent('Serial Number');
    expect(spin('Start')).toBeInTheDocument();
    expect(spin('Advance By')).toBeInTheDocument();
    expect(spin('Serial Padding')).toBeInTheDocument();
    expect(screen.getByRole('textbox', { name: 'Template' })).toHaveValue('SN-{Serial}');
    expect(spin('Copies')).toBeInTheDocument();
    expect(spin('Horizontal spacing (mm)')).toBeInTheDocument();
    expect(spin('Vertical spacing (mm)')).toBeInTheDocument();
    expect(screen.getByRole('region', { name: 'Preview' })).toBeInTheDocument();
    expect(screen.getByText('Check every result before creating copies. Copies keep these values as editable text.')).toBeInTheDocument();
    expect(screen.getByText('The original text is kept as a reusable template.')).toBeInTheDocument();
    expect(await screen.findByText('Preview 1')).toBeInTheDocument();
    expect(button('Cancel')).toBeEnabled();
    expect(button('Apply')).toBeEnabled();
    expect(button('Create copies')).toBeEnabled();
  });

  it('date and CSV modes show their own controls', async () => {
    renderDialog(<TextPersonalizationDialog objectId="label" onClose={vi.fn()} />);
    await chooseOptionByValue('Mode', 'date_time');
    expect(screen.getByRole('combobox', { name: 'Date format' })).toBeInTheDocument();
    expect(screen.getByText('Dates use this computer’s local time. Choose a format, then add any text you need to the template.')).toBeInTheDocument();
    expect(button('Refresh date/time')).toBeInTheDocument();
    await chooseOptionByValue('Mode', 'merge_csv');
    expect(button('Load CSV...')).toBeInTheDocument();
    expect(screen.getByText('No CSV loaded')).toBeInTheDocument();
    expect(screen.getByRole('alert')).toBeInTheDocument();
    expect(button('Create copies')).toBeDisabled();
  });

  it('a loaded CSV shows its file, one insert button per column and the first row', async () => {
    vi.mocked(openFileDialog).mockResolvedValueOnce('/data/people.csv');
    vi.spyOn(variableTextService, 'loadCsvFile').mockResolvedValue({ headers: ['Name', 'Code'], rows: [['Ann', '1'], ['Bo', '2'], ['Cy', '3']] });
    renderDialog(<TextPersonalizationDialog objectId="label" onClose={vi.fn()} />);
    await chooseOptionByValue('Mode', 'merge_csv');
    await act(async () => { fireEvent.click(button('Load CSV...')); });
    expect(variableTextService.loadCsvFile).toHaveBeenCalledWith('/data/people.csv');
    expect(screen.getByText('people.csv (3 rows)')).toBeInTheDocument();
    expect(screen.getByRole('textbox', { name: 'Template' })).toHaveValue('{CSV:Name}');
    fireEvent.click(button('Code'));
    expect(screen.getByRole('textbox', { name: 'Template' })).toHaveValue('{CSV:Name}{CSV:Code}');
    expect(button('Name')).toBeInTheDocument();
    expect(spin('First data row')).toHaveValue(1);
    expect(await screen.findByText('Preview 1')).toBeInTheDocument();
    // Starting at row 2, three copies run past the last row.
    fireEvent.change(spin('First data row'), { target: { value: '2' } });
    expect(spin('First data row')).toHaveValue(2);
    expect(screen.getByRole('alert')).toHaveTextContent('Load a CSV and choose a range within its data rows.');
  });

  it('Escape and Cancel close it, the backdrop does nothing', async () => {
    const onClose = vi.fn();
    renderDialog(<TextPersonalizationDialog objectId="label" onClose={onClose} />);
    await screen.findByText('Preview 1');
    clickBackdrop(dialogNamed('Personalize Text...'));
    expect(onClose).not.toHaveBeenCalled();
    pressEscape();
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.click(button('Cancel'));
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it('while busy neither Escape nor Cancel closes it', async () => {
    let finish: (value: boolean) => void = () => {};
    useProjectStore.setState({ updateObjectData: vi.fn(() => new Promise<boolean>((resolve) => { finish = resolve; })) });
    const onClose = vi.fn();
    renderDialog(<TextPersonalizationDialog objectId="label" onClose={onClose} />);
    await screen.findByText('Preview 1');
    fireEvent.click(button('Apply'));
    expect(button('Cancel')).toBeDisabled();
    pressEscape();
    expect(onClose).not.toHaveBeenCalled();
    await act(async () => { finish(false); });
  });
});

// ---------------------------------------------------------------------------

describe('Boolean assistant', () => {
  const sources = [
    { id: 'shape-a', name: 'Shape A', bounds: { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }, pathData: 'M0 0 L10 0 L10 10 Z' },
    { id: 'shape-b', name: 'Shape B', bounds: { min: { x: 5, y: 5 }, max: { x: 15, y: 15 } }, pathData: 'M5 5 L15 5 L15 15 Z' },
    { id: 'shape-c', name: 'Shape C', bounds: { min: { x: 9, y: 9 }, max: { x: 19, y: 19 } }, pathData: 'M9 9 L19 9 L19 19 Z' },
  ];
  const preview = (operation: string) => ({
    operation,
    sources,
    result: makeProjectObject({
      id: 'result', bounds: { min: { x: 0, y: 0 }, max: { x: 19, y: 19 } },
      data: { type: 'vector_path' as const, path_data: 'M0 0 L19 0 L19 19 Z', closed: true },
    }),
  });

  beforeEach(() => {
    useProjectStore.setState({
      project: makeProject({ objects: sources.map(({ id }) => makeProjectObject({ id })) }),
    });
    mockInvoke.mockImplementation(async (cmd: string, args: { operation: string }) =>
      cmd === 'boolean_assistant_preview' ? preview(args.operation) : null);
  });

  const OPERATIONS = [
    ['Union', 'union', 'booleanUnion'],
    ['Subtract', 'subtract', 'booleanSubtract'],
    ['Intersection', 'intersection', 'booleanIntersection'],
    ['Weld', 'weld', 'booleanWeld'],
    ['Exclude', 'exclude', 'booleanExclude'],
  ] as const;

  it.each(OPERATIONS)('%s previews and applies its own operation', async (label, operation, action) => {
    const commit = vi.spyOn(useProjectStore.getState(), action).mockResolvedValue(undefined as never);
    const onClose = vi.fn();
    renderDialog(<BooleanAssistantDialog objectIds={['shape-a', 'shape-b', 'shape-c']} onClose={onClose} />);
    expect(dialogNamed('Boolean Assistant')).toBeInTheDocument();
    expect(screen.getByRole('radiogroup', { name: 'Boolean Assistant' })).toBeInTheDocument();
    await screen.findByTestId('boolean-assistant-preview');
    fireEvent.click(radio(label));
    expect(radio(label)).toBeChecked();
    const ids = operation === 'weld' ? ['shape-a', 'shape-b', 'shape-c'] : ['shape-a', 'shape-b'];
    await waitFor(() => expect(mockInvoke).toHaveBeenLastCalledWith('boolean_assistant_preview', { objectIds: ids, operation }));
    await screen.findByTestId('boolean-assistant-preview');
    expect(screen.getByText(`${ids.length} shapes`)).toBeInTheDocument();
    expect(screen.getByText(operation === 'subtract' ? 'Shape A minus Shape B' : label, { selector: 'div' })).toBeInTheDocument();
    await act(async () => { fireEvent.click(screen.getByTestId('boolean-assistant-apply')); });
    if (operation === 'weld') expect(commit).toHaveBeenCalledWith(ids);
    else expect(commit).toHaveBeenCalledWith('shape-a', 'shape-b');
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('shows a preview failure and keeps Apply disabled', async () => {
    vi.spyOn(vectorService, 'booleanAssistantPreview').mockRejectedValue('no overlap');
    renderDialog(<BooleanAssistantDialog objectIds={['shape-a', 'shape-b']} onClose={vi.fn()} />);
    expect(await screen.findByText('Operation failed: no overlap')).toBeInTheDocument();
    expect(button('Apply')).toBeDisabled();
  });

  it('Escape, the backdrop and Cancel all close it', async () => {
    const onClose = vi.fn();
    renderDialog(<BooleanAssistantDialog objectIds={['shape-a', 'shape-b']} onClose={onClose} />);
    await screen.findByTestId('boolean-assistant-preview');
    pressEscape();
    expect(onClose).toHaveBeenCalledTimes(1);
    clickBackdrop(dialogNamed('Boolean Assistant'));
    expect(onClose).toHaveBeenCalledTimes(2);
    fireEvent.click(button('Cancel'));
    expect(onClose).toHaveBeenCalledTimes(3);
  });
});

// ---------------------------------------------------------------------------

describe('PDF page picker', () => {
  function ask() {
    const finish = vi.fn((page: number | null) => {
      void page;
      usePdfPagePickerStore.setState({ request: null });
    });
    usePdfPagePickerStore.setState({ request: { id: 1, filename: 'artwork.pdf', pageCount: 5, finish } });
    renderDialog(<PdfPagePickerDialog />);
    return finish;
  }

  it('file name, page number, range, Cancel and Import Page', () => {
    const finish = ask();
    expect(dialogNamed('Choose a PDF page')).toBeInTheDocument();
    expect(screen.getByText('artwork.pdf')).toBeInTheDocument();
    const page = spin('Page number');
    expect(page).toHaveFocus();
    expect(page).toHaveValue(null);
    expect(page).toBeRequired();
    expect(page).toHaveAccessibleDescription('Enter a page from 1 to 5.');
    expect(button('Import Page')).toBeDisabled();
    fireEvent.change(page, { target: { value: '6' } });
    expect(button('Import Page')).toBeDisabled();
    fireEvent.change(page, { target: { value: '3' } });
    fireEvent.click(button('Import Page'));
    expect(finish).toHaveBeenCalledWith(3);
  });

  it('Enter in the page field imports the page', () => {
    const finish = ask();
    fireEvent.change(spin('Page number'), { target: { value: '2' } });
    fireEvent.submit(spin('Page number'));
    expect(finish).toHaveBeenCalledWith(2);
  });

  it('Escape and Cancel cancel, the backdrop does nothing', () => {
    const finish = ask();
    clickBackdrop(dialogNamed('Choose a PDF page'));
    expect(finish).not.toHaveBeenCalled();
    pressEscape();
    expect(finish).toHaveBeenCalledWith(null);
  });

  it('Cancel cancels', () => {
    const finish = ask();
    fireEvent.click(button('Cancel'));
    expect(finish).toHaveBeenCalledWith(null);
  });
});

// ---------------------------------------------------------------------------

describe('Recovery', () => {
  const file = (n: number): RecoveryInfo => ({
    path: `/recovery/${n}.lzrproj`, project_name: `Project ${n}`,
  } as RecoveryInfo);

  function show(count: number) {
    const handlers = { onRestore: vi.fn(), onDiscard: vi.fn(), onDiscardAll: vi.fn(), onClose: vi.fn() };
    const recoveries = Array.from({ length: count }, (_, i) => file(i + 1));
    renderDialog(<RecoveryDialog recoveries={recoveries} {...handlers} />);
    return { ...handlers, recoveries };
  }

  const recoveryDialog = () => dialogNamed('Recovery Files Found');

  it('one file: title, description, Restore, Discard, Discard All and Close', () => {
    const h = show(1);
    expect(recoveryDialog()).toBeInTheDocument();
    expect(screen.getByText('Unsaved work was found from a previous session. Would you like to restore it?')).toBeInTheDocument();
    expect(screen.getByText('Project 1')).toBeInTheDocument();
    fireEvent.click(button('Restore'));
    expect(h.onRestore).toHaveBeenCalledWith('/recovery/1.lzrproj');
    fireEvent.click(button('Discard'));
    expect(h.onDiscard).toHaveBeenCalledWith('/recovery/1.lzrproj');
    fireEvent.click(button('Discard All'));
    expect(h.onDiscardAll).toHaveBeenCalledOnce();
    fireEvent.click(button('Close'));
    expect(h.onClose).toHaveBeenCalledOnce();
  });

  it('three files: one Restore and Discard per file, in order', () => {
    const h = show(3);
    for (const n of [1, 2, 3]) expect(screen.getByText(`Project ${n}`)).toBeInTheDocument();
    const restores = screen.getAllByRole('button', { name: 'Restore' });
    const discards = screen.getAllByRole('button', { name: 'Discard' });
    expect(restores).toHaveLength(3);
    expect(discards).toHaveLength(3);
    fireEvent.click(restores[2]);
    expect(h.onRestore).toHaveBeenCalledWith('/recovery/3.lzrproj');
    fireEvent.click(discards[1]);
    expect(h.onDiscard).toHaveBeenCalledWith('/recovery/2.lzrproj');
  });

  it('Escape, the backdrop and Close all close it', () => {
    const h = show(1);
    pressEscape();
    expect(h.onClose).toHaveBeenCalledTimes(1);
    clickBackdrop(recoveryDialog());
    expect(h.onClose).toHaveBeenCalledTimes(2);
    fireEvent.click(button('Close'));
    expect(h.onClose).toHaveBeenCalledTimes(3);
  });
});
