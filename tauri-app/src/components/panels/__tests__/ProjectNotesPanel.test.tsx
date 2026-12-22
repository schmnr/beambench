import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { useProjectStore } from '../../../stores/projectStore';
import { makeProject } from '../../../test-utils/projectFixtures';
import { ProjectNotesPanel } from '../ProjectNotesPanel';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));

const initialProjectState = useProjectStore.getState();
const project = (id: string, notes: string) => makeProject({
  metadata: {
    format_version: '1',
    app_version: '0.1.0',
    project_id: id,
    project_name: `Project ${id}`,
    created_at: '',
    modified_at: '',
  },
  notes,
});

afterEach(() => {
  cleanup();
  useProjectStore.setState(initialProjectState, true);
  vi.restoreAllMocks();
});

describe('ProjectNotesPanel', () => {
  it('renders the active project notes and starts with Save disabled', () => {
    useProjectStore.setState({ project: project('p1', 'Existing notes text') });

    render(<ProjectNotesPanel />);

    expect((screen.getByTestId('notes-textarea') as HTMLTextAreaElement).value).toBe('Existing notes text');
    expect((screen.getByTestId('notes-save') as HTMLButtonElement).disabled).toBe(true);
  });

  it('saves an edited note without closing the panel', async () => {
    useProjectStore.setState({ project: project('p1', '') });
    const updateProjectNotes = vi.spyOn(useProjectStore.getState(), 'updateProjectNotes').mockResolvedValue(true);
    render(<ProjectNotesPanel />);

    fireEvent.change(screen.getByTestId('notes-textarea'), { target: { value: 'New project notes' } });
    fireEvent.click(screen.getByTestId('notes-save'));

    await waitFor(() => expect(updateProjectNotes).toHaveBeenCalledWith('New project notes'));
    expect(screen.getByTestId('notes-textarea')).toBeDefined();
  });

  it('supports Ctrl+S while editing notes', async () => {
    useProjectStore.setState({ project: project('p1', '') });
    const updateProjectNotes = vi.spyOn(useProjectStore.getState(), 'updateProjectNotes').mockResolvedValue(true);
    render(<ProjectNotesPanel />);

    const textarea = screen.getByTestId('notes-textarea');
    fireEvent.change(textarea, { target: { value: 'Keyboard save' } });
    fireEvent.keyDown(textarea, { key: 's', ctrlKey: true });

    await waitFor(() => expect(updateProjectNotes).toHaveBeenCalledWith('Keyboard save'));
  });

  it('loads the next project notes instead of carrying over a draft', async () => {
    useProjectStore.setState({ project: project('p1', 'Notes A') });
    render(<ProjectNotesPanel />);
    fireEvent.change(screen.getByTestId('notes-textarea'), { target: { value: 'Draft for A' } });

    act(() => useProjectStore.setState({ project: project('p2', 'Notes B') }));

    await waitFor(() => {
      expect((screen.getByTestId('notes-textarea') as HTMLTextAreaElement).value).toBe('Notes B');
    });
  });

  it('shows the standard empty state without a project', () => {
    useProjectStore.setState({ project: null });
    render(<ProjectNotesPanel />);

    expect(screen.getByText('No project')).toBeDefined();
    expect(screen.queryByTestId('notes-textarea')).toBeNull();
  });
});

describe('ProjectNotesPanel commit timing and look (Task 13)', () => {
  it('typing does not write; leaving the field saves the notes once', async () => {
    useProjectStore.setState({ project: project('p1', '') });
    const updateProjectNotes = vi.spyOn(useProjectStore.getState(), 'updateProjectNotes').mockResolvedValue(true);
    render(<ProjectNotesPanel />);
    const textarea = screen.getByRole('textbox', { name: 'Project Notes' });
    fireEvent.change(textarea, { target: { value: 'Draft' } });
    expect(updateProjectNotes).not.toHaveBeenCalled();
    await act(async () => {
      fireEvent.blur(textarea);
      expect(updateProjectNotes).toHaveBeenCalledTimes(1);
      fireEvent.click(screen.getByTestId('notes-save'));
    });
    expect(updateProjectNotes.mock.calls).toEqual([['Draft']]);
  });

  it('leaving the field without a change writes nothing', () => {
    useProjectStore.setState({ project: project('p1', 'Same') });
    const updateProjectNotes = vi.spyOn(useProjectStore.getState(), 'updateProjectNotes').mockResolvedValue(true);
    const view = render(<ProjectNotesPanel />);
    fireEvent.blur(screen.getByTestId('notes-textarea'));
    view.unmount();
    expect(updateProjectNotes).not.toHaveBeenCalled();
  });

  it('keeps typed notes when the panel is closed or another tab replaces it', () => {
    useProjectStore.setState({ project: project('p1', '') });
    const updateProjectNotes = vi.spyOn(useProjectStore.getState(), 'updateProjectNotes').mockResolvedValue(true);
    const view = render(<ProjectNotesPanel />);
    fireEvent.change(screen.getByTestId('notes-textarea'), { target: { value: 'Not saved yet' } });
    view.unmount();
    expect(updateProjectNotes.mock.calls).toEqual([['Not saved yet']]);
  });

  it('closing the panel after leaving the field does not write the same notes twice', () => {
    useProjectStore.setState({ project: project('p1', '') });
    const updateProjectNotes = vi.spyOn(useProjectStore.getState(), 'updateProjectNotes')
      .mockReturnValue(new Promise(() => {}));
    const view = render(<ProjectNotesPanel />);
    fireEvent.change(screen.getByTestId('notes-textarea'), { target: { value: 'Once' } });
    fireEvent.blur(screen.getByTestId('notes-textarea'));
    view.unmount();
    expect(updateProjectNotes.mock.calls).toEqual([['Once']]);
  });

  it('never writes a draft into a different project', () => {
    useProjectStore.setState({ project: project('p1', '') });
    const updateProjectNotes = vi.spyOn(useProjectStore.getState(), 'updateProjectNotes').mockResolvedValue(true);
    const view = render(<ProjectNotesPanel />);
    fireEvent.change(screen.getByTestId('notes-textarea'), { target: { value: 'For p1' } });
    act(() => {
      useProjectStore.setState({ project: project('p2', 'Notes B') });
      view.unmount();
    });
    expect(updateProjectNotes).not.toHaveBeenCalled();
  });

  it('keys typed in the notes never reach window shortcuts; Save is the primary button', () => {
    useProjectStore.setState({ project: project('p1', '') });
    render(<ProjectNotesPanel />);
    const onWindowKey = vi.fn();
    window.addEventListener('keydown', onWindowKey);
    fireEvent.keyDown(screen.getByTestId('notes-textarea'), { key: 'Delete' });
    window.removeEventListener('keydown', onWindowKey);
    expect(onWindowKey).not.toHaveBeenCalled();
    expect(screen.getByTestId('notes-save').className).toContain('h-bb-control');
    expect(screen.getByTestId('notes-textarea').className).toContain('rounded-bb-control');
  });

  it('no project uses the shared empty state', () => {
    useProjectStore.setState({ project: null });
    render(<ProjectNotesPanel />);
    expect(screen.getByText('No project').tagName).toBe('STRONG');
  });
});
