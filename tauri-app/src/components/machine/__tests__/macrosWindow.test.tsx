import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, cleanup, fireEvent } from '@testing-library/react';

import { MacrosWindow } from '../MacrosWindow.js';
import { useMacroStore } from '../../../stores/macroStore.js';
import { useNotificationStore } from '../../../stores/notificationStore.js';
import type { MacroDefinition } from '../../../types/macro.js';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const initialState = useMacroStore.getState();
const initialNotificationState = useNotificationStore.getState();

beforeEach(() => {
  useMacroStore.setState({ loadMacros: vi.fn().mockResolvedValue(undefined) });
});

afterEach(() => {
  cleanup();
  useMacroStore.setState(initialState, true);
  useNotificationStore.setState(initialNotificationState, true);
});

const sampleMacros: MacroDefinition[] = [
  { id: 'm1', name: 'Home All', description: 'Homes all axes', commands: ['G28'] },
  { id: 'm2', name: 'Zero Work', description: 'Zeros the work coordinates', commands: ['G92 X0 Y0'] },
];

describe('MacrosWindow', () => {
  it('selects a toolbar icon without changing the macro commands', async () => {
    const saveMacro = vi.fn().mockResolvedValue(true);
    useMacroStore.setState({ macros: [{ ...sampleMacros[0], show_in_toolbar: true }], saveMacro });
    render(<MacrosWindow />);
    fireEvent.click(screen.getByRole('button', { name: 'Edit' }));
    fireEvent.click(screen.getByRole('button', { name: 'Home' }));
    fireEvent.click(screen.getByText('Save'));
    await screen.findByRole('button', { name: 'Edit' });
    expect(saveMacro).toHaveBeenCalledWith(expect.objectContaining({ toolbar_icon: 'Home', commands: ['G28'] }));
  });

  it('renders macro list with names', () => {
    useMacroStore.setState({ macros: sampleMacros });
    render(<MacrosWindow />);
    expect(screen.getByText('Home All')).toBeDefined();
    expect(screen.getByText('Zero Work')).toBeDefined();
  });

  it('play button calls runMacro with correct id', () => {
    const runMacro = vi.fn();
    useMacroStore.setState({ macros: sampleMacros, runMacro });
    render(<MacrosWindow />);
    fireEvent.click(screen.getAllByRole('button', { name: 'Run' })[0]);
    expect(runMacro).toHaveBeenCalledWith('m1');
  });

  it('add button creates new macro', () => {
    const saveMacro = vi.fn();
    useMacroStore.setState({ saveMacro });
    render(<MacrosWindow />);
    fireEvent.click(screen.getByText('+ Add Macro'));
    expect(saveMacro).toHaveBeenCalledOnce();
  });

  it('delete button calls deleteMacro', () => {
    const deleteMacro = vi.fn();
    useMacroStore.setState({ macros: sampleMacros, deleteMacro });
    render(<MacrosWindow />);
    fireEvent.click(screen.getAllByRole('button', { name: 'Delete' })[0]);
    expect(deleteMacro).toHaveBeenCalledWith('m1');
  });

  it('blocks saving a conflicting hotkey and keeps the editor open', () => {
    const saveMacro = vi.fn();
    const push = vi.fn();
    useNotificationStore.setState({ push });
    useMacroStore.setState({ macros: sampleMacros, saveMacro });

    render(<MacrosWindow />);

    fireEvent.click(screen.getAllByRole('button', { name: 'Edit' })[0]);
    fireEvent.change(screen.getByTestId('hotkey-input'), { target: { value: 'Ctrl+S' } });
    fireEvent.click(screen.getByText('Save'));

    expect(saveMacro).not.toHaveBeenCalled();
    expect(push).toHaveBeenCalledWith('Conflicts with built-in shortcut "Ctrl+S"', 'error');
    expect(screen.getByTestId('hotkey-input')).toBeDefined();
  });

  it.each(['Cmd+Z', 'Command+Z', 'Meta+Z'])(
    'blocks saving a macOS-equivalent alias of a built-in shortcut (%s)',
    (hotkey) => {
    const saveMacro = vi.fn();
    const push = vi.fn();
    useNotificationStore.setState({ push });
    useMacroStore.setState({ macros: sampleMacros, saveMacro });

    render(<MacrosWindow />);

    fireEvent.click(screen.getAllByRole('button', { name: 'Edit' })[0]);
    fireEvent.change(screen.getByTestId('hotkey-input'), { target: { value: hotkey } });
    fireEvent.click(screen.getByText('Save'));

    expect(saveMacro).not.toHaveBeenCalled();
    expect(push).toHaveBeenCalledWith('Conflicts with built-in shortcut "Ctrl+Z"', 'error');
    expect(screen.getByTestId('hotkey-input')).toBeDefined();
    },
  );

  it('blocks saving a semantic duplicate of another macro hotkey', () => {
    const saveMacro = vi.fn();
    const push = vi.fn();
    useNotificationStore.setState({ push });
    useMacroStore.setState({
      macros: [
        { ...sampleMacros[0], hotkey: 'Ctrl+1' },
        sampleMacros[1],
      ],
      saveMacro,
    });

    render(<MacrosWindow />);

    fireEvent.click(screen.getAllByRole('button', { name: 'Edit' })[1]);
    fireEvent.change(screen.getByTestId('hotkey-input'), { target: { value: 'Cmd+1' } });
    fireEvent.click(screen.getByText('Save'));

    expect(saveMacro).not.toHaveBeenCalled();
    expect(push).toHaveBeenCalledWith('Conflicts with macro "Home All"', 'error');
    expect(screen.getByTestId('hotkey-input')).toBeDefined();
  });

  it('keeps the editor open when saving fails', async () => {
    const saveMacro = vi.fn().mockResolvedValue(false);
    const loadMacros = vi.fn().mockResolvedValue(undefined);
    useMacroStore.setState({ macros: sampleMacros, saveMacro, loadMacros });

    render(<MacrosWindow />);

    fireEvent.click(screen.getAllByRole('button', { name: 'Edit' })[0]);
    fireEvent.change(screen.getByDisplayValue('Home All'), { target: { value: 'Home All Updated' } });
    fireEvent.click(screen.getByText('Save'));

    expect(saveMacro).toHaveBeenCalledOnce();
    expect(await screen.findByDisplayValue('Home All Updated')).toBeDefined();
    expect(screen.getByText('Cancel')).toBeDefined();
  });

  it('guards switching macros when the current edit is dirty', () => {
    useMacroStore.setState({ macros: sampleMacros });

    render(<MacrosWindow />);

    fireEvent.click(screen.getAllByRole('button', { name: 'Edit' })[0]);
    fireEvent.change(screen.getByDisplayValue('Home All'), { target: { value: 'Dirty Macro' } });
    fireEvent.click(screen.getAllByRole('button', { name: 'Edit' })[0]);

    expect(screen.getByText('Discard unsaved macro changes?')).toBeDefined();
    expect(screen.getByDisplayValue('Dirty Macro')).toBeDefined();

    // Same as the other discard prompts: Keep Editing is quiet, Discard the neutral secondary tone.
    expect(screen.getByRole('button', { name: 'Keep Editing' }).className).toContain('bg-transparent');
    expect(screen.getByRole('button', { name: 'Discard' }).className).toContain('bg-bb-surface-2');

    fireEvent.click(screen.getByRole('button', { name: 'Keep Editing' }));
    expect(screen.queryByText('Discard unsaved macro changes?')).toBeNull();
    expect(screen.getByDisplayValue('Dirty Macro')).toBeDefined();
  });

  it('shows an empty state whose Add Macro button creates a macro', () => {
    const saveMacro = vi.fn();
    useMacroStore.setState({ macros: [], saveMacro });
    render(<MacrosWindow />);

    expect(screen.getByText('No macros yet')).toBeDefined();
    expect(screen.getByText('Save G-code you send often and run it with one click.')).toBeDefined();
    const add = screen.getAllByRole('button', { name: '+ Add Macro' });
    expect(add).toHaveLength(1);
    fireEvent.click(add[0]);
    expect(saveMacro).toHaveBeenCalledOnce();
  });

  it('hides the empty state once there are macros', () => {
    useMacroStore.setState({ macros: sampleMacros });
    render(<MacrosWindow />);
    expect(screen.queryByText('No macros yet')).toBeNull();
    expect(screen.getAllByRole('button', { name: '+ Add Macro' })).toHaveLength(1);
  });

  it('row buttons named Run, Edit and Delete act on their own macro', () => {
    const runMacro = vi.fn();
    const deleteMacro = vi.fn();
    useMacroStore.setState({
      macros: [{ ...sampleMacros[0], hotkey: 'Ctrl+1' }, sampleMacros[1]],
      runMacro,
      deleteMacro,
    });
    render(<MacrosWindow />);

    expect(screen.getByText('Ctrl+1')).toBeDefined();
    expect(screen.getByText('Homes all axes')).toBeDefined();

    fireEvent.click(screen.getAllByRole('button', { name: 'Run' })[1]);
    expect(runMacro).toHaveBeenCalledWith('m2');
    fireEvent.click(screen.getAllByRole('button', { name: 'Delete' })[1]);
    expect(deleteMacro).toHaveBeenCalledWith('m2');
    fireEvent.click(screen.getAllByRole('button', { name: 'Edit' })[1]);
    expect(screen.getByDisplayValue('Zero Work')).toBeDefined();
    expect(screen.getByRole('textbox', { name: 'Name' })).toBeDefined();
    expect(screen.getByTestId('toolbar-checkbox')).toBeDefined();
  });
});
