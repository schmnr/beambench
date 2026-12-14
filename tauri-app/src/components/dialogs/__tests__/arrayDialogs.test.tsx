import { describe, it, expect, vi, afterEach } from 'vitest';
import { act, render, screen, cleanup, fireEvent, waitFor } from '@testing-library/react';
import { GridArrayPropertiesSection } from '../../properties/GridArrayPropertiesSection';
import { CircularArrayPropertiesSection } from '../../properties/CircularArrayPropertiesSection';
import { CopyAlongPathDialog } from '../CopyAlongPathDialog';
import { useProjectStore } from '../../../stores/projectStore';
import { selectedOptionLabel } from '../../../test-utils/selectHelpers';

const mockInvoke = vi.fn().mockResolvedValue(null);
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const initialProjectState = useProjectStore.getState();

afterEach(() => {
  cleanup();
  mockInvoke.mockClear();
  useProjectStore.setState(initialProjectState, true);
});

describe('Grid array section', () => {
  it('submit calls gridArray with correct params', async () => {
    const spy = vi.spyOn(useProjectStore.getState(), 'gridArray').mockResolvedValue(undefined);
    const onClose = vi.fn();
    render(<GridArrayPropertiesSection objectIds={['obj-1']} onClose={onClose} />);

    fireEvent.click(screen.getByTestId('grid-array-submit'));

    await waitFor(() => {
      expect(spy).toHaveBeenCalledWith(expect.objectContaining({
        objectIds: ['obj-1'],
        rows: 2,
        cols: 2,
        hSpacingMm: 5,
        vSpacingMm: 5,
      }));
    });
    await waitFor(() => {
      expect(onClose).toHaveBeenCalled();
    });
    spy.mockRestore();
  });

  it('keeps the section open when gridArray fails', async () => {
    const spy = vi.spyOn(useProjectStore.getState(), 'gridArray').mockRejectedValue(new Error('fail'));
    const onClose = vi.fn();
    render(<GridArrayPropertiesSection objectIds={['obj-1']} onClose={onClose} />);

    fireEvent.click(screen.getByTestId('grid-array-submit'));

    await waitFor(() => {
      expect(spy).toHaveBeenCalled();
    });
    // The section should NOT close on failure
    expect(onClose).not.toHaveBeenCalled();
    spy.mockRestore();
  });

  it('refuses to submit after the active project changes', async () => {
    useProjectStore.setState({
      project: {
        metadata: { project_id: 'p1', project_name: 'Project A', created_at: '', modified_at: '' },
        workspace: { bed_width_mm: 400, bed_height_mm: 400 },
        layers: [],
        objects: [{
          id: 'obj-1',
          name: 'Shape A',
          visible: true,
          locked: false,
          transform: { a: 1, b: 0, c: 0, d: 1, tx: 0, ty: 0 },
          bounds: { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } },
          layer_id: 'l1',
          z_index: 0,
          data: { type: 'shape', shape_type: 'rect' },
        }],
      } as never,
    });

    const spy = vi.spyOn(useProjectStore.getState(), 'gridArray').mockResolvedValue(undefined);
    const onClose = vi.fn();
    render(<GridArrayPropertiesSection objectIds={['obj-1']} onClose={onClose} />);

    act(() => {
      useProjectStore.setState({
        project: {
          metadata: { project_id: 'p2', project_name: 'Project B', created_at: '', modified_at: '' },
          workspace: { bed_width_mm: 400, bed_height_mm: 400 },
          layers: [],
          objects: [],
        } as never,
      });
    });

    fireEvent.click(screen.getByTestId('grid-array-submit'));

    await waitFor(() => {
      expect(onClose).toHaveBeenCalled();
    });
    expect(spy).not.toHaveBeenCalled();
    spy.mockRestore();
  });
});

describe('Circular array section', () => {
  it('submit calls circularArray with correct params', async () => {
    const spy = vi.spyOn(useProjectStore.getState(), 'circularArray').mockResolvedValue(undefined);
    const onClose = vi.fn();
    render(<CircularArrayPropertiesSection objectIds={['obj-1']} onClose={onClose} />);

    fireEvent.click(screen.getByTestId('circular-array-submit'));

    await waitFor(() => {
      expect(spy).toHaveBeenCalledWith(expect.objectContaining({
        objectIds: ['obj-1'],
        count: 6,
        radiusMm: 50,
        rotateCopies: true,
      }));
    });
    await waitFor(() => {
      expect(onClose).toHaveBeenCalled();
    });
    spy.mockRestore();
  });

  it('keeps the section open when circularArray fails', async () => {
    const spy = vi.spyOn(useProjectStore.getState(), 'circularArray').mockRejectedValue(new Error('fail'));
    const onClose = vi.fn();
    render(<CircularArrayPropertiesSection objectIds={['obj-1']} onClose={onClose} />);

    fireEvent.click(screen.getByTestId('circular-array-submit'));

    await waitFor(() => {
      expect(spy).toHaveBeenCalled();
    });
    expect(onClose).not.toHaveBeenCalled();
    spy.mockRestore();
  });

  it('disables "Object as center" with single selection', () => {
    render(<CircularArrayPropertiesSection objectIds={['obj-1']} onClose={vi.fn()} />);
    expect(selectedOptionLabel('Center Mode')).toBe('Auto from selection');
    fireEvent.click(screen.getByRole('combobox', { name: 'Center Mode' }));
    const chooseOption = screen.getByRole('listbox').querySelector('[role="option"][data-value="chooseObject"]');
    expect(chooseOption).not.toBeNull();
    expect(chooseOption!.getAttribute('aria-disabled')).toBe('true');
  });

  it('enables "Object as center" with multi selection', () => {
    render(<CircularArrayPropertiesSection objectIds={['obj-1', 'obj-2']} onClose={vi.fn()} />);
    expect(selectedOptionLabel('Center Mode')).toBe('Auto from selection');
    fireEvent.click(screen.getByRole('combobox', { name: 'Center Mode' }));
    const chooseOption = screen.getByRole('listbox').querySelector('[role="option"][data-value="chooseObject"]');
    expect(chooseOption).not.toBeNull();
    expect(chooseOption!.hasAttribute('aria-disabled')).toBe(false);
  });

  it('refuses to submit after the active project changes', async () => {
    useProjectStore.setState({
      project: {
        metadata: { project_id: 'p1', project_name: 'Project A', created_at: '', modified_at: '' },
        workspace: { bed_width_mm: 400, bed_height_mm: 400 },
        layers: [],
        objects: [{
          id: 'obj-1',
          name: 'Shape A',
          visible: true,
          locked: false,
          transform: { a: 1, b: 0, c: 0, d: 1, tx: 0, ty: 0 },
          bounds: { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } },
          layer_id: 'l1',
          z_index: 0,
          data: { type: 'shape', shape_type: 'rect' },
        }],
      } as never,
    });

    const spy = vi.spyOn(useProjectStore.getState(), 'circularArray').mockResolvedValue(undefined);
    const onClose = vi.fn();
    render(<CircularArrayPropertiesSection objectIds={['obj-1']} onClose={onClose} />);

    act(() => {
      useProjectStore.setState({
        project: {
          metadata: { project_id: 'p2', project_name: 'Project B', created_at: '', modified_at: '' },
          workspace: { bed_width_mm: 400, bed_height_mm: 400 },
          layers: [],
          objects: [],
        } as never,
      });
    });

    fireEvent.click(screen.getByTestId('circular-array-submit'));

    await waitFor(() => {
      expect(onClose).toHaveBeenCalled();
    });
    expect(spy).not.toHaveBeenCalled();
    spy.mockRestore();
  });
});

describe('CopyAlongPathDialog', () => {
  it('renders all form fields', () => {
    render(<CopyAlongPathDialog objectIds={['obj-1']} pathObjectId="path-1" onClose={vi.fn()} />);
    expect(screen.getByText('Number of Copies')).toBeDefined();
    expect(screen.getByText('Rotate Copies')).toBeDefined();
    expect(screen.getByText('Scale Copies')).toBeDefined();
    expect(screen.getByText('Final Scale %')).toBeDefined();
  });

  it('submit calls copyAlongPath with dialog options', async () => {
    const spy = vi.spyOn(useProjectStore.getState(), 'copyAlongPath').mockResolvedValue(true);
    const onClose = vi.fn();
    render(<CopyAlongPathDialog objectIds={['obj-1']} pathObjectId="path-1" onClose={onClose} />);

    fireEvent.click(screen.getByTestId('copy-along-path-submit'));

    await waitFor(() => {
      expect(spy).toHaveBeenCalledWith(['obj-1'], 'path-1', {
        count: 6,
        rotateCopies: true,
        scaleCopies: false,
        finalScalePercent: 100,
      });
    });
    await waitFor(() => {
      expect(onClose).toHaveBeenCalled();
    });
    spy.mockRestore();
  });

  it('auto-closes when the active project changes', async () => {
    useProjectStore.setState({
      project: {
        metadata: { project_id: 'p1', project_name: 'Project A', created_at: '', modified_at: '' },
        workspace: { bed_width_mm: 400, bed_height_mm: 400 },
        layers: [],
        objects: [],
      } as never,
    });
    const onClose = vi.fn();
    render(<CopyAlongPathDialog objectIds={['obj-1']} pathObjectId="path-1" onClose={onClose} />);

    act(() => {
      useProjectStore.setState({
        project: {
          metadata: { project_id: 'p2', project_name: 'Project B', created_at: '', modified_at: '' },
          workspace: { bed_width_mm: 400, bed_height_mm: 400 },
          layers: [],
          objects: [],
        } as never,
      });
    });

    await waitFor(() => {
      expect(onClose).toHaveBeenCalled();
    });
  });
});
