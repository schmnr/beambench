export type VerificationCheckId =
  | 'connect_identity'
  | 'zero_power_frame'
  | 'low_power_test_mark'
  | 'pause_resume'
  | 'hardware_stop';

export type VerificationCheckStatus = 'pass' | 'fail' | 'not_run' | 'na';

export interface VerificationCheckDefinition {
  readonly id: VerificationCheckId;
  readonly reportLabel: string;
  readonly titleKey: string;
  readonly hintKey: string;
}

export interface VerificationCheckEntry {
  status: VerificationCheckStatus;
  note: string;
}

export interface HardwareVerificationChecklistState {
  firmwareAndMods: string;
  checks: Record<VerificationCheckId, VerificationCheckEntry>;
}

export const VERIFICATION_STATUS_ORDER: readonly VerificationCheckStatus[] = [
  'pass',
  'fail',
  'not_run',
  'na',
] as const;

export const VERIFICATION_CHECKS: readonly VerificationCheckDefinition[] = [
  {
    id: 'connect_identity',
    reportLabel: 'Connect & identity / status',
    titleKey: 'dialog.feedback.checklist.check_connect_identity_title',
    hintKey: 'dialog.feedback.checklist.check_connect_identity_hint',
  },
  {
    id: 'zero_power_frame',
    reportLabel: 'Zero-power jog & frame',
    titleKey: 'dialog.feedback.checklist.check_zero_power_frame_title',
    hintKey: 'dialog.feedback.checklist.check_zero_power_frame_hint',
  },
  {
    id: 'low_power_test_mark',
    reportLabel: 'Low-power test mark',
    titleKey: 'dialog.feedback.checklist.check_low_power_test_mark_title',
    hintKey: 'dialog.feedback.checklist.check_low_power_test_mark_hint',
  },
  {
    id: 'pause_resume',
    reportLabel: 'Pause & resume',
    titleKey: 'dialog.feedback.checklist.check_pause_resume_title',
    hintKey: 'dialog.feedback.checklist.check_pause_resume_hint',
  },
  {
    id: 'hardware_stop',
    reportLabel: 'Hardware Stop / Cancel',
    titleKey: 'dialog.feedback.checklist.check_hardware_stop_title',
    hintKey: 'dialog.feedback.checklist.check_hardware_stop_hint',
  },
] as const;

// Preserve the checklist IDs so owner reports stay comparable across controllers.
export const ALIENCELL_WIFI_CHECKS: readonly VerificationCheckDefinition[] = [
  {
    id: 'connect_identity',
    reportLabel: 'Wi-Fi connection and status',
    titleKey: 'dialog.feedback.checklist.aliencell_connect',
    hintKey: 'dialog.feedback.checklist.aliencell_connect_hint',
  },
  {
    id: 'zero_power_frame',
    reportLabel: 'Wi-Fi frame placement',
    titleKey: 'dialog.feedback.checklist.aliencell_frame',
    hintKey: 'dialog.feedback.checklist.aliencell_frame_hint',
  },
  {
    id: 'low_power_test_mark',
    reportLabel: 'Job transfer, physical start and mark',
    titleKey: 'dialog.feedback.checklist.aliencell_mark',
    hintKey: 'dialog.feedback.checklist.aliencell_mark_hint',
  },
  {
    id: 'pause_resume',
    reportLabel: 'Pause and resume at the machine',
    titleKey: 'dialog.feedback.checklist.aliencell_pause',
    hintKey: 'dialog.feedback.checklist.aliencell_pause_hint',
  },
  {
    id: 'hardware_stop',
    reportLabel: 'Stop at the machine',
    titleKey: 'dialog.feedback.checklist.aliencell_stop',
    hintKey: 'dialog.feedback.checklist.aliencell_stop_hint',
  },
];

const REPORT_STATUS_TOKEN: Record<VerificationCheckStatus, string> = {
  pass: 'PASS',
  fail: 'FAIL',
  not_run: 'NOT_RUN',
  na: 'N/A',
};

export function createInitialVerificationChecklistState(): HardwareVerificationChecklistState {
  return {
    firmwareAndMods: '',
    checks: {
      connect_identity: { status: 'not_run', note: '' },
      zero_power_frame: { status: 'not_run', note: '' },
      low_power_test_mark: { status: 'not_run', note: '' },
      pause_resume: { status: 'not_run', note: '' },
      hardware_stop: { status: 'not_run', note: '' },
    },
  };
}

export function countRecordedVerificationChecks(
  state: HardwareVerificationChecklistState,
): number {
  return VERIFICATION_CHECKS.reduce(
    (count, check) => (state.checks[check.id].status !== 'not_run' ? count + 1 : count),
    0,
  );
}

export function hasVerificationChecklistInput(
  state: HardwareVerificationChecklistState,
): boolean {
  if (state.firmwareAndMods.trim().length > 0) return true;
  return VERIFICATION_CHECKS.some((check) => {
    const entry = state.checks[check.id];
    return entry.status !== 'not_run' || entry.note.trim().length > 0;
  });
}

function normalizeInlineText(value: string): string {
  return value.trim().replace(/\s+/g, ' ');
}

/**
 * Formats the Hardware Verification Checklist into a deterministic structured
 * Markdown block combined with optional freeform notes.
 *
 * When no checklist state has been entered (`hasVerificationChecklistInput` is
 * `false`), returns `freeformNotes` verbatim so existing freeform-only machine
 * test reports stay byte-for-byte identical.
 */
export function formatVerificationChecklistReport(
  state: HardwareVerificationChecklistState,
  freeformNotes = '',
  checks: readonly VerificationCheckDefinition[] = VERIFICATION_CHECKS,
): string {
  if (!hasVerificationChecklistInput(state)) {
    return freeformNotes;
  }

  const lines: string[] = ['## Hardware Verification Checklist'];
  const firmware = normalizeInlineText(state.firmwareAndMods);
  if (firmware.length > 0) {
    lines.push(`Firmware / modifications: ${firmware}`);
  }

  for (const check of checks) {
    const entry = state.checks[check.id];
    const token = REPORT_STATUS_TOKEN[entry.status];
    const note = normalizeInlineText(entry.note);
    lines.push(
      note.length > 0
        ? `- [${token}] ${check.reportLabel} (${check.id}): ${note}`
        : `- [${token}] ${check.reportLabel} (${check.id})`,
    );
  }

  const trimmedFreeform = freeformNotes.trim();
  if (trimmedFreeform.length > 0) {
    lines.push('', trimmedFreeform);
  }

  return lines.join('\n');
}
