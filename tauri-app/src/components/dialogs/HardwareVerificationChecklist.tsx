import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ShieldCheck, TriangleAlert } from '../../icons';
import { DIALOG_TONE, DialogNotice } from '../shared/DialogPrimitives';
import { TextInput } from '../shared/TextInput';
import {
  VERIFICATION_CHECKS,
  VERIFICATION_STATUS_ORDER,
  countRecordedVerificationChecks,
  createInitialVerificationChecklistState,
  formatVerificationChecklistReport,
  hasVerificationChecklistInput,
  type HardwareVerificationChecklistState,
  type VerificationCheckDefinition,
  type VerificationCheckEntry,
  type VerificationCheckId,
  type VerificationCheckStatus,
} from './hardwareVerificationFormat';

export {
  VERIFICATION_CHECKS,
  VERIFICATION_STATUS_ORDER,
  countRecordedVerificationChecks,
  createInitialVerificationChecklistState,
  formatVerificationChecklistReport,
  hasVerificationChecklistInput,
  type HardwareVerificationChecklistState,
  type VerificationCheckDefinition,
  type VerificationCheckEntry,
  type VerificationCheckId,
  type VerificationCheckStatus,
};

const MAX_FIRMWARE_MODS_CHARS = 200;
const MAX_CHECK_NOTE_CHARS = 300;

const STATUS_LABEL_KEY: Record<VerificationCheckStatus, string> = {
  pass: 'dialog.feedback.checklist.status_pass',
  fail: 'dialog.feedback.checklist.status_fail',
  not_run: 'dialog.feedback.checklist.status_not_run',
  na: 'dialog.feedback.checklist.status_na',
};

function statusButtonClassName(status: VerificationCheckStatus, active: boolean): string {
  const base =
    'inline-flex h-6 items-center justify-center rounded-[5px] border px-2 text-[11px] leading-none transition-colors disabled:cursor-not-allowed disabled:opacity-50';
  if (!active) {
    return `${base} border-transparent bg-transparent text-bb-text-muted hover:bg-bb-hover hover:text-bb-text`;
  }
  switch (status) {
    case 'pass':
      return `${base} border-bb-success-border bg-bb-success-bg font-semibold text-bb-success-fg`;
    case 'fail':
      return `${base} border-bb-error-border bg-bb-error-bg font-semibold text-bb-error-fg`;
    case 'not_run':
      return `${base} border-bb-control-border bg-bb-surface-2 font-medium text-bb-text`;
    case 'na':
      return `${base} border-bb-control-border bg-bb-surface-2 font-medium text-bb-text-muted`;
  }
}

export interface HardwareVerificationChecklistProps {
  value: HardwareVerificationChecklistState;
  onChange: (next: HardwareVerificationChecklistState) => void;
  disabled?: boolean;
}

export function HardwareVerificationChecklist({
  value,
  onChange,
  disabled = false,
}: HardwareVerificationChecklistProps) {
  const { t } = useTranslation();
  const [expandedNotes, setExpandedNotes] = useState<Partial<Record<VerificationCheckId, boolean>>>({});

  const recordedCount = countRecordedVerificationChecks(value);
  const totalCount = VERIFICATION_CHECKS.length;

  const updateFirmwareAndMods = (firmwareAndMods: string) => {
    onChange({
      ...value,
      firmwareAndMods,
    });
  };

  const updateCheckStatus = (id: VerificationCheckId, status: VerificationCheckStatus) => {
    onChange({
      ...value,
      checks: {
        ...value.checks,
        [id]: {
          ...value.checks[id],
          status,
        },
      },
    });
  };

  const updateCheckNote = (id: VerificationCheckId, note: string) => {
    onChange({
      ...value,
      checks: {
        ...value.checks,
        [id]: {
          ...value.checks[id],
          note,
        },
      },
    });
  };

  return (
    <section
      data-testid="hardware-verification-checklist"
      className="overflow-hidden rounded-bb-panel border border-bb-border bg-bb-panel"
    >
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-bb-border px-3 py-2">
        <div className="flex items-center gap-2 text-label font-medium text-bb-text">
          <ShieldCheck size={14} className="shrink-0 text-bb-accent" />
          <span>{t('dialog.feedback.checklist.heading')}</span>
        </div>
        <span
          data-testid="checklist-progress"
          className="rounded-bb-control border border-bb-border bg-bb-surface-2 px-2 py-0.5 text-hint font-medium text-bb-text-muted"
        >
          {t('dialog.feedback.checklist.progress', {
            recorded: recordedCount,
            total: totalCount,
          })}
        </span>
      </div>

      <div className="grid gap-2.5 p-3">
        <DialogNotice
          tone={DIALOG_TONE.warning}
          role="none"
          icon={<TriangleAlert size={14} />}
          testId="checklist-safety-notice"
        >
          {t('dialog.feedback.checklist.safety_notice')}
        </DialogNotice>

        <TextInput
          stacked
          label={t('dialog.feedback.checklist.firmware_label')}
          placeholder={t('dialog.feedback.checklist.firmware_placeholder')}
          value={value.firmwareAndMods}
          maxLength={MAX_FIRMWARE_MODS_CHARS}
          disabled={disabled}
          data-testid="checklist-firmware-input"
          onChange={updateFirmwareAndMods}
        />

        <div className="divide-y divide-bb-border overflow-hidden rounded-bb-control border border-bb-border bg-bb-bg/50">
          {VERIFICATION_CHECKS.map((check) => {
            const entry = value.checks[check.id];
            const checkTitle = t(check.titleKey);
            const showNoteInput =
              entry.status === 'fail'
              || entry.status === 'na'
              || entry.note.length > 0
              || Boolean(expandedNotes[check.id]);

            const notePlaceholder =
              entry.status === 'fail'
                ? t('dialog.feedback.checklist.note_placeholder_fail')
                : entry.status === 'na'
                  ? t('dialog.feedback.checklist.note_placeholder_na')
                  : t('dialog.feedback.checklist.note_placeholder_default');

            return (
              <div
                key={check.id}
                data-testid={`checklist-row-${check.id}`}
                className="grid gap-2 px-2.5 py-2"
              >
                <div className="flex flex-wrap items-start justify-between gap-2">
                  <div className="min-w-0 flex-1">
                    <div className="text-label font-medium text-bb-text">
                      {checkTitle}
                    </div>
                    <div className="text-hint text-bb-text-muted">
                      {t(check.hintKey)}
                    </div>
                  </div>
                  <div
                    role="group"
                    aria-label={checkTitle}
                    className="inline-flex shrink-0 items-center gap-0.5 rounded-bb-control border border-bb-border bg-bb-bg p-0.5"
                  >
                    {VERIFICATION_STATUS_ORDER.map((status) => {
                      const active = entry.status === status;
                      return (
                        <button
                          key={status}
                          type="button"
                          aria-pressed={active}
                          disabled={disabled}
                          data-testid={`checklist-${check.id}-${status}`}
                          className={statusButtonClassName(status, active)}
                          onClick={() => updateCheckStatus(check.id, status)}
                        >
                          {t(STATUS_LABEL_KEY[status])}
                        </button>
                      );
                    })}
                  </div>
                </div>

                {showNoteInput ? (
                  <input
                    type="text"
                    value={entry.note}
                    disabled={disabled}
                    maxLength={MAX_CHECK_NOTE_CHARS}
                    placeholder={notePlaceholder}
                    aria-label={t('dialog.feedback.checklist.note_aria_label', { check: checkTitle })}
                    data-testid={`checklist-note-${check.id}`}
                    onChange={(event) => updateCheckNote(check.id, event.target.value)}
                    className="h-7 w-full min-w-0 rounded-bb-control border border-bb-control-border bg-bb-input px-2 text-hint text-bb-text transition-colors hover:border-bb-text-muted disabled:cursor-not-allowed disabled:opacity-50"
                  />
                ) : (
                  <div>
                    <button
                      type="button"
                      disabled={disabled}
                      data-testid={`checklist-add-note-${check.id}`}
                      onClick={() => setExpandedNotes((prev) => ({ ...prev, [check.id]: true }))}
                      className="text-hint text-bb-text-muted underline-offset-2 hover:text-bb-text hover:underline disabled:cursor-not-allowed disabled:opacity-50"
                    >
                      {t('dialog.feedback.checklist.add_note')}
                    </button>
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </div>
    </section>
  );
}
