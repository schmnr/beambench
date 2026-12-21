import { invoke } from './invoke';
import { save } from '@tauri-apps/plugin-dialog';
import i18n from '../i18n';
import type {
  ConnectionDiagnosticsSnapshot,
  DiagnosticBundleV1,
  FeedbackKind,
  FeedbackReportInput,
  ProtocolCaptureConfig,
  ProtocolCaptureResult,
  ProtocolCaptureStatus,
  SavedReport,
  SubmitFeedbackResponse,
} from '../types/feedback';

function defaultReportFilename(kind: FeedbackKind, includeProjectFile: boolean): string {
  const stamp = new Date().toISOString().replace(/[:.]/g, '-');
  return `beambench-report-${kind}-${stamp}.${includeProjectFile ? 'zip' : 'json'}`;
}

export const feedbackService = {
  getConnectionDiagnostics(): Promise<ConnectionDiagnosticsSnapshot> {
    return invoke<ConnectionDiagnosticsSnapshot>('get_connection_diagnostics');
  },

  previewReport(input: FeedbackReportInput): Promise<DiagnosticBundleV1> {
    return invoke<DiagnosticBundleV1>('preview_feedback_report', { input });
  },

  previewOnboardingReport(input: FeedbackReportInput): Promise<unknown> {
    return invoke('preview_onboarding_report', { input });
  },

  async saveReport(input: FeedbackReportInput, discovery?: string): Promise<SavedReport> {
    const archive = input.include_project_file || !!discovery;
    const extension = archive ? 'zip' : 'json';
    const selected = await save({
      title: i18n.t('file_dialogs.save_report_title'),
      defaultPath: defaultReportFilename(input.kind, archive),
      filters: [{
        name: archive
          ? i18n.t('file_dialogs.filter_report_archive')
          : i18n.t('file_dialogs.filter_report_json'),
        extensions: [extension],
      }],
    });

    if (selected === null) {
      throw new Error('Save cancelled');
    }

    return invoke<SavedReport>('save_feedback_report', { input, path: selected, ...(discovery ? { discovery } : {}) });
  },

  submitDiscoveryReport(input: FeedbackReportInput, attachment: string, nonce: string): Promise<SubmitFeedbackResponse> {
    return invoke<SubmitFeedbackResponse>('submit_discovery_report', { input, attachment, nonce, consent: true });
  },

  submitReport(input: FeedbackReportInput): Promise<SubmitFeedbackResponse> {
    return invoke<SubmitFeedbackResponse>('submit_feedback_report', { input });
  },

  revealReport(path: string): Promise<void> {
    return invoke<void>('reveal_feedback_report', { path });
  },

  startProtocolCapture(config: ProtocolCaptureConfig): Promise<ProtocolCaptureStatus> {
    return invoke<ProtocolCaptureStatus>('start_protocol_capture', { config });
  },

  stopProtocolCapture(): Promise<ProtocolCaptureResult> {
    return invoke<ProtocolCaptureResult>('stop_protocol_capture');
  },

  getProtocolCaptureStatus(): Promise<ProtocolCaptureStatus> {
    return invoke<ProtocolCaptureStatus>('get_protocol_capture_status');
  },
};
