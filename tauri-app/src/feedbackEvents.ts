import type { FeedbackKind, FeedbackSourceContext } from './types/feedback';

export const FEEDBACK_REPORT_OPEN_EVENT = 'beam-bench-open-feedback-report';
export const MACHINE_PROFILES_OPEN_EVENT = 'beam-bench-open-machine-profiles';

export interface FeedbackReportOpenDetail {
  kind: FeedbackKind;
  presentation?:
    | 'default'
    | 'job_compatibility'
    | 'machine_request'
    | 'machine_test'
    | 'machine_onboarding';
  machineTestController?: 'aliencell_wifi';
  title?: string;
  description?: string;
  notes?: string;
  sourceContext?: FeedbackSourceContext;
}

export function openFeedbackReport(detail: FeedbackReportOpenDetail): void {
  window.dispatchEvent(new CustomEvent<FeedbackReportOpenDetail>(FEEDBACK_REPORT_OPEN_EVENT, { detail }));
}
