import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { useProjectStore } from '../../../stores/projectStore';
import { makeLayer, makeProject, makeProjectObject } from '../../../test-utils/projectFixtures';
import { dialogSnapshot, controlDialog } from '../../../commands/dialogControl';
import { BarcodeDialog } from '../BarcodeDialog';

const mockInvoke = vi.fn().mockResolvedValue(null);
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const initialProjectState = useProjectStore.getState();

afterEach(() => {
  cleanup();
  useProjectStore.setState(initialProjectState, true);
  mockInvoke.mockClear();
});

describe('BarcodeDialog', () => {
  it('switches QR formats without publishing the Wi-Fi password in workspace state', async () => {
    render(<BarcodeDialog layerId="layer-1" onClose={vi.fn()} />);
    const id = dialogSnapshot()!.id!;
    const set = (field: string, value: string) => controlDialog({ kind: 'dialog', id, command: 'change', field, value });
    await expect(set('qrPayloadMode', 'bad')).rejects.toThrow();
    await act(() => set('qrPayloadMode', 'wifi'));
    await act(() => set('wifiSsid', 'Test network'));
    await act(() => set('wifiPassword', 'private-value'));
    expect(JSON.stringify(dialogSnapshot())).not.toContain('private-value');
    expect(dialogSnapshot()?.commands).toContain('apply');
  });

  it('renders type dropdown and data input', () => {
    render(<BarcodeDialog layerId="layer-1" onClose={vi.fn()} />);
    expect(screen.getByText('Type')).toBeDefined();
    expect(screen.getByText('Data')).toBeDefined();
    expect(screen.getByText('Width (mm)')).toBeDefined();
    expect(screen.getByText('Height (mm)')).toBeDefined();
  });

  it('submit calls addObject with barcode data', async () => {
    const spy = vi.spyOn(useProjectStore.getState(), 'addObject').mockResolvedValue(makeProjectObject({ id: 'barcode-1', data: { type: 'barcode', barcode_type: 'qr_code', data: '', width: 10, height: 10 } }));
    const onClose = vi.fn();
    render(<BarcodeDialog layerId="layer-1" onClose={onClose} />);

    const dataInput = screen.getByText('Data').closest('label')?.querySelector('input');
    expect(dataInput).toBeTruthy();
    fireEvent.change(dataInput!, { target: { value: 'hello123' } });
    fireEvent.click(screen.getByTestId('barcode-submit'));

    await waitFor(() => {
      expect(spy).toHaveBeenCalledWith(
        'Barcode (QR Code)',
        'layer-1',
        expect.objectContaining({ type: 'barcode', barcode_type: 'qr_code', data: 'hello123' }),
        expect.any(Object),
      );
    });
    await waitFor(() => expect(onClose).toHaveBeenCalled());
  });

  it('makes a barcode whose number steps after each completed job and switches Count parts on', async () => {
    const add = vi.spyOn(useProjectStore.getState(), 'addObject').mockResolvedValue(makeProjectObject({ id: 'barcode-1', data: { type: 'barcode', barcode_type: 'qr_code', data: '', width: 10, height: 10 } }));
    const setProductionRun = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject({ layers: [makeLayer({ id: 'layer-1' })], objects: [] }), setProductionRun });
    const onClose = vi.fn();
    render(<BarcodeDialog layerId="layer-1" onClose={onClose} />);

    const dataInput = screen.getByText('Data').closest('label')!.querySelector('input')!;
    fireEvent.change(dataInput, { target: { value: 'SN-' } });
    expect(screen.queryByTestId('barcode-next-number')).toBeNull();
    fireEvent.click(screen.getByTestId('barcode-serial'));
    // The number's place is added to the data for the user.
    expect(dataInput.value).toBe('SN-{Serial}');
    fireEvent.change(screen.getByTestId('barcode-next-number'), { target: { value: '100' } });
    fireEvent.click(screen.getByTestId('stop-at-last'));
    fireEvent.change(screen.getByTestId('last-number'), { target: { value: '150' } });

    // Without the number's place there is nothing to step.
    fireEvent.change(dataInput, { target: { value: 'SN-' } });
    expect((screen.getByTestId('barcode-submit') as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(dataInput, { target: { value: 'SN-{Serial}' } });
    fireEvent.click(screen.getByTestId('barcode-submit'));

    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(add).toHaveBeenCalledWith(
      'Barcode (QR Code)',
      'layer-1',
      expect.objectContaining({
        type: 'barcode',
        variable_text: expect.objectContaining({
          template: 'SN-{Serial}',
          mode: 'serial_number',
          source: expect.objectContaining({ current: 100, start: 100, end: 100, autoAdvance: true, last: 150 }),
        }),
      }),
      expect.any(Object),
    );
    expect(setProductionRun).toHaveBeenCalledWith(true, 0);
  });

  it('leaves a plain barcode without a serial setup and Count parts alone', async () => {
    const add = vi.spyOn(useProjectStore.getState(), 'addObject').mockResolvedValue(makeProjectObject({ id: 'barcode-1', data: { type: 'barcode', barcode_type: 'qr_code', data: '', width: 10, height: 10 } }));
    const setProductionRun = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ setProductionRun });
    const onClose = vi.fn();
    render(<BarcodeDialog layerId="layer-1" onClose={onClose} />);
    fireEvent.change(screen.getByText('Data').closest('label')!.querySelector('input')!, { target: { value: 'plain' } });
    fireEvent.click(screen.getByTestId('barcode-submit'));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(add.mock.calls[0][2]).not.toHaveProperty('variable_text');
    expect(setProductionRun).not.toHaveBeenCalled();
  });

  it('changes the number of the selected serial barcode instead of making a new one', async () => {
    const serial = {
      template: 'SN-{Serial}', mode: 'serial_number' as const, offset: 0,
      source: { csvPath: null, csvData: [], fieldDefaults: { _serial_padding: '3' }, current: 8, start: 8, end: 8, advanceBy: 1, autoAdvance: true, totalCopies: 1 },
    };
    const barcode = makeProjectObject({ id: 'code', data: { type: 'barcode', barcode_type: 'code128', data: 'SN-008', width: 40, height: 15, variable_text: serial } });
    const update = vi.fn().mockResolvedValue(true);
    const add = vi.fn();
    useProjectStore.setState({
      project: makeProject({ layers: [makeLayer({ id: 'layer-1' })], objects: [barcode] }),
      selectedObjectIds: ['code'],
      updateObjectData: update,
      addObject: add,
    });
    const onClose = vi.fn();
    render(<BarcodeDialog layerId="layer-1" onClose={onClose} />);

    expect((screen.getByTestId('barcode-next-number') as HTMLInputElement).value).toBe('8');
    // An existing barcode is resized on the canvas, not here.
    expect(screen.queryByText('Width (mm)')).toBeNull();
    fireEvent.change(screen.getByTestId('barcode-next-number'), { target: { value: '5' } });
    fireEvent.click(screen.getByRole('button', { name: 'Apply' }));

    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(add).not.toHaveBeenCalled();
    expect(update).toHaveBeenCalledWith('code', expect.objectContaining({
      type: 'barcode',
      barcode_type: 'code128',
      width: 40,
      variable_text: expect.objectContaining({
        template: 'SN-{Serial}',
        source: expect.objectContaining({ current: 5, fieldDefaults: { _serial_padding: '3' } }),
      }),
    }));
  });

  it('stays open when barcode creation fails', async () => {
    const spy = vi.spyOn(useProjectStore.getState(), 'addObject').mockResolvedValue(null);
    const onClose = vi.fn();
    render(<BarcodeDialog layerId="layer-1" onClose={onClose} />);

    const dataInput = screen.getByText('Data').closest('label')?.querySelector('input');
    fireEvent.change(dataInput!, { target: { value: 'hello123' } });
    fireEvent.click(screen.getByTestId('barcode-submit'));

    await waitFor(() => expect(spy).toHaveBeenCalled());
    expect(onClose).not.toHaveBeenCalled();
  });

  it('refuses to create after the active project changes', async () => {
    useProjectStore.setState({
      project: makeProject({
        metadata: { format_version: '1', app_version: '0.1.0', project_id: 'p1', project_name: 'Project A', created_at: '', modified_at: '' },
        workspace: { bed_width_mm: 400, bed_height_mm: 400, origin: 'top_left' },
        layers: [makeLayer({ id: 'layer-1', name: 'Layer 1' })],
        objects: [],
        notes: '',
      }),
    });
    const spy = vi.spyOn(useProjectStore.getState(), 'addObject').mockResolvedValue(makeProjectObject({ id: 'barcode-1', data: { type: 'barcode', barcode_type: 'qr_code', data: '', width: 10, height: 10 } }));
    const onClose = vi.fn();
    render(<BarcodeDialog layerId="layer-1" onClose={onClose} />);

    const dataInput = screen.getByText('Data').closest('label')?.querySelector('input');
    fireEvent.change(dataInput!, { target: { value: 'hello123' } });
    act(() => useProjectStore.setState({
      project: makeProject({
        metadata: { format_version: '1', app_version: '0.1.0', project_id: 'p2', project_name: 'Project B', created_at: '', modified_at: '' },
        workspace: { bed_width_mm: 400, bed_height_mm: 400, origin: 'top_left' },
        layers: [makeLayer({ id: 'layer-2', name: 'Layer 2' })],
        objects: [],
        notes: '',
      }),
    }));
    fireEvent.click(screen.getByTestId('barcode-submit'));

    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(spy).not.toHaveBeenCalled();
  });
});
