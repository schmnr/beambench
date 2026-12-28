/**
 * Feedback and laser setup parity: every control, message, privacy line and
 * gate of the bug report dialog, the crash screen and the laser setup wizard
 * must survive the stage 4 restyle with its name, test id and handler. What a
 * report contains is asserted field by field (exact payload handed to the
 * send and save functions), so the restyle cannot change what is sent.
 * Queries use role and accessible name, label, text or test id, never classes.
 *
 * Dismissal, as recorded before the restyle:
 *   Feedback report   Escape does nothing, backdrop does nothing, Close and
 *                     Cancel close (both stay enabled while a report is sent;
 *                     the dialog never closes by itself)
 *   Report saved/sent Escape does nothing, backdrop does nothing, Close and
 *                     Done close
 *   Crash screen      not a dialog; Reload reloads, Report opens the report
 *   Laser setup       Escape closes (resets the wizard) unless a report is
 *                     being delivered, backdrop does nothing, Close closes
 *                     (disabled while delivering)
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { renderDialog } from '../../../test-utils/renderDialog';
import { optionLabels, optionValues } from '../../../test-utils/selectHelpers';
import { FeedbackReportDialog, type FeedbackReportDialogProps } from '../FeedbackReportDialog';
import { FeedbackErrorBoundary } from '../FeedbackErrorBoundary';
import { LaserOnboardingDialog } from '../LaserOnboardingDialog';
import { feedbackService } from '../../../services/feedbackService';
import { onboardingService } from '../../../services/onboardingService';
import { appService } from '../../../services/appService';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import { FEEDBACK_REPORT_OPEN_EVENT, type FeedbackReportOpenDetail } from '../../../feedbackEvents';
import {
  DIAGNOSTIC_BUNDLE_DISCLOSURE_FIELDS,
  MAX_PROJECT_ATTACHMENT_RAW_BYTES,
  SUBMIT_FEEDBACK_DISCLOSURE_FIELDS,
  type DiagnosticBundleV1,
  type FeedbackReportInput,
} from '../../../types/feedback';
import type { OnboardingTriageResult } from '../../../types/onboarding';

vi.mock('../../../services/feedbackService', () => ({
  feedbackService: {
    previewReport: vi.fn(),
    previewOnboardingReport: vi.fn(),
    saveReport: vi.fn(),
    submitReport: vi.fn(),
    revealReport: vi.fn(),
  },
}));

vi.mock('../../../services/appService', () => ({
  appService: { openExternalUrl: vi.fn() },
}));

vi.mock('../../../services/onboardingService', () => ({
  onboardingService: {
    captureBaseline: vi.fn(),
    captureAttached: vi.fn(),
    setExcludedDevices: vi.fn(),
    stageDossier: vi.fn(),
    runSafeProbe: vi.fn(),
    rememberLaser: vi.fn(),
    clearSession: vi.fn(),
  },
}));

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

/** The element a backdrop click lands on: the frame backdrop, or the old full-screen overlay. */
function backdrop(): HTMLElement {
  const frame = document.querySelector<HTMLElement>('[data-bb-dialog-frame]');
  return frame ?? screen.getByRole('dialog');
}

function pressEscape(target: Element = document.activeElement ?? document.body) {
  fireEvent.keyDown(target, { key: 'Escape' });
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

// ---------------------------------------------------------------------------
// Feedback report dialog
// ---------------------------------------------------------------------------

function bundle(overrides: Partial<DiagnosticBundleV1> = {}): DiagnosticBundleV1 {
  return {
    schema_version: 1,
    kind: 'bug',
    created_at: '2026-12-14T12:00:00Z',
    client: { app_version: '0.2.60', tauri_version: '2.x', rust_version: '1.x', build_target: 'aarch64-apple-darwin', git_sha: 'abc' },
    system: { os: 'macOS', os_version: '14.6', arch: 'aarch64', locale: 'en-US' },
    machine: {
      connected: false, model: null, firmware_version: null, baud_rate: null, port_name: null,
      port_vendor_id: null, port_product_id: null, session_state: 'disconnected', handshake_message: null,
    },
    ports_detected: [],
    connection_events: [],
    recent_serial: { tx_hex: '', tx_ascii: '', rx_hex: '', rx_ascii: '' },
    recent_logs: [],
    recent_panics: [],
    project_metadata: null,
    known_issues: [],
    project_file_attached: false,
    source_context: null,
    ...overrides,
  } as DiagnosticBundleV1;
}

const NO_USB = bundle();
const USB_SESSION = bundle({
  machine: {
    connected: true, model: 'GRBL', firmware_version: '1.1h', baud_rate: 115200, port_name: '/dev/cu.usbserial-1410',
    port_vendor_id: '1a86', port_product_id: '7523', session_state: 'connected', handshake_message: 'Grbl 1.1h',
  },
} as Partial<DiagnosticBundleV1>);
const projectMeta = (size: number) => ({
  object_count: 3, size_bytes: size, has_raster: true, has_vector: true, has_text: false,
  project_path: '<userhome>/Documents/coaster.lzrproj',
});
const SMALL_PROJECT = bundle({ project_metadata: projectMeta(1024) });
const LARGE_PROJECT = bundle({ project_metadata: projectMeta(MAX_PROJECT_ATTACHMENT_RAW_BYTES + 1) });

async function renderFeedback(props: Partial<FeedbackReportDialogProps> = {}) {
  const onClose = props.onClose ?? vi.fn();
  await act(async () => {
    renderDialog(<FeedbackReportDialog kind="bug" {...props} onClose={onClose} />);
  });
  return { onClose };
}

const FEEDBACK_BASE: FeedbackReportInput = {
  kind: 'bug',
  title: 'Head stops',
  description: 'The head stops halfway.',
  notes: null,
  reply_to_email: null,
  include_project_file: false,
  source_context: null,
};

describe('Feedback report dialog parity', () => {
  beforeEach(() => {
    vi.mocked(feedbackService.previewReport).mockResolvedValue(NO_USB);
    vi.mocked(feedbackService.saveReport).mockResolvedValue({ path: '/tmp/beambench-report-bug.json', size_bytes: 2048 });
    vi.mocked(feedbackService.submitReport).mockResolvedValue({ report_id: 'r-abc12345' });
    vi.mocked(appService.openExternalUrl).mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText: vi.fn().mockResolvedValue(undefined) },
    });
  });

  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  describe('dismissal', () => {
    it('is a dialog named by its title that opens on its first control', async () => {
      await renderFeedback();
      expect(screen.getByRole('dialog', { name: 'Report a Bug' })).toBeInTheDocument();
      expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Close' }));
    });

    it('opens a machine report on the model field', async () => {
      await renderFeedback({ kind: 'connectivity', presentation: 'machine_request' });
      expect(document.activeElement).toBe(screen.getByLabelText('Manufacturer and exact model'));
    });

    it('ignores Escape and a backdrop click', async () => {
      const { onClose } = await renderFeedback();
      pressEscape(screen.getByLabelText('Title'));
      pressEscape(document.body);
      fireEvent.click(backdrop());
      expect(onClose).not.toHaveBeenCalled();
      expect(screen.getByRole('dialog')).toBeInTheDocument();
    });

    it.each(['Close', 'Cancel'])('closes from %s', async (name) => {
      const { onClose } = await renderFeedback();
      fireEvent.click(screen.getByRole('button', { name }));
      expect(onClose).toHaveBeenCalledTimes(1);
    });
  });

  describe('privacy lines', () => {
    it('lists every disclosed field and explains the project attachment', async () => {
      await renderFeedback();
      const fields = [
        ...SUBMIT_FEEDBACK_DISCLOSURE_FIELDS,
        ...DIAGNOSTIC_BUNDLE_DISCLOSURE_FIELDS.map((field) => `bundle.${field}`),
      ].map((field) => field.replace(/_/g, ' '));
      for (const field of fields) expect(screen.getByText(field)).toBeInTheDocument();
      expect(screen.getByText('Off by default. This sends the actual .lzrproj geometry and raster data.')).toBeInTheDocument();
      expect(screen.getByRole('checkbox', { name: /Include project file/ })).not.toBeChecked();
    });

    it('keeps the compatibility explanation and the privacy policy link', async () => {
      await renderFeedback({ kind: 'connectivity', presentation: 'job_compatibility' });
      expect(screen.getByRole('dialog', { name: 'Share Job Compatibility Result' })).toBeInTheDocument();
      expect(screen.getByText(
        'Nothing has been sent yet. This report contains the Beam Bench version, operating system, controller family, non-identifying machine settings, and completed-job totals. It excludes artwork, G-code, filenames, serial traffic, logs, device paths, profile IDs, and project files.',
      )).toBeInTheDocument();
      expect(screen.queryByRole('checkbox')).toBeNull();
      expect(screen.getByLabelText('Optional comment')).toBeInTheDocument();
      fireEvent.click(screen.getByRole('button', { name: 'Read the privacy policy' }));
      expect(appService.openExternalUrl).toHaveBeenCalledWith('https://beambench.com/privacy#post-job-feedback');
    });

    it.each([
      ['machine_request', 'Request a machine preset', 'Machine details and useful links',
        'No account needed. Include a product or manual link, controller and upgrades if known. Your text, app version and system details are sent.'],
      ['machine_test', 'Share machine test results', 'Test results and setup',
        'No account needed. Mark connection, movement, framing, jobs, pause/resume and cancel as passed, failed or not tested. Include firmware and upgrades. Saved active-profile settings and available firmware details are sent, without project data or logs.'],
    ] as const)('keeps the %s explanation and hides the field list until asked', async (presentation, title, notesLabel, help) => {
      await renderFeedback({ kind: 'connectivity', presentation });
      expect(screen.getByRole('dialog', { name: title })).toBeInTheDocument();
      expect(screen.getByText(help)).toBeInTheDocument();
      expect(screen.getByLabelText(notesLabel)).toBeInTheDocument();
      expect(screen.getByLabelText('Reply-to email (optional)')).toBeInTheDocument();
      expect(screen.queryByText('bundle.recent logs')).toBeNull();
      expect(screen.queryByRole('checkbox')).toBeNull();
      expect(feedbackService.previewReport).not.toHaveBeenCalled();
    });

    it('shows and hides the actual preview from What gets sent', async () => {
      vi.mocked(feedbackService.previewReport).mockResolvedValue(SMALL_PROJECT);
      await renderFeedback({ title: 'Head stops', description: 'The head stops halfway.' });
      fireEvent.click(screen.getByRole('button', { name: 'What gets sent' }));
      expect(await screen.findByText(/"<userhome>\/Documents\/coaster.lzrproj"/)).toBeInTheDocument();
      fireEvent.click(screen.getByRole('button', { name: 'What gets sent' }));
      expect(screen.queryByText(/"<userhome>\/Documents\/coaster.lzrproj"/)).toBeNull();
    });

    it.each([
      ['bug', 'Report a Bug', 'Description', 'Submit'],
      ['connectivity', 'Send Connection Diagnostics', 'Machine/controller model and what happened', 'Send to Beam Bench'],
    ] as const)('names the %s report fields and its send button', async (kind, title, textLabel, send) => {
      await renderFeedback({ kind });
      expect(screen.getByRole('dialog', { name: title })).toBeInTheDocument();
      expect(screen.getByLabelText('Title')).toHaveAttribute('maxlength', '200');
      expect(screen.getByLabelText(textLabel)).toHaveAttribute('maxlength', '10000');
      expect(screen.getByLabelText(textLabel)).toBeRequired();
      expect(screen.getByLabelText('Reply-to email')).toHaveAttribute('maxlength', '320');
      expect(screen.getByRole('button', { name: send })).toBeEnabled();
      expect(screen.getByRole('button', { name: 'Save Report to File' })).toBeEnabled();
    });
  });

  describe('exact payload', () => {
    it.each([
      ['without a USB session', NO_USB],
      ['with a USB session', USB_SESSION],
    ])('sends the default report %s', async (_label, preview) => {
      vi.mocked(feedbackService.previewReport).mockResolvedValue(preview);
      await renderFeedback({ title: 'Head stops', description: 'The head stops halfway.' });
      fireEvent.click(screen.getByRole('button', { name: 'Submit' }));
      await screen.findByText('r-abc12345');
      expect(feedbackService.submitReport).toHaveBeenCalledTimes(1);
      expect(vi.mocked(feedbackService.submitReport).mock.calls[0][0]).toEqual(FEEDBACK_BASE);
    });

    it('sends the project file only while the box is ticked', async () => {
      vi.mocked(feedbackService.previewReport).mockResolvedValue(SMALL_PROJECT);
      await renderFeedback({ title: 'Head stops', description: 'The head stops halfway.' });
      const box = screen.getByRole('checkbox', { name: /Include project file/ });
      await act(async () => { fireEvent.click(box); });
      expect(box).toBeChecked();
      fireEvent.click(screen.getByRole('button', { name: 'Submit' }));
      await screen.findByText('r-abc12345');
      expect(vi.mocked(feedbackService.submitReport).mock.calls[0][0]).toEqual({ ...FEEDBACK_BASE, include_project_file: true });
    });

    it('drops the project file again when the box is unticked', async () => {
      vi.mocked(feedbackService.previewReport).mockResolvedValue(SMALL_PROJECT);
      await renderFeedback({ title: 'Head stops', description: 'The head stops halfway.' });
      const box = screen.getByRole('checkbox', { name: /Include project file/ });
      await act(async () => { fireEvent.click(box); });
      await act(async () => { fireEvent.click(box); });
      expect(box).not.toBeChecked();
      fireEvent.click(screen.getByRole('button', { name: 'Save Report to File' }));
      await screen.findByText('/tmp/beambench-report-bug.json');
      expect(vi.mocked(feedbackService.saveReport).mock.calls[0][0]).toEqual(FEEDBACK_BASE);
    });

    it('saves the same payload it would send, with the project ticked and a USB session', async () => {
      vi.mocked(feedbackService.previewReport).mockResolvedValue({ ...USB_SESSION, project_metadata: projectMeta(2048) });
      await renderFeedback({ title: 'Head stops', description: 'The head stops halfway.' });
      fireEvent.change(screen.getByLabelText('Reply-to email'), { target: { value: '  me@example.com ' } });
      await act(async () => { fireEvent.click(screen.getByRole('checkbox', { name: /Include project file/ })); });
      fireEvent.click(screen.getByRole('button', { name: 'Save Report to File' }));
      await screen.findByText('/tmp/beambench-report-bug.json');
      expect(vi.mocked(feedbackService.saveReport).mock.calls[0][0]).toEqual({
        ...FEEDBACK_BASE, reply_to_email: 'me@example.com', include_project_file: true,
      });
    });

    it('refuses a project that is too large and never attaches it', async () => {
      vi.mocked(feedbackService.previewReport).mockResolvedValue(LARGE_PROJECT);
      await renderFeedback({ title: 'Head stops', description: 'The head stops halfway.' });
      const box = screen.getByRole('checkbox', { name: /Include project file/ });
      expect(box).toBeDisabled();
      expect(screen.getByText('Project too large to attach (4.5 MiB; limit 4.5 MiB).')).toBeInTheDocument();
      expect(screen.queryByText('Off by default. This sends the actual .lzrproj geometry and raster data.')).toBeNull();
      fireEvent.click(screen.getByRole('button', { name: 'Submit' }));
      await screen.findByText('r-abc12345');
      expect(vi.mocked(feedbackService.submitReport).mock.calls[0][0]).toEqual(FEEDBACK_BASE);
    });

    it('sends connection notes with the source context', async () => {
      const sourceContext = { source: 'connection_panel', feature: 'connect' };
      await renderFeedback({ kind: 'connectivity', sourceContext });
      fireEvent.change(screen.getByLabelText('Title'), { target: { value: ' Port ' } });
      fireEvent.change(screen.getByLabelText('Machine/controller model and what happened'), { target: { value: 'No reply' } });
      fireEvent.click(screen.getByRole('button', { name: 'Send to Beam Bench' }));
      await screen.findByText('r-abc12345');
      expect(vi.mocked(feedbackService.submitReport).mock.calls[0][0]).toEqual({
        kind: 'connectivity', title: 'Port', description: null, notes: 'No reply',
        reply_to_email: null, include_project_file: false, source_context: sourceContext,
      });
    });

    it('never attaches a project to a compatibility or machine report', async () => {
      const sourceContext = { source: 'post_job_prompt', feature: 'job_compatibility_success' };
      await renderFeedback({ kind: 'connectivity', presentation: 'job_compatibility', title: 'Job ok', sourceContext });
      fireEvent.click(screen.getByRole('button', { name: 'Send to Beam Bench' }));
      await screen.findByText('r-abc12345');
      expect(vi.mocked(feedbackService.submitReport).mock.calls[0][0]).toEqual({
        kind: 'connectivity', title: 'Job ok', description: null, notes: null,
        reply_to_email: null, include_project_file: false, source_context: sourceContext,
      });
    });

    it('sends a machine test report exactly', async () => {
      const sourceContext = { source: 'machine_preset_panel', feature: 'machine_test_report' };
      await renderFeedback({ kind: 'connectivity', presentation: 'machine_test', sourceContext });
      fireEvent.change(screen.getByLabelText('Manufacturer and exact model'), { target: { value: 'Brand S9' } });
      fireEvent.change(screen.getByLabelText('Test results and setup'), { target: { value: 'All passed' } });
      fireEvent.change(screen.getByLabelText('Reply-to email (optional)'), { target: { value: 'a@b.c' } });
      fireEvent.click(screen.getByRole('button', { name: 'Send to Beam Bench' }));
      await screen.findByText('r-abc12345');
      expect(vi.mocked(feedbackService.submitReport).mock.calls[0][0]).toEqual({
        kind: 'connectivity', title: 'Brand S9', description: null, notes: 'All passed',
        reply_to_email: 'a@b.c', include_project_file: false, source_context: sourceContext,
      });
    });
  });

  describe('sending, sent and failed', () => {
    it('keeps the dialog open and Close and Cancel usable while a report is sent', async () => {
      const pending = deferred<{ report_id: string }>();
      vi.mocked(feedbackService.submitReport).mockReturnValueOnce(pending.promise);
      const { onClose } = await renderFeedback({ title: 'Head stops', description: 'The head stops halfway.' });
      fireEvent.click(screen.getByRole('button', { name: 'Submit' }));
      expect(await screen.findByRole('status')).toHaveTextContent('Submitting report to Beam Bench...');
      expect(screen.getByRole('button', { name: 'Submitting...' })).toBeDisabled();
      expect(screen.getByRole('button', { name: 'Save Report to File' })).toBeDisabled();
      expect(screen.getByRole('button', { name: 'What gets sent' })).toBeDisabled();
      expect(screen.getByRole('button', { name: 'Close' })).toBeEnabled();
      expect(screen.getByRole('button', { name: 'Cancel' })).toBeEnabled();
      pressEscape(screen.getByRole('button', { name: 'Close' }));
      fireEvent.click(backdrop());
      expect(onClose).not.toHaveBeenCalled();
      await act(async () => { pending.resolve({ report_id: 'r-late' }); });
      expect(screen.getByText('r-late')).toBeInTheDocument();
    });

    it('shows saving progress while a file is written', async () => {
      const pending = deferred<{ path: string; size_bytes: number }>();
      vi.mocked(feedbackService.saveReport).mockReturnValueOnce(pending.promise);
      await renderFeedback({ title: 'Head stops', description: 'The head stops halfway.' });
      fireEvent.click(screen.getByRole('button', { name: 'Save Report to File' }));
      expect(await screen.findByRole('status')).toHaveTextContent('Saving report to file...');
      expect(screen.getByRole('button', { name: 'Saving...' })).toBeDisabled();
      expect(screen.getByRole('button', { name: 'Submit' })).toBeDisabled();
      await act(async () => { pending.resolve({ path: '/tmp/x.json', size_bytes: 1 }); });
    });

    it('shows the report ID once sent, copies it and closes from Done and Close', async () => {
      const { onClose } = await renderFeedback({ title: 'Head stops', description: 'The head stops halfway.' });
      fireEvent.click(screen.getByRole('button', { name: 'Submit' }));
      expect(await screen.findByRole('dialog', { name: 'Report Submitted' })).toBeInTheDocument();
      expect(screen.getByText('Your report ID is')).toBeInTheDocument();
      expect(screen.getByText('r-abc12345')).toBeInTheDocument();
      expect(screen.getByText('Keep this ID if you follow up by email or Discord.')).toBeInTheDocument();
      fireEvent.click(screen.getByRole('button', { name: 'Copy' }));
      expect(navigator.clipboard.writeText).toHaveBeenCalledWith('r-abc12345');
      pressEscape(document.body);
      fireEvent.click(backdrop());
      expect(onClose).not.toHaveBeenCalled();
      fireEvent.click(screen.getByRole('button', { name: 'Done' }));
      fireEvent.click(screen.getByRole('button', { name: 'Close' }));
      expect(onClose).toHaveBeenCalledTimes(2);
    });

    it('shows the saved path, reveals it and closes from Done and Close', async () => {
      const { onClose } = await renderFeedback({ title: 'Head stops', description: 'The head stops halfway.' });
      fireEvent.click(screen.getByRole('button', { name: 'Save Report to File' }));
      expect(await screen.findByRole('dialog', { name: 'Report Saved' })).toBeInTheDocument();
      expect(screen.getByText('/tmp/beambench-report-bug.json')).toBeInTheDocument();
      fireEvent.click(screen.getByRole('button', { name: 'Reveal' }));
      expect(feedbackService.revealReport).toHaveBeenCalledWith('/tmp/beambench-report-bug.json');
      pressEscape(document.body);
      fireEvent.click(backdrop());
      expect(onClose).not.toHaveBeenCalled();
      fireEvent.click(screen.getByRole('button', { name: 'Done' }));
      fireEvent.click(screen.getByRole('button', { name: 'Close' }));
      expect(onClose).toHaveBeenCalledTimes(2);
    });

    it.each([
      ['Submit', 'Report Submitted'],
      ['Save Report to File', 'Report Saved'],
    ])('opens the window after %s focused on Done', async (action, title) => {
      await renderFeedback({ title: 'Head stops', description: 'The head stops halfway.' });
      fireEvent.click(screen.getByRole('button', { name: action }));
      expect(await screen.findByRole('dialog', { name: title })).toBeInTheDocument();
      // The window takes focus in an effect after it appears, which a slow
      // machine can run after the dialog is found.
      await waitFor(() =>
        expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Done' })));
    });

    it('keeps the form and shows the error when sending fails', async () => {
      vi.mocked(feedbackService.submitReport).mockRejectedValueOnce(new Error('Network unavailable'));
      await renderFeedback({ title: 'Head stops', description: 'The head stops halfway.' });
      fireEvent.click(screen.getByRole('button', { name: 'Submit' }));
      expect(await screen.findByRole('alert')).toHaveTextContent('Network unavailable');
      expect(screen.getByLabelText('Title')).toHaveValue('Head stops');
      expect(screen.getByLabelText('Description')).toHaveValue('The head stops halfway.');
      expect(screen.getByRole('button', { name: 'Submit' })).toBeEnabled();
      expect(screen.queryByRole('status')).toBeNull();
    });

    it('says why a bug report cannot be sent without a description', async () => {
      await renderFeedback();
      fireEvent.click(screen.getByRole('button', { name: 'Submit' }));
      expect(screen.getByRole('alert')).toHaveTextContent('Description is required before submitting a bug report.');
      expect(feedbackService.submitReport).not.toHaveBeenCalled();
    });
  });
});

// ---------------------------------------------------------------------------
// Crash screen
// ---------------------------------------------------------------------------

function Boom(): never {
  throw new Error('Canvas exploded');
}

describe('Crash screen parity', () => {
  let errorSpy: ReturnType<typeof vi.spyOn>;
  beforeEach(() => {
    errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
  });
  afterEach(() => {
    cleanup();
    errorSpy.mockRestore();
  });

  it('shows the title and message and offers Reload and Report', () => {
    const reload = vi.fn();
    const original = window.location;
    Object.defineProperty(window, 'location', { configurable: true, value: { ...original, reload } });
    const opened: FeedbackReportOpenDetail[] = [];
    const listener = (event: Event) => opened.push((event as CustomEvent<FeedbackReportOpenDetail>).detail);
    window.addEventListener(FEEDBACK_REPORT_OPEN_EVENT, listener);
    try {
      render(<FeedbackErrorBoundary><Boom /></FeedbackErrorBoundary>);
      expect(screen.getByRole('heading', { name: 'Beam Bench hit a UI error' })).toBeInTheDocument();
      expect(screen.getByText('Canvas exploded')).toBeInTheDocument();
      expect(screen.getAllByRole('button').map((b) => b.textContent)).toEqual(['Reload', 'Report']);

      fireEvent.click(screen.getByRole('button', { name: 'Reload' }));
      expect(reload).toHaveBeenCalledTimes(1);

      fireEvent.click(screen.getByRole('button', { name: 'Report' }));
      expect(opened).toHaveLength(1);
      const detail = opened[0];
      expect(detail).toEqual({
        kind: 'crash',
        title: 'UI error',
        description: 'Canvas exploded',
        sourceContext: {
          source: 'react_error_boundary',
          error_message: 'Canvas exploded',
          stack: expect.stringContaining('Canvas exploded'),
          feature: 'react',
          correlation_ts: expect.any(String),
        },
      });
    } finally {
      window.removeEventListener(FEEDBACK_REPORT_OPEN_EVENT, listener);
      Object.defineProperty(window, 'location', { configurable: true, value: original });
    }
  });

  it('renders its children while nothing has failed', () => {
    render(<FeedbackErrorBoundary><p>App body</p></FeedbackErrorBoundary>);
    expect(screen.getByText('App body')).toBeInTheDocument();
  });
});

// ---------------------------------------------------------------------------
// Laser setup wizard
// ---------------------------------------------------------------------------

const ch340 = {
  vendor_id: 0x1a86, product_id: 0x7523, device_class: 0xff, device_subclass: 0, device_protocol: 0,
  manufacturer: 'WCH', product: 'USB Serial', interfaces: [], bus_id: '1', port_numbers: [2], driver: null, known_hint: null,
};

const severalPorts: OnboardingTriageResult = {
  tier: 'known_transport_needs_review',
  summary_code: 'onboarding.triage.serial_needs_probe',
  matched_adapter: null,
  driver_warning_code: 'onboarding.driver.serial_bridge_missing_port',
  diff: {
    usb_devices: [ch340],
    serial_ports: [
      { port_name: 'COM3', vid: 0x1a86, pid: 0x7523, manufacturer: 'WCH', description: 'USB-SERIAL CH340', driver: null },
      { port_name: 'COM7', vid: 0x1a86, pid: 0x7523, manufacturer: 'WCH', description: null, driver: null },
    ],
    cameras: [{ display_name: 'Bed Cam', backend_kind: 'avfoundation' }],
    network_interfaces: [{ name: 'en7', ipv4_kind: 'link_local', is_usb_like: true }],
    unchanged_count: 4,
  },
  fingerprint: {
    key: 'serial:1a86:7523', transport: 'serial', vendor_id: 0x1a86, product_id: 0x7523,
    generic_bridge: true, reply_signature: null,
  },
  probe_transcript: [],
  parsed_grbl_settings: null,
} as OnboardingTriageResult;

const nothingFound: OnboardingTriageResult = {
  tier: 'no_device_detected',
  summary_code: 'onboarding.triage.no_device',
  matched_adapter: null,
  driver_warning_code: null,
  diff: { usb_devices: [], serial_ports: [], cameras: [], network_interfaces: [], unchanged_count: 2 },
  fingerprint: null,
  probe_transcript: [],
  parsed_grbl_settings: null,
};

const knownController: OnboardingTriageResult = {
  ...severalPorts,
  tier: 'known_protocol',
  summary_code: 'onboarding.triage.known_protocol',
  driver_warning_code: null,
  matched_adapter: 'grbl',
  probe_transcript: [{ baud: 115200, sent: '?', reply_printable: '<Idle>', reply_hex: '3c', outcome: 'recognized' }],
} as OnboardingTriageResult;

const unknownController: OnboardingTriageResult = {
  ...severalPorts,
  tier: 'unknown_protocol',
  summary_code: 'onboarding.triage.serial_silent',
  driver_warning_code: null,
  probe_transcript: [
    { baud: 115200, sent: '?', reply_printable: '', reply_hex: '', outcome: 'silent' },
    { baud: 9600, sent: '?', reply_printable: '', reply_hex: '', outcome: 'silent' },
  ],
} as OnboardingTriageResult;

function renderWizard(props: { onClose?: () => void; onSetupKnownController?: () => void } = {}) {
  const onClose = props.onClose ?? vi.fn();
  renderDialog(<LaserOnboardingDialog onClose={onClose} onSetupKnownController={props.onSetupKnownController} />);
  return { onClose };
}

function fillDossier() {
  useOnboardingStore.setState({
    dossier: {
      brand_and_model: '  Acme 20W ',
      laser_sources: '20W diode',
      motion_kind: 'gantry',
      workspace_mm: [400, 300],
      peripherals: { homing: true, autofocus: false, air_assist: true, door_interlock: false, camera: false, rotary: false },
      manual_url: 'https://example.com/manual',
      willing_to_test: true,
      notes: 'Runs on a Pi.',
    },
    replyToEmail: ' me@example.com ',
  });
}

const ONBOARDING_NOTES = [
  'Sources: 20W diode',
  'Motion: gantry',
  'Work area: 400 x 300 mm',
  'Manual: https://example.com/manual',
  'Willing to test new versions: yes',
  'Runs on a Pi.',
].join('\n');

const ONBOARDING_PAYLOAD: FeedbackReportInput = {
  kind: 'connectivity',
  title: 'Acme 20W',
  description: null,
  notes: ONBOARDING_NOTES,
  reply_to_email: 'me@example.com',
  include_project_file: false,
  source_context: { source: 'laser_onboarding', feature: 'machine_onboarding' },
};

describe('Laser setup wizard parity', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useRemoteHostStore.setState({ enabled: false });
    vi.mocked(onboardingService.clearSession).mockResolvedValue(undefined);
    useOnboardingStore.getState().reset();
    vi.mocked(onboardingService.captureBaseline).mockResolvedValue(3);
    vi.mocked(onboardingService.stageDossier).mockResolvedValue(undefined);
    vi.mocked(onboardingService.rememberLaser).mockResolvedValue({} as never);
    vi.mocked(feedbackService.submitReport).mockResolvedValue({ report_id: 'RPT-1234' });
    vi.mocked(feedbackService.saveReport).mockResolvedValue({ path: '/tmp/laser-report.json', size_bytes: 10 });
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText: vi.fn().mockResolvedValue(undefined) },
    });
  });

  afterEach(async () => {
    cleanup();
    useRemoteHostStore.setState({ enabled: false });
    await act(async () => { useOnboardingStore.getState().reset(); });
  });

  describe('dismissal', () => {
    it('is a dialog named by the step heading, keeps its test id and opens on its first control', () => {
      renderWizard();
      expect(screen.getByRole('dialog', { name: 'Find your laser' })).toBeInTheDocument();
      expect(screen.getByTestId('laser-onboarding-dialog')).toBeInTheDocument();
      expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Close' }));
    });

    it('closes and resets from Escape and Close, never from a backdrop click', () => {
      useOnboardingStore.setState({ step: 'dossier', networkOnly: true });
      const { onClose } = renderWizard();
      fireEvent.click(backdrop());
      expect(onClose).not.toHaveBeenCalled();
      pressEscape(screen.getByTestId('onboarding-model-input'));
      expect(onClose).toHaveBeenCalledTimes(1);
      expect(useOnboardingStore.getState().step).toBe('scan');
      cleanup();
      useOnboardingStore.setState({ step: 'dossier', networkOnly: true });
      const second = renderWizard();
      pressEscape(document.body);
      expect(second.onClose).toHaveBeenCalledTimes(1);
      cleanup();
      useOnboardingStore.setState({ step: 'dossier', networkOnly: true });
      const third = renderWizard();
      fireEvent.click(screen.getByRole('button', { name: 'Close' }));
      expect(third.onClose).toHaveBeenCalledTimes(1);
      expect(useOnboardingStore.getState().networkOnly).toBe(false);
    });

    it('cannot be closed while a report is being delivered', async () => {
      const pending = deferred<{ report_id: string }>();
      vi.mocked(feedbackService.submitReport).mockReturnValueOnce(pending.promise);
      fillDossier();
      useOnboardingStore.setState({ step: 'review', triage: severalPorts });
      const { onClose } = renderWizard();
      fireEvent.click(screen.getByTestId('onboarding-submit-btn'));
      await waitFor(() => expect(useOnboardingStore.getState().delivering).toBe(true));
      expect(screen.getByRole('button', { name: 'Close' })).toBeDisabled();
      pressEscape(screen.getByTestId('onboarding-submit-btn'));
      pressEscape(document.body);
      fireEvent.click(backdrop());
      expect(onClose).not.toHaveBeenCalled();
      expect(screen.getByTestId('onboarding-submit-btn')).toBeDisabled();
      expect(screen.getByTestId('onboarding-save-file-btn')).toBeDisabled();
      expect(screen.getByRole('button', { name: 'Back' })).toBeDisabled();
      expect(screen.getByTestId('onboarding-preview-toggle')).toBeDisabled();
      await act(async () => { pending.resolve({ report_id: 'RPT-9' }); });
      expect(await screen.findByTestId('onboarding-sent-step')).toBeInTheDocument();
      expect(screen.getByRole('button', { name: 'Close' })).toBeEnabled();
    });
  });

  describe('scan step', () => {
    it('asks to unplug first, then to plug in, and offers the network path', async () => {
      renderWizard();
      expect(screen.getByText("Unplug the laser’s USB cable, then click Scan. Switching off power can leave USB connected.")).toBeInTheDocument();
      expect(screen.getByTestId('onboarding-scan-before-btn')).toHaveAccessibleName('Scan');
      expect(screen.getByTestId('onboarding-network-skip-btn')).toHaveAccessibleName('My laser connects over Wi-Fi or a network cable');
      fireEvent.click(screen.getByTestId('onboarding-scan-before-btn'));
      await screen.findByTestId('onboarding-scan-after-btn');
      expect(screen.getByText('Now plug the laser in and switch it on. Wait five seconds, then click Scan again.')).toBeInTheDocument();
      expect(screen.getByTestId('onboarding-scan-after-btn')).toHaveAccessibleName('Scan again');
      fireEvent.click(screen.getByTestId('onboarding-network-skip-btn'));
      expect(await screen.findByTestId('onboarding-dossier-step')).toBeInTheDocument();
      expect(screen.getByRole('dialog', { name: 'About your laser' })).toBeInTheDocument();
    });

    it('blocks scanning in remote mode', () => {
      useRemoteHostStore.setState({ enabled: true });
      renderWizard();
      expect(screen.getByTestId('onboarding-remote-mode-warning')).toHaveTextContent('Switch remote mode off to scan this computer');
      expect(screen.getByTestId('onboarding-remote-mode-warning')).toHaveAttribute('role', 'alert');
      expect(screen.getByTestId('onboarding-scan-before-btn')).toBeDisabled();
    });

    it('shows a scan error from the backend', async () => {
      vi.mocked(onboardingService.captureBaseline).mockRejectedValueOnce('[onboarding_scan_failed] nope');
      renderWizard();
      fireEvent.click(screen.getByTestId('onboarding-scan-before-btn'));
      expect(await screen.findByTestId('onboarding-error')).toHaveTextContent('Could not list devices. Retry the scan.');
      expect(screen.getByTestId('onboarding-error')).toHaveAttribute('role', 'alert');
    });
  });

  describe('found step', () => {
    it('lists every new device with a tick box and asks for a port when several were found', async () => {
      useOnboardingStore.setState({ step: 'found', scanPhase: 'after', triage: severalPorts, rawDiff: severalPorts.diff });
      vi.mocked(onboardingService.runSafeProbe).mockResolvedValueOnce(nothingFound);
      renderWizard();
      expect(screen.getByRole('dialog', { name: 'What was found' })).toBeInTheDocument();
      expect(screen.getByText('Untick anything that is not part of your laser.')).toBeInTheDocument();
      const rows: Array<[string, string, string]> = [
        ['usb:1:2:1a86:7523', 'WCH USB Serial', '1a86:7523'],
        ['serial:COM3', 'USB-SERIAL CH340', 'COM3'],
        ['serial:COM7', 'WCH', 'COM7'],
        ['camera:avfoundation:Bed Cam:0', 'Bed Cam', 'Camera'],
        ['net:en7', 'en7', 'Network'],
      ];
      for (const [key, label, detail] of rows) {
        const box = screen.getByTestId(`onboarding-diff-checkbox-${key}`);
        expect(box).toBeChecked();
        expect(box).toBeEnabled();
        expect(box).toHaveAccessibleName(`${label} ${detail}`);
      }
      expect(screen.getByRole('alert')).toHaveTextContent('A USB-to-serial chip appeared, but no serial port is ready. You may need its USB driver.');
      expect(screen.getByTestId('onboarding-port')).toHaveAccessibleDescription('Choose your laser’s port to identify its controller.');
      expect(optionLabels('Select a port')).toEqual(['Select a port', 'COM3', 'COM7']);
      expect(optionValues('Select a port')).toEqual(['', 'COM3', 'COM7']);
      const ask = screen.getByTestId('onboarding-ask-laser-btn');
      expect(ask).toHaveAccessibleName('Ask the laser');
      expect(ask).toBeDisabled();
      fireEvent.click(screen.getByRole('combobox', { name: 'Select a port' }));
      fireEvent.click(screen.getByRole('option', { name: 'COM7' }));
      expect(ask).toBeEnabled();
      expect(ask).toHaveAccessibleDescription('This read-only check helps identify the controller. It won’t move or fire the laser.');
      expect(screen.getByTestId('onboarding-skip-probe-btn')).toHaveAccessibleName('Skip identification');
      fireEvent.click(ask);
      await screen.findByTestId('onboarding-rescan-btn');
      expect(onboardingService.runSafeProbe).toHaveBeenCalledExactlyOnceWith('COM7');
    });

    it('unticks a device through the backend and locks the rows meanwhile', async () => {
      const pending = deferred<OnboardingTriageResult>();
      vi.mocked(onboardingService.setExcludedDevices).mockReturnValueOnce(pending.promise);
      useOnboardingStore.setState({ step: 'found', scanPhase: 'after', triage: severalPorts, rawDiff: severalPorts.diff });
      renderWizard();
      fireEvent.click(screen.getByTestId('onboarding-diff-checkbox-net:en7'));
      await waitFor(() => expect(onboardingService.setExcludedDevices).toHaveBeenCalledWith(['net:en7']));
      expect(screen.getByTestId('onboarding-diff-checkbox-net:en7')).not.toBeChecked();
      expect(screen.getByTestId('onboarding-diff-checkbox-serial:COM3')).toBeDisabled();
      await act(async () => { pending.resolve(severalPorts); });
      expect(screen.getByTestId('onboarding-diff-checkbox-serial:COM3')).toBeEnabled();
    });

    it('says nothing was found and offers to scan again', async () => {
      useOnboardingStore.setState({ step: 'found', scanPhase: 'after', triage: nothingFound, rawDiff: nothingFound.diff });
      vi.mocked(onboardingService.captureAttached).mockResolvedValueOnce(nothingFound);
      renderWizard();
      expect(screen.getByText('Nothing new was found. Check the cable and that the laser is on, then scan again.')).toBeInTheDocument();
      expect(screen.queryByText('Untick anything that is not part of your laser.')).toBeNull();
      expect(screen.queryByRole('checkbox')).toBeNull();
      expect(screen.getByTestId('onboarding-rescan-btn')).toHaveAccessibleName('Scan again');
      fireEvent.click(screen.getByTestId('onboarding-rescan-btn'));
      await waitFor(() => expect(onboardingService.captureAttached).toHaveBeenCalledTimes(1));
      await waitFor(() => expect(useOnboardingStore.getState().busy).toBe(false));
    });

    it('offers setup for a known controller', () => {
      useOnboardingStore.setState({ step: 'found', triage: knownController, rawDiff: knownController.diff, probedPort: 'COM3' });
      const onClose = vi.fn();
      const onSetup = vi.fn();
      renderWizard({ onClose, onSetupKnownController: onSetup });
      expect(screen.getByText('Beam Bench already knows this controller.')).toBeInTheDocument();
      expect(screen.getByTestId('onboarding-send-details-anyway-btn')).toHaveAccessibleName('Continue');
      expect(screen.getByTestId('onboarding-setup-known-btn')).toHaveAccessibleName('Set it up');
      fireEvent.click(screen.getByTestId('onboarding-setup-known-btn'));
      expect(onClose).toHaveBeenCalledTimes(1);
      expect(onSetup).toHaveBeenCalledTimes(1);
    });

    it('explains an unknown controller and continues to the details', () => {
      useOnboardingStore.setState({ step: 'found', triage: unknownController, rawDiff: unknownController.diff });
      renderWizard();
      expect(screen.getByText(/Beam Bench does not speak to this controller yet/)).toBeInTheDocument();
      expect(screen.getByTestId('onboarding-probe-summary')).toHaveTextContent('Asked the laser (2 checks). It did not answer with a known protocol.');
      fireEvent.click(screen.getByTestId('onboarding-continue-dossier-btn'));
      expect(screen.getByTestId('onboarding-dossier-step')).toBeInTheDocument();
    });
  });

  describe('details step', () => {
    it('keeps every field, its hint and the tick boxes, and writes them to the store', async () => {
      useOnboardingStore.setState({ step: 'dossier', triage: severalPorts });
      renderWizard();
      const model = screen.getByLabelText('Brand and model');
      expect(model).toBe(screen.getByTestId('onboarding-model-input'));
      expect(model).toHaveAttribute('placeholder', 'e.g. Brand Model 20W');
      const sources = screen.getByLabelText('Laser type');
      expect(sources).toBe(screen.getByTestId('onboarding-sources-input'));
      expect(sources).toHaveAttribute('placeholder', 'e.g. 20W diode, 2W IR, CO2');
      const width = screen.getByLabelText('Width');
      const height = screen.getByLabelText('Height');
      expect(width).toHaveAttribute('min', '1');
      expect(height).toHaveAttribute('min', '1');
      const manual = screen.getByLabelText('Link to manual');
      expect(manual).toHaveAttribute('type', 'url');
      expect(manual).toHaveAttribute('placeholder', 'https://...');
      const email = screen.getByLabelText('Email (optional)');
      expect(email).toHaveAttribute('type', 'email');
      expect(email).toHaveAttribute('placeholder', 'Only used if we have follow-up questions');
      const notes = screen.getByLabelText('Notes');
      expect(notes).toHaveAttribute('placeholder', 'Anything else helpful about how you connect or use this laser');
      expect(screen.getByText('Fitted extras')).toBeInTheDocument();
      for (const extra of ['Homing', 'Autofocus', 'Air assist', 'Door interlock', 'Camera', 'Rotary']) {
        expect(screen.getByRole('checkbox', { name: extra })).not.toBeChecked();
      }
      expect(screen.getByTestId('onboarding-willing-to-test')).toHaveAccessibleName('I can help test new versions on this laser');
      const motion = screen.getByRole('radiogroup', { name: 'Head or mirrors' });
      expect(within(motion).getAllByRole('radio').map((r) => r.textContent)).toEqual(['Moving head', 'Mirrors', 'Not sure']);

      fireEvent.change(model, { target: { value: 'Acme 20W' } });
      fireEvent.change(sources, { target: { value: '20W diode' } });
      fireEvent.click(within(motion).getByRole('radio', { name: 'Moving head' }));
      fireEvent.change(width, { target: { value: '400' } });
      fireEvent.change(height, { target: { value: '300' } });
      fireEvent.click(screen.getByRole('checkbox', { name: 'Homing' }));
      fireEvent.change(manual, { target: { value: 'https://example.com/manual' } });
      fireEvent.change(email, { target: { value: 'me@example.com' } });
      fireEvent.click(screen.getByTestId('onboarding-willing-to-test'));
      fireEvent.change(notes, { target: { value: 'Runs on a Pi.' } });
      fireEvent.click(screen.getByTestId('onboarding-review-send-btn'));
      await screen.findByTestId('onboarding-review-step');
      expect(onboardingService.stageDossier).toHaveBeenCalledWith({
        brand_and_model: 'Acme 20W',
        laser_sources: '20W diode',
        motion_kind: 'gantry',
        workspace_mm: [400, 300],
        peripherals: { homing: true, autofocus: false, air_assist: false, door_interlock: false, camera: false, rotary: false },
        manual_url: 'https://example.com/manual',
        willing_to_test: true,
        notes: 'Runs on a Pi.',
      });
      expect(useOnboardingStore.getState().replyToEmail).toBe('me@example.com');
      expect(screen.getByRole('dialog', { name: 'Review and send' })).toBeInTheDocument();
    });

    it('asks for the brand and model before review', () => {
      useOnboardingStore.setState({ step: 'dossier', triage: severalPorts });
      renderWizard();
      fireEvent.click(screen.getByTestId('onboarding-review-send-btn'));
      expect(screen.getByRole('alert')).toHaveTextContent('Enter the brand and model of your laser.');
      expect(screen.getByLabelText('Brand and model')).toHaveAttribute('aria-invalid', 'true');
      expect(onboardingService.stageDossier).not.toHaveBeenCalled();
    });

    it.each([
      [false, 'found'],
      [true, 'scan'],
    ] as const)('goes Back (network only %s) to the %s step', (networkOnly, step) => {
      useOnboardingStore.setState({ step: 'dossier', networkOnly, triage: networkOnly ? null : severalPorts });
      renderWizard();
      fireEvent.click(screen.getByRole('button', { name: 'Back' }));
      expect(useOnboardingStore.getState().step).toBe(step);
    });
  });

  describe('review step', () => {
    it('summarises what is included and keeps the privacy line', async () => {
      fillDossier();
      useOnboardingStore.setState({ step: 'review', triage: unknownController });
      vi.mocked(feedbackService.previewOnboardingReport).mockResolvedValueOnce({ notes: 'Sanitized text' });
      renderWizard();
      expect(screen.getByText('Acme 20W', { exact: false })).toBeInTheDocument();
      expect(screen.getByText('5 newly plugged device(s) included.')).toBeInTheDocument();
      expect(screen.getByText('Includes 2 read-only serial probe check(s).')).toBeInTheDocument();
      expect(screen.getByText('Only devices that appeared during the scan are included. USB serial numbers and your open project are never sent.')).toBeInTheDocument();
      expect(screen.queryByText(/Include open project/i)).toBeNull();
      expect(screen.queryByRole('checkbox')).toBeNull();
      const toggle = screen.getByTestId('onboarding-preview-toggle');
      expect(toggle).toHaveAccessibleName('What gets sent');
      fireEvent.click(toggle);
      expect(await screen.findByTestId('onboarding-preview-json')).toHaveTextContent('Sanitized text');
      const [input] = vi.mocked(feedbackService.previewOnboardingReport).mock.calls[0];
      expect(input).toEqual({ ...ONBOARDING_PAYLOAD, description: expect.any(String) });
      expect(JSON.parse(input.description!)).toMatchObject({
        serialChecks: 2, serialResponses: 0, serialOpenFailures: 0, serialSilent: 2,
      });
      fireEvent.click(toggle);
      expect(screen.queryByTestId('onboarding-preview-json')).toBeNull();
      expect(feedbackService.submitReport).not.toHaveBeenCalled();
    });

    it('says a network laser has no USB scan attached', () => {
      fillDossier();
      useOnboardingStore.setState({ step: 'review', networkOnly: true, triage: null });
      renderWizard();
      expect(screen.getByText('Connection: Wi-Fi or network cable (no USB scan attached).')).toBeInTheDocument();
    });

    it('sends exactly the reviewed report and remembers the laser', async () => {
      fillDossier();
      useOnboardingStore.setState({ step: 'review', triage: severalPorts });
      renderWizard();
      expect(screen.getByTestId('onboarding-submit-btn')).toHaveAccessibleName('Send to Beam Bench');
      fireEvent.click(screen.getByTestId('onboarding-submit-btn'));
      await screen.findByTestId('onboarding-sent-step');
      expect(feedbackService.submitReport).toHaveBeenCalledTimes(1);
      expect(vi.mocked(feedbackService.submitReport).mock.calls[0][0]).toEqual(ONBOARDING_PAYLOAD);
      expect(feedbackService.saveReport).not.toHaveBeenCalled();
      expect(onboardingService.rememberLaser).toHaveBeenCalledWith(
        severalPorts.fingerprint, useOnboardingStore.getState().dossier, true, undefined, 'RPT-1234',
      );
    });

    it('saves exactly the same report to a file and sends nothing', async () => {
      fillDossier();
      useOnboardingStore.setState({ step: 'review', networkOnly: true, triage: null });
      renderWizard();
      expect(screen.getByTestId('onboarding-save-file-btn')).toHaveAccessibleName('Save Report to File');
      fireEvent.click(screen.getByTestId('onboarding-save-file-btn'));
      await screen.findByTestId('onboarding-sent-step');
      expect(vi.mocked(feedbackService.saveReport).mock.calls[0][0]).toEqual({
        ...ONBOARDING_PAYLOAD,
        notes: [
          'Sources: 20W diode', 'Motion: gantry', 'Work area: 400 x 300 mm', 'Connection: Wi-Fi or network cable',
          'Manual: https://example.com/manual', 'Willing to test new versions: yes', 'Runs on a Pi.',
        ].join('\n'),
      });
      expect(feedbackService.submitReport).not.toHaveBeenCalled();
      expect(onboardingService.rememberLaser).not.toHaveBeenCalled();
    });

    it('shows a delivery failure and stays on review', async () => {
      fillDossier();
      useOnboardingStore.setState({ step: 'review', triage: severalPorts });
      vi.mocked(feedbackService.submitReport).mockRejectedValueOnce('Network down');
      renderWizard();
      fireEvent.click(screen.getByTestId('onboarding-submit-btn'));
      expect(await screen.findByTestId('onboarding-error')).toHaveTextContent('Network down');
      expect(screen.getByTestId('onboarding-review-step')).toBeInTheDocument();
      expect(screen.getByTestId('onboarding-submit-btn')).toBeEnabled();
    });
  });

  describe('last step', () => {
    it('shows a sent report with its ID, copies it and closes from Done', () => {
      useOnboardingStore.setState({ step: 'sent', submittedReportId: 'RPT-77', remembered: true });
      const { onClose } = renderWizard();
      expect(screen.getByRole('dialog', { name: 'Sent' })).toBeInTheDocument();
      expect(screen.getByText('Thank you. Beam Bench will remember this laser. When a new version can do more with it, you will see it here.')).toBeInTheDocument();
      expect(screen.getByText('RPT-77')).toBeInTheDocument();
      expect(screen.queryByRole('button', { name: 'Reveal' })).toBeNull();
      expect(screen.queryByRole('button', { name: 'Review and send' })).toBeNull();
      fireEvent.click(screen.getByRole('button', { name: 'Copy' }));
      expect(navigator.clipboard.writeText).toHaveBeenCalledWith('RPT-77');
      fireEvent.click(screen.getByTestId('onboarding-done-btn'));
      expect(onClose).toHaveBeenCalledTimes(1);
    });

    it('thanks a network laser without promising to remember it', () => {
      useOnboardingStore.setState({ step: 'sent', submittedReportId: 'RPT-78', remembered: false });
      renderWizard();
      expect(screen.getByText('Thank you. We received your laser details and will review them.')).toBeInTheDocument();
    });

    it('shows a saved file, reveals it and offers to send it later', () => {
      useOnboardingStore.setState({ step: 'sent', savedReportPath: '/tmp/laser-report.json', remembered: true });
      renderWizard();
      expect(screen.getByRole('dialog', { name: 'Report Saved' })).toBeInTheDocument();
      expect(screen.getByText('Saved on this computer. Nothing was sent. When online, choose Review and send to share this report.')).toBeInTheDocument();
      expect(screen.getByText('/tmp/laser-report.json')).toBeInTheDocument();
      expect(screen.queryByRole('button', { name: 'Copy' })).toBeNull();
      fireEvent.click(screen.getByRole('button', { name: 'Reveal' }));
      expect(feedbackService.revealReport).toHaveBeenCalledWith('/tmp/laser-report.json');
      fireEvent.click(screen.getByRole('button', { name: 'Review and send' }));
      expect(screen.getByTestId('onboarding-review-step')).toBeInTheDocument();
    });
  });
});
