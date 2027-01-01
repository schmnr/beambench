import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { FeedbackReportDialog } from '../FeedbackReportDialog';
import { controlDialog, dialogSnapshot } from '../../../commands/dialogControl';
import { feedbackService } from '../../../services/feedbackService';
import { appService } from '../../../services/appService';
import type { DiagnosticBundleV1 } from '../../../types/feedback';

vi.mock('../../../services/feedbackService', () => ({
  feedbackService: {
    previewReport: vi.fn(),
    saveReport: vi.fn(),
    submitReport: vi.fn(),
    revealReport: vi.fn(),
    getConnectionDiagnostics: vi.fn(),
  },
}));

vi.mock('../../../services/appService', () => ({
  appService: {
    openExternalUrl: vi.fn(),
  },
}));

const sampleBundle: DiagnosticBundleV1 = {
  schema_version: 1,
  kind: 'bug',
  created_at: '2026-05-15T12:00:00Z',
  client: {
    app_version: '0.1.0',
    tauri_version: '2.x',
    rust_version: '1.x',
    build_target: 'aarch64-apple-darwin',
    git_sha: 'abc123',
  },
  system: {
    os: 'macOS',
    os_version: '14.6.0',
    arch: 'aarch64',
    locale: 'en-US',
  },
  machine: {
    connected: false,
    model: null,
    firmware_version: null,
    baud_rate: null,
    port_name: null,
    port_vendor_id: null,
    port_product_id: null,
    session_state: 'disconnected',
    handshake_message: null,
  },
  ports_detected: [],
  connection_events: [],
  recent_serial: {
    tx_hex: '',
    tx_ascii: '',
    rx_hex: '',
    rx_ascii: '',
  },
  recent_logs: [],
  recent_panics: [],
  project_metadata: {
    object_count: 1,
    size_bytes: 1024,
    has_raster: false,
    has_vector: true,
    has_text: false,
    project_path: '<userhome>/Documents/test.lzrproj',
  },
  known_issues: [],
  project_file_attached: false,
  source_context: null,
};

beforeEach(() => {
  vi.mocked(appService.openExternalUrl).mockResolvedValue(undefined);
  vi.mocked(feedbackService.previewReport).mockResolvedValue(sampleBundle);
  vi.mocked(feedbackService.saveReport).mockResolvedValue({
    path: '/tmp/beambench-report-bug.json',
    size_bytes: 2048,
  });
  vi.mocked(feedbackService.submitReport).mockResolvedValue({ report_id: 'r-abc12345' });
  Object.defineProperty(navigator, 'clipboard', {
    configurable: true,
    value: { writeText: vi.fn().mockResolvedValue(undefined) },
  });
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe('FeedbackReportDialog', () => {
  it('accepts operator observations through the CLI without exposing notes or sending the report', async () => {
    render(<FeedbackReportDialog kind="connectivity" presentation="machine_test" onClose={vi.fn()} />);
    const id = dialogSnapshot()!.id!;
    const change = (field: string, value: string) => controlDialog({ kind: 'dialog', id, command: 'change', field, value });
    await expect(change('hardware_stop.status', 'unknown')).rejects.toThrow();
    await act(async () => {
      await change('hardware_stop.status', 'na');
      await change('hardware_stop.note', 'Private setup note');
      await change('replyToEmail', 'private@example.com');
    });
    expect(dialogSnapshot()?.fields).toMatchObject({ 'hardware_stop.status': 'na', 'hardware_stop.note': '', replyToEmail: '' });
    expect(JSON.stringify(dialogSnapshot())).not.toMatch(/Private setup note|private@example/);
    await act(async () => { await controlDialog({ kind: 'dialog', id, command: 'review' }); });
    expect(feedbackService.previewReport).toHaveBeenCalledWith(expect.objectContaining({
      notes: expect.stringContaining('Private setup note'),
    }));
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
    expect(dialogSnapshot()?.fields).toMatchObject({ previewReady: true });
    vi.mocked(feedbackService.previewReport).mockRejectedValueOnce('Preview failed');
    await act(async () => { await controlDialog({ kind: 'dialog', id, command: 'review' }); });
    expect(dialogSnapshot()?.fields).toMatchObject({ previewReady: false, previewOpen: false });
  });

  it('keeps keyboard focus in the report instead of the underlying machine settings', async () => {
    await act(async () => {
      render(<><button>Underlying profile settings</button><FeedbackReportDialog
        kind="connectivity" presentation="machine_request" onClose={vi.fn()}
      /></>);
    });
    expect(document.activeElement).toBe(screen.getByLabelText('Manufacturer and exact model'));
    const close = screen.getByRole('button', { name: 'Close' });
    const send = screen.getByRole('button', { name: 'Send to Beam Bench' });
    // Close shows its tooltip on focus (a state update), so focus it inside act.
    act(() => close.focus());
    fireEvent.keyDown(close, { key: 'Tab', shiftKey: true });
    expect(document.activeElement).toBe(send);
    fireEvent.keyDown(send, { key: 'Tab' });
    expect(document.activeElement).toBe(close);
  });

  it.each([
    ['machine_request', 'machine_preset_request', 'Machine details and useful links'],
    ['machine_test', 'machine_test_report', 'Test results and setup'],
  ] as const)('supports account-free %s reports with required model and notes', async (presentation, feature, notesLabel) => {
    render(<FeedbackReportDialog
      kind="connectivity"
      presentation={presentation}
      sourceContext={{ source: 'machine_preset_panel', feature }}
      onClose={vi.fn()}
    />);
    expect(screen.queryByRole('checkbox')).toBeNull();
    expect(screen.getByText(/No account needed/)).toBeDefined();
    fireEvent.click(screen.getByRole('button', { name: 'What gets sent' }));
    await waitFor(() => expect(screen.getByText(/"schema_version": 1/)).toBeDefined());
    const send = screen.getByRole('button', { name: 'Send to Beam Bench' });
    fireEvent.click(send);
    expect(screen.getByRole('alert').textContent).toContain('Enter the manufacturer and exact model.');
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
    fireEvent.change(screen.getByLabelText('Manufacturer and exact model'), { target: { value: 'Sculpfun S9' } });
    fireEvent.click(send);
    expect(screen.getByRole('alert').textContent).toContain('Add machine details or test results.');
    fireEvent.change(screen.getByLabelText(notesLabel), { target: { value: 'Stock controller; connection passed, motion not tested.' } });
    fireEvent.click(send);
    await waitFor(() => expect(screen.getByText('r-abc12345')).toBeDefined());
    expect(feedbackService.submitReport).toHaveBeenCalledWith(expect.objectContaining({
      kind: 'connectivity', title: 'Sculpfun S9',
      notes: 'Stock controller; connection passed, motion not tested.',
      include_project_file: false, reply_to_email: null,
      source_context: { source: 'machine_preset_panel', feature },
    }));
  });

  it('preserves a machine report after send failure and allows saving it to a file', async () => {
    vi.mocked(feedbackService.submitReport).mockRejectedValueOnce(new Error('Network unavailable'));
    render(<FeedbackReportDialog kind="connectivity" presentation="machine_test"
      title="Sculpfun S9" notes="Vector job passed; raster not tested."
      sourceContext={{ source: 'machine_preset_panel', feature: 'machine_test_report' }} onClose={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: 'Send to Beam Bench' }));
    await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('Network unavailable'));
    expect((screen.getByLabelText('Test results and setup') as HTMLTextAreaElement).value).toBe('Vector job passed; raster not tested.');
    fireEvent.click(screen.getByRole('button', { name: 'Save Report to File' }));
    await waitFor(() => expect(feedbackService.saveReport).toHaveBeenCalledWith(expect.objectContaining({
      title: 'Sculpfun S9', notes: 'Vector job passed; raster not tested.', include_project_file: false,
    })));
  });

  it('shows a validation message instead of silently ignoring submit without a description', async () => {
    render(<FeedbackReportDialog kind="bug" onClose={vi.fn()} />);

    const submit = screen.getByRole('button', { name: 'Submit' });
    expect((submit as HTMLButtonElement).disabled).toBe(false);

    fireEvent.click(submit);

    expect(await screen.findByText('Description is required before submitting a bug report.')).toBeDefined();
    expect(feedbackService.submitReport).not.toHaveBeenCalled();

    fireEvent.change(screen.getByLabelText('Description'), {
      target: { value: 'The laser will not connect.' },
    });

    fireEvent.click(submit);

    await waitFor(() => expect(feedbackService.submitReport).toHaveBeenCalled());
  });

  it('requires the controller model and symptom for connection diagnostics', async () => {
    render(<FeedbackReportDialog kind="connectivity" onClose={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: 'Send to Beam Bench' }));

    expect(await screen.findByText('Enter the machine or controller model and briefly describe what happened.')).toBeDefined();
    expect(feedbackService.submitReport).not.toHaveBeenCalled();

    fireEvent.change(screen.getByLabelText('Machine/controller model and what happened'), {
      target: { value: 'Ortur LM2, CH340 port opens but the controller does not respond.' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Send to Beam Bench' }));

    await waitFor(() => expect(feedbackService.submitReport).toHaveBeenCalledWith(
      expect.objectContaining({
        kind: 'connectivity',
        notes: 'Ortur LM2, CH340 port opens but the controller does not respond.',
      }),
    ));
  });

  it('submits through the feedback service and shows the returned report ID', async () => {
    render(<FeedbackReportDialog kind="bug" title="Connection failure" description="GRBL never responds." onClose={vi.fn()} />);

    fireEvent.change(screen.getByLabelText('Reply-to email'), {
      target: { value: 'founder@example.com' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Submit' }));

    await waitFor(() => {
      expect(feedbackService.submitReport).toHaveBeenCalledWith(expect.objectContaining({
        kind: 'bug',
        title: 'Connection failure',
        description: 'GRBL never responds.',
        reply_to_email: 'founder@example.com',
        include_project_file: false,
      }));
    });
    expect(await screen.findByText('Report Submitted')).toBeDefined();
    expect(screen.getByText('r-abc12345')).toBeDefined();

    fireEvent.click(screen.getByRole('button', { name: 'Copy' }));
    expect(navigator.clipboard.writeText).toHaveBeenCalledWith('r-abc12345');
  });

  it('shows visible progress immediately after submit is clicked', async () => {
    let resolveSubmit: ((value: { report_id: string }) => void) | undefined;
    vi.mocked(feedbackService.submitReport).mockReturnValueOnce(new Promise((resolve) => {
      resolveSubmit = resolve;
    }));
    render(<FeedbackReportDialog kind="bug" title="Slow submit" description="Network is slow." onClose={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: 'Submit' }));

    expect((await screen.findByRole('status')).textContent).toContain('Submitting report to Beam Bench...');
    expect((screen.getByRole('button', { name: 'Submitting...' }) as HTMLButtonElement).disabled).toBe(true);

    resolveSubmit?.({ report_id: 'r-slow123' });
    expect(await screen.findByText('r-slow123')).toBeDefined();
  });

  it('preserves the form and save fallback when submit fails', async () => {
    vi.mocked(feedbackService.submitReport).mockRejectedValueOnce(new Error('Too many reports recently. Save the report to a file and try again later.'));
    render(<FeedbackReportDialog kind="bug" title="Port blocked" description="It fails after connect." onClose={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: 'Submit' }));

    expect(await screen.findByText('Operation failed: Error: Too many reports recently. Save the report to a file and try again later.')).toBeDefined();
    expect(screen.getByDisplayValue('Port blocked')).toBeDefined();
    expect(screen.getByDisplayValue('It fails after connect.')).toBeDefined();
    expect((screen.getByRole('button', { name: 'Save Report to File' }) as HTMLButtonElement).disabled).toBe(false);
  });

  it('keeps the save-to-file success path', async () => {
    render(<FeedbackReportDialog kind="bug" title="Save local" description="I want a file." onClose={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: 'Save Report to File' }));

    expect(await screen.findByText('Report Saved')).toBeDefined();
    expect(screen.getByText('/tmp/beambench-report-bug.json')).toBeDefined();
  });

  it('shows the schema summary and scrubbed actual-content preview', async () => {
    render(<FeedbackReportDialog kind="connectivity" title="Connection problem" onClose={vi.fn()} />);

    expect(screen.getByText('project file blob')).toBeDefined();
    expect(screen.getByText('bundle.recent logs')).toBeDefined();

    fireEvent.click(screen.getByRole('button', { name: 'What gets sent' }));

    expect(await screen.findByText(/"<userhome>\/Documents\/test.lzrproj"/)).toBeDefined();
  });

  it('clears the actual-content preview when report fields change', async () => {
    render(<FeedbackReportDialog kind="connectivity" title="Connection problem" onClose={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: 'What gets sent' }));
    expect(await screen.findByText(/"<userhome>\/Documents\/test.lzrproj"/)).toBeDefined();

    fireEvent.change(screen.getByLabelText('Title'), {
      target: { value: 'Updated connection problem' },
    });

    expect(screen.queryByText(/"<userhome>\/Documents\/test.lzrproj"/)).toBeNull();

    const callsBeforeReopen = vi.mocked(feedbackService.previewReport).mock.calls.length;
    fireEvent.click(screen.getByRole('button', { name: 'What gets sent' }));

    await waitFor(() => {
      expect(vi.mocked(feedbackService.previewReport).mock.calls.length).toBeGreaterThan(callsBeforeReopen);
    });
  });

  it('uses the compatibility presentation and never offers a project attachment', async () => {
    render(
      <FeedbackReportDialog
        kind="connectivity"
        presentation="job_compatibility"
        title="Successful job compatibility check"
        sourceContext={{ source: 'post_job_prompt', feature: 'job_compatibility_success' }}
        onClose={vi.fn()}
      />,
    );

    expect(screen.getByText('Share Job Compatibility Result')).toBeDefined();
    expect(screen.getByText(/Nothing has been sent yet/)).toBeDefined();
    expect(screen.queryByLabelText('Include project file')).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Read the privacy policy' }));
    expect(appService.openExternalUrl).toHaveBeenCalledWith(
      'https://beambench.com/privacy#post-job-feedback',
    );

    fireEvent.click(screen.getByRole('button', { name: 'Send to Beam Bench' }));
    await waitFor(() => expect(feedbackService.submitReport).toHaveBeenCalledWith(
      expect.objectContaining({
        kind: 'connectivity',
        include_project_file: false,
        source_context: expect.objectContaining({ feature: 'job_compatibility_success' }),
      }),
    ));
  });

  it('renders the hardware verification checklist only for machine_test presentation', () => {
    const { rerender } = render(
      <FeedbackReportDialog kind="connectivity" presentation="machine_request" onClose={vi.fn()} />,
    );
    expect(screen.queryByTestId('hardware-verification-checklist')).toBeNull();

    rerender(<FeedbackReportDialog kind="bug" onClose={vi.fn()} />);
    expect(screen.queryByTestId('hardware-verification-checklist')).toBeNull();

    rerender(<FeedbackReportDialog kind="connectivity" presentation="machine_test" onClose={vi.fn()} />);
    expect(screen.getByTestId('hardware-verification-checklist')).toBeDefined();
    expect(screen.queryByRole('checkbox')).toBeNull();
  });

  it.each([
    ['e3_10w', 'e3_status', 'E3 single USB status read'],
    ['e3_10w', 'lens_grid', 'Offline lens grid inspection'],
    ['lef01', 'axis_orientation', 'LEF01 rear-left origin'],
    ['topwisdom', 'panel_placement', 'Staged job placement verified at panel'],
  ] as const)('records %s observations separately for %s', async (controller, id, expected) => {
    render(<FeedbackReportDialog kind="connectivity" presentation="machine_test"
      machineTestController={controller} title={controller}
      sourceContext={{ source: 'machine_preset_panel', feature: 'machine_test_report' }}
      onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('checklist-' + id + '-fail'));
    fireEvent.click(screen.getByRole('button', { name: 'Send to Beam Bench' }));
    await waitFor(() => expect(feedbackService.submitReport).toHaveBeenCalledOnce());
    const report = vi.mocked(feedbackService.submitReport).mock.calls[0][0];
    expect(report.notes).toContain('[FAIL] ' + expected);
    expect(report.include_project_file).toBe(false);
    if (controller !== 'lef01') expect(report.notes).not.toMatch(/test mark|jog|pause_resume/);
  });

  it('reports an E1 Wi-Fi frame separately from job and physical control tests', async () => {
    render(<FeedbackReportDialog kind="connectivity" presentation="machine_test"
      machineTestController="aliencell_wifi" title="Aliencell E1"
      sourceContext={{ source: 'machine_preset_panel', feature: 'machine_test_report' }}
      onClose={vi.fn()} />);
    expect(screen.getByText(/No job is required/)).toBeDefined();
    expect(screen.queryByText('Zero-power jog & frame')).toBeNull();
    expect(screen.getByText('Wi-Fi frame placement')).toBeDefined();
    fireEvent.click(screen.getByTestId('checklist-connect_identity-pass'));
    fireEvent.click(screen.getByTestId('checklist-zero_power_frame-pass'));
    fireEvent.click(screen.getByRole('button', { name: 'Send to Beam Bench' }));
    await waitFor(() => expect(feedbackService.submitReport).toHaveBeenCalledOnce());
    const report = vi.mocked(feedbackService.submitReport).mock.calls[0][0];
    expect(report.notes).toContain('[PASS] Wi-Fi connection and status (connect_identity)');
    expect(report.notes).toContain('[PASS] Wi-Fi frame placement (zero_power_frame)');
    expect(report.notes).toContain('[NOT_RUN] Job transfer, physical start and mark');
    expect(report.notes).toContain('[NOT_RUN] Pause and resume at the machine');
    expect(report.notes).not.toContain('jog');
    expect(report.include_project_file).toBe(false);
  });

  it('submits a machine_test report using only the interactive checklist with blank freeform notes', async () => {
    render(
      <FeedbackReportDialog
        kind="connectivity"
        presentation="machine_test"
        sourceContext={{ source: 'machine_preset_panel', feature: 'machine_test_report' }}
        onClose={vi.fn()}
      />,
    );

    fireEvent.change(screen.getByLabelText('Manufacturer and exact model'), {
      target: { value: 'Sculpfun S9' },
    });
    fireEvent.click(screen.getByTestId('checklist-connect_identity-pass'));
    fireEvent.click(screen.getByTestId('checklist-zero_power_frame-pass'));
    fireEvent.click(screen.getByTestId('checklist-hardware_stop-pass'));

    fireEvent.click(screen.getByRole('button', { name: 'Send to Beam Bench' }));
    await waitFor(() => expect(screen.getByText('r-abc12345')).toBeDefined());

    expect(feedbackService.submitReport).toHaveBeenCalledWith(
      expect.objectContaining({
        kind: 'connectivity',
        title: 'Sculpfun S9',
        include_project_file: false,
        source_context: { source: 'machine_preset_panel', feature: 'machine_test_report' },
        notes: [
          '## Hardware Verification Checklist',
          '- [PASS] Connect & identity / status (connect_identity)',
          '- [PASS] Zero-power jog & frame (zero_power_frame)',
          '- [NOT_RUN] Low-power test mark (low_power_test_mark)',
          '- [NOT_RUN] Pause & resume (pause_resume)',
          '- [PASS] Hardware Stop / Cancel (hardware_stop)',
        ].join('\n'),
      }),
    );
  });

  it('combines checklist selections and freeform notes cleanly and reflects them in What gets sent preview', async () => {
    render(
      <FeedbackReportDialog
        kind="connectivity"
        presentation="machine_test"
        sourceContext={{ source: 'machine_preset_panel', feature: 'machine_test_report' }}
        onClose={vi.fn()}
      />,
    );

    fireEvent.change(screen.getByLabelText('Manufacturer and exact model'), {
      target: { value: 'Longer RAY5 10W' },
    });
    fireEvent.change(screen.getByTestId('checklist-firmware-input'), {
      target: { value: 'Stock GRBL 1.1h' },
    });
    fireEvent.click(screen.getByTestId('checklist-connect_identity-pass'));
    fireEvent.click(screen.getByTestId('checklist-low_power_test_mark-fail'));
    fireEvent.change(screen.getByTestId('checklist-note-low_power_test_mark'), {
      target: { value: 'Power lower than expected' },
    });
    fireEvent.change(screen.getByLabelText('Test results and setup'), {
      target: { value: 'Tested on cardboard at 10% power.' },
    });

    const expectedNotes = [
      '## Hardware Verification Checklist',
      'Firmware / modifications: Stock GRBL 1.1h',
      '- [PASS] Connect & identity / status (connect_identity)',
      '- [NOT_RUN] Zero-power jog & frame (zero_power_frame)',
      '- [FAIL] Low-power test mark (low_power_test_mark): Power lower than expected',
      '- [NOT_RUN] Pause & resume (pause_resume)',
      '- [NOT_RUN] Hardware Stop / Cancel (hardware_stop)',
      '',
      'Tested on cardboard at 10% power.',
    ].join('\n');

    fireEvent.click(screen.getByRole('button', { name: 'What gets sent' }));
    await waitFor(() => expect(feedbackService.previewReport).toHaveBeenCalledWith(
      expect.objectContaining({
        kind: 'connectivity',
        title: 'Longer RAY5 10W',
        notes: expectedNotes,
        include_project_file: false,
      }),
    ));

    fireEvent.click(screen.getByRole('button', { name: 'Send to Beam Bench' }));
    await waitFor(() => expect(screen.getByText('r-abc12345')).toBeDefined());
    expect(feedbackService.submitReport).toHaveBeenCalledWith(
      expect.objectContaining({
        kind: 'connectivity',
        title: 'Longer RAY5 10W',
        notes: expectedNotes,
        include_project_file: false,
        source_context: { source: 'machine_preset_panel', feature: 'machine_test_report' },
      }),
    );
  });
});
