import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { LaserPanel } from '../LaserPanel';
import { RuidaControllerFilesPanel } from '../RuidaControllerFilesPanel';
import { RuidaSendJobDialog } from '../RuidaSendJobDialog';
import {
  isRuidaDuplicateFileError,
  sanitizeRuidaFilename,
  validateRuidaFilename,
} from '../../../utils/ruidaFilename';
import { machineService } from '../../../services/machineService';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import { usePreviewStore } from '../../../stores/previewStore';
import { useUiStore } from '../../../stores/uiStore';
import { useAppStore } from '../../../stores/appStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import { useJobRecoveryStore } from '../../../stores/jobRecoveryStore';
import { useAutoStartStore } from '../../../stores/autoStartStore';
import {
  makeJobProgress,
  makeMachineProfile,
  makeMachineStatus,
  makeProject,
} from '../../../test-utils/projectFixtures';
import type { DeviceCapabilities } from '../../../types/machine';

vi.mock('../../../hooks/useMachinePolling', () => ({ useMachinePolling: vi.fn() }));

vi.mock('../../../services/machineService', () => ({
  machineService: {
    bslStatusAvailable: vi.fn().mockResolvedValue(false),
    bslWorkLightConfigured: vi.fn().mockResolvedValue(false),
    ruidaListFiles: vi.fn().mockResolvedValue({ files: [], count: 0, directory_id: 'listed', max_files: 99 }),
    ruidaSendJob: vi.fn(),
    ruidaRunFile: vi.fn(),
    ruidaDeleteFiles: vi.fn(),
    pickRuidaRdFilePath: vi.fn(),
    ruidaUploadRdFile: vi.fn(),
    runPreflightCheck: vi.fn().mockResolvedValue({ outcome: 'pass', checks: [] }),
    startJob: vi.fn().mockResolvedValue(undefined),
    pauseJob: vi.fn().mockResolvedValue(undefined),
    resumeJob: vi.fn().mockResolvedValue(undefined),
    cancelJob: vi.fn().mockResolvedValue(undefined),
    finishFraming: vi.fn().mockResolvedValue(undefined),
    emergencyStop: vi.fn().mockResolvedValue(undefined),
    frameJob: vi.fn().mockResolvedValue(undefined),
    setActiveProfile: vi.fn().mockResolvedValue(undefined),
    setWorkOrigin: vi.fn().mockResolvedValue([0, 0]),
  },
}));

const initialMachineState = useMachineStore.getState();
const initialProjectState = useProjectStore.getState();
const initialPreviewState = usePreviewStore.getState();
const initialUiState = useUiStore.getState();
const initialAppState = useAppStore.getState();
const initialNotificationState = useNotificationStore.getState();
const initialRecoveryState = useJobRecoveryStore.getState();
const initialAutoStartState = useAutoStartStore.getState();

const RUIDA_CAPABILITIES: DeviceCapabilities = {
  can_home: true,
  can_jog: true,
  can_jog_continuous: false,
  can_unlock: false,
  can_pause_resume: true,
  can_set_origin: false,
  can_frame: true,
  can_run_job: true,
  reports_absolute_position: false,
  can_manual_fire: false,
  can_adjust_overrides: false,
  can_send_to_controller: true,
  has_controller_storage: true,
  supports_rotary: false,
  supports_cylinder: false,
  supports_camera_alignment: false,
};

const GRBL_CAPABILITIES: DeviceCapabilities = {
  can_home: true,
  can_jog: true,
  can_jog_continuous: true,
  can_unlock: true,
  can_pause_resume: true,
  can_set_origin: true,
  can_frame: true,
  can_run_job: true,
  reports_absolute_position: true,
  can_manual_fire: true,
  can_adjust_overrides: true,
  can_send_to_controller: false,
  has_controller_storage: false,
  supports_rotary: true,
  supports_cylinder: false,
  supports_camera_alignment: false,
};

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(machineService.ruidaListFiles).mockResolvedValue({
    files: [
      { index: 1, name: 'SIGN1' },
      { index: 2, name: 'LOGO_2' },
    ],
    count: 2,
    directory_id: 'listed', max_files: 99,
  });
});

afterEach(() => {
  cleanup();
  useMachineStore.setState(initialMachineState, true);
  useProjectStore.setState(initialProjectState, true);
  usePreviewStore.setState(initialPreviewState, true);
  useUiStore.setState(initialUiState, true);
  useAppStore.setState(initialAppState, true);
  useNotificationStore.setState(initialNotificationState, true);
  useJobRecoveryStore.setState(initialRecoveryState, true);
  useAutoStartStore.setState(initialAutoStartState, true);
});

describe('ruidaFilename helpers', () => {
  it('sanitizes project names and paths to 1-8 uppercase ASCII characters', () => {
    expect(sanitizeRuidaFilename('My Cool Sign.bbproj')).toBe('MY_COOL_');
    expect(sanitizeRuidaFilename('/tmp/exports/badge-01.rd')).toBe('BADGE-01');
    expect(sanitizeRuidaFilename('!!!')).toBe('JOB');
  });

  it('validates 1-8 ASCII alphanumeric/underscore/hyphen names', () => {
    expect(validateRuidaFilename(' sign_1 ')).toEqual({ valid: true, normalized: 'SIGN_1' });
    expect(validateRuidaFilename('a')).toEqual({ valid: true, normalized: 'A' });
    expect(validateRuidaFilename('')).toEqual({ valid: false, normalized: '' });
    expect(validateRuidaFilename('TOOLONG99')).toEqual({ valid: false, normalized: 'TOOLONG99' });
    expect(validateRuidaFilename('BAD NAME')).toEqual({ valid: false, normalized: 'BAD NAME' });
  });

  it('detects duplicate controller file backend errors', () => {
    expect(isRuidaDuplicateFileError('[ruida_duplicate_file] already exists')).toBe(true);
    expect(isRuidaDuplicateFileError('Ruida controller already contains a file named SIGN1')).toBe(
      true,
    );
    expect(isRuidaDuplicateFileError('Timeout')).toBe(false);
  });
});

describe('RuidaSendJobDialog', () => {
  it('prompts for filename, surfaces duplicate warning, and allows explicit overwrite', async () => {
    const onClose = vi.fn();
    const onSent = vi.fn();
    vi.mocked(machineService.ruidaSendJob)
      .mockRejectedValueOnce(new Error('[ruida_duplicate_file] Controller already contains SIGN1'))
      .mockResolvedValueOnce({
        file: { index: 1, name: 'SIGN1' },
        clear_byte_len: 256,
        layers: 1,
      });

    render(
      <RuidaSendJobDialog
        defaultProjectName="sign1"
        onClose={onClose}
        onSent={onSent}
      />,
    );

    const input = screen.getByTestId('ruida-send-filename-input') as HTMLInputElement;
    expect(input.value).toBe('SIGN1');

    // First send without overwrite hits duplicate fail-closed warning.
    fireEvent.click(screen.getByTestId('ruida-send-confirm-button'));
    expect(screen.getByRole('button', { name: 'Close' })).toBeDisabled();
    await screen.findByTestId('ruida-send-duplicate-warning');
    expect(machineService.ruidaSendJob).toHaveBeenCalledWith('SIGN1', false, undefined);
    expect(onClose).not.toHaveBeenCalled();

    // Enable explicit overwrite and resend.
    fireEvent.click(screen.getByTestId('ruida-send-overwrite-toggle'));
    fireEvent.click(screen.getByTestId('ruida-send-confirm-button'));
    await waitFor(() => expect(onSent).toHaveBeenCalledTimes(1));
    expect(machineService.ruidaSendJob).toHaveBeenLastCalledWith('SIGN1', true, undefined);
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});

describe('RuidaControllerFilesPanel', () => {
  it('ignores a late older listing and invalidates confirmation on disconnect', async () => {
    let finish!: () => void;
    vi.mocked(machineService.ruidaListFiles).mockImplementationOnce(
      () => new Promise((resolve) => {
        finish = () => resolve({
          files: [{ index: 1, name: 'OLD' }],
          count: 1,
          directory_id: 'old',
          max_files: 99,
        });
      }),
    );
    const onJobStarted = vi.fn();
    const { rerender } = render(<RuidaControllerFilesPanel onJobStarted={onJobStarted} />);
    rerender(<RuidaControllerFilesPanel refreshSignal={1} onJobStarted={onJobStarted} />);
    fireEvent.click(await screen.findByLabelText('SIGN1'));
    fireEvent.click(screen.getByTestId('ruida-files-run'));
    await act(async () => finish());
    expect(screen.queryByLabelText('OLD')).not.toBeInTheDocument();
    expect(screen.getByTestId('ruida-files-confirmation')).toHaveTextContent('SIGN1');
    rerender(<RuidaControllerFilesPanel disabled onJobStarted={onJobStarted} />);
    expect(screen.queryByTestId('ruida-files-confirmation')).not.toBeInTheDocument();
  });

  it('renders N/99 storage bar, amber warning at >= 80 files, Run confirm, bottom-up Delete, Clear All, and .rd Upload', async () => {
    const eightyFiles = Array.from({ length: 80 }, (_, idx) => ({
      index: idx + 1,
      name: `FILE_${idx + 1}`,
    }));
    vi.mocked(machineService.ruidaListFiles).mockResolvedValueOnce({
      files: eightyFiles,
      count: 80,
      directory_id: 'listed', max_files: 99,
    });
    const onJobStarted = vi.fn();
    render(<RuidaControllerFilesPanel onJobStarted={onJobStarted} />);

    await screen.findByTestId('ruida-storage-warning');
    expect(screen.getByTestId('ruida-storage-count')).toHaveTextContent('80 / 99');

    // Select one file and confirm Run Selected.
    vi.mocked(machineService.ruidaRunFile).mockResolvedValueOnce(
      makeJobProgress({ state: 'running', total_lines: 4, acknowledged_lines: 3 }),
    );
    fireEvent.click(screen.getByLabelText('FILE_1'));
    fireEvent.click(screen.getByTestId('ruida-files-run'));
    await screen.findByTestId('ruida-files-confirmation');
    fireEvent.click(screen.getByTestId('ruida-files-confirm-run'));
    await waitFor(() => expect(machineService.ruidaRunFile).toHaveBeenCalledWith(1, 'listed'));
    expect(onJobStarted).toHaveBeenCalledTimes(1);

    // Select a second file and confirm Delete Selected.
    vi.mocked(machineService.ruidaDeleteFiles).mockResolvedValueOnce({
      deleted_indices: [2, 1],
      files: eightyFiles.slice(2).map((f, i) => ({ index: i + 1, name: f.name })),
      count: 78,
      directory_id: 'listed', max_files: 99,
    });
    fireEvent.click(screen.getByLabelText('FILE_2'));
    fireEvent.click(screen.getByTestId('ruida-files-delete-selected'));
    fireEvent.click(screen.getByTestId('ruida-files-confirm-delete'));
    await waitFor(() => expect(machineService.ruidaDeleteFiles).toHaveBeenCalledWith([1, 2], 'listed'));
    // After dropping below 80 files, the amber warning disappears.
    await waitFor(() =>
      expect(screen.queryByTestId('ruida-storage-warning')).not.toBeInTheDocument(),
    );

    // Clear All confirms and deletes all remaining indices.
    vi.mocked(machineService.ruidaDeleteFiles).mockResolvedValueOnce({
      deleted_indices: [],
      files: [],
      count: 0,
      directory_id: 'listed', max_files: 99,
    });
    fireEvent.click(screen.getByTestId('ruida-files-clear-all'));
    fireEvent.click(screen.getByTestId('ruida-files-confirm-delete'));
    await waitFor(() => expect(machineService.ruidaDeleteFiles).toHaveBeenCalledTimes(2));

    // Upload .rd flow picks file, normalizes default name, uploads, and refreshes.
    vi.mocked(machineService.pickRuidaRdFilePath).mockResolvedValueOnce('/tmp/coaster.rd');
    vi.mocked(machineService.ruidaUploadRdFile).mockResolvedValueOnce({
      file: { index: 1, name: 'COASTER' },
      clear_byte_len: 128,
    });
    vi.mocked(machineService.ruidaListFiles).mockResolvedValueOnce({
      files: [{ index: 1, name: 'COASTER' }],
      count: 1,
      directory_id: 'listed', max_files: 99,
    });
    fireEvent.click(screen.getByTestId('ruida-files-upload-rd'));
    await screen.findByTestId('ruida-upload-rd-form');
    expect((screen.getByTestId('ruida-upload-rd-name-input') as HTMLInputElement).value).toBe(
      'COASTER',
    );
    fireEvent.click(screen.getByTestId('ruida-upload-rd-confirm'));
    await waitFor(() =>
      expect(machineService.ruidaUploadRdFile).toHaveBeenCalledWith(
        '/tmp/coaster.rd',
        'COASTER',
        false,
      ),
    );
  });
});

describe('LaserPanel capability gating for Ruida Send & Controller Files', () => {
  it('mounts Send to Laser and Controller Files strictly when Ruida storage capabilities are enabled', async () => {
    const ruidaProfile = makeMachineProfile({ id: 'ruida-1', firmware_type: 'ruida' });
    useProjectStore.setState({ project: makeProject({ layers: [], objects: [] }) });
    useMachineStore.setState({
      sessionState: 'ready',
      runtimeControllerModel: 'ruida',
      capabilities: RUIDA_CAPABILITIES,
      machineStatus: makeMachineStatus({ run_state: 'idle' }),
      profiles: [ruidaProfile],
      activeProfileId: ruidaProfile.id,
      jobProgress: null,
    });

    const { unmount } = render(<LaserPanel />);
    expect(screen.getByTestId('send-to-laser-button')).toBeInTheDocument();
    expect(screen.getByTestId('ruida-controller-files-panel')).toBeInTheDocument();

    // Clicking Send to Laser opens the Send dialog.
    fireEvent.click(screen.getByTestId('send-to-laser-button'));
    expect(screen.getByTestId('ruida-send-job-dialog')).toBeInTheDocument();
    unmount();

    // On a GRBL machine, neither Send to Laser nor Controller Files is rendered.
    const grblProfile = makeMachineProfile({ id: 'grbl-1', firmware_type: 'grbl' });
    useMachineStore.setState({
      sessionState: 'ready',
      runtimeControllerModel: 'grbl',
      capabilities: GRBL_CAPABILITIES,
      machineStatus: makeMachineStatus({ run_state: 'idle' }),
      profiles: [grblProfile],
      activeProfileId: grblProfile.id,
      jobProgress: null,
    });
    render(<LaserPanel />);
    expect(screen.queryByTestId('send-to-laser-button')).not.toBeInTheDocument();
    expect(screen.queryByTestId('ruida-controller-files-panel')).not.toBeInTheDocument();
  });
});
