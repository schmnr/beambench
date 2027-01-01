import { draftControls } from '../../commands/dialogControl';
import { PresetMatches } from '../machine/PresetMatches';
import { isUserCancel } from '../../utils/userCancel';
import { useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { wrapBackendError } from '../../i18n/errors';
import { Copy, Eye, EyeOff, FolderOpen, Save, Send } from '../../icons';
import { useTranslation } from 'react-i18next';
import { feedbackService } from '../../services/feedbackService';
import { appService } from '../../services/appService';
import {
  DIAGNOSTIC_BUNDLE_DISCLOSURE_FIELDS,
  MAX_FEEDBACK_DESCRIPTION_CHARS,
  MAX_FEEDBACK_REPLY_TO_EMAIL_CHARS,
  MAX_FEEDBACK_TITLE_CHARS,
  MAX_PROJECT_ATTACHMENT_RAW_BYTES,
  SUBMIT_FEEDBACK_DISCLOSURE_FIELDS,
  type DiagnosticBundleV1,
  type FeedbackKind,
  type FeedbackSourceContext,
  type SavedReport,
  type SubmitFeedbackResponse,
} from '../../types/feedback';
import { useNotificationStore } from '../../stores/notificationStore';
import { ALIENCELL_WIFI_CHECKS, E3_CHECKS, LEF01_CHECKS, TOPWISDOM_CHECKS } from './hardwareVerificationFormat';
import type { FeedbackReportOpenDetail } from '../../feedbackEvents';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DIALOG_TONE, DialogButton, DialogFooter, DialogNotice } from '../shared/DialogPrimitives';
import { Button } from '../shared/Button';
import { TextInput } from '../shared/TextInput';
import { TextArea } from '../shared/TextArea';
import {
  HardwareVerificationChecklist, VERIFICATION_CHECKS, VERIFICATION_STATUS_ORDER, MAX_CHECK_NOTE_CHARS, MAX_FIRMWARE_MODS_CHARS,
  createInitialVerificationChecklistState,
  formatVerificationChecklistReport,
  hasVerificationChecklistInput,
  type HardwareVerificationChecklistState,
} from './HardwareVerificationChecklist';

const PRIVACY_POLICY_URL = 'https://beambench.com/privacy#post-job-feedback';
const TITLE_ID = 'feedback-report-heading';
const FOCUSABLE = 'button:not([disabled]), input:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

export interface FeedbackReportDialogProps {
  kind: FeedbackKind;
  presentation?: FeedbackReportOpenDetail['presentation'];
  machineTestController?: FeedbackReportOpenDetail['machineTestController'];
  title?: string;
  description?: string;
  notes?: string;
  sourceContext?: FeedbackSourceContext;
  onClose: () => void;
}

type SuccessState =
  | { type: 'saved'; report: SavedReport }
  | { type: 'submitted'; report: SubmitFeedbackResponse };
type BusyAction = 'preview' | 'save' | 'submit';

function fieldLabel(field: string): string {
  return field.replace(/_/g, ' ');
}

function byteLabel(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
}

export function FeedbackReportDialog({
  kind,
  presentation = 'default',
  machineTestController,
  title: initialTitle = '',
  description: initialDescription = '',
  notes: initialNotes = '',
  sourceContext,
  onClose,
	}: FeedbackReportDialogProps) {
  const { t } = useTranslation();
  const [title, setTitle] = useState(initialTitle);
  const [description, setDescription] = useState(initialDescription);
  const [notes, setNotes] = useState(initialNotes);
  const [checklist, setChecklist] = useState<HardwareVerificationChecklistState>(
    () => createInitialVerificationChecklistState(),
  );
  const [replyToEmail, setReplyToEmail] = useState('');
  const [includeProjectFile, setIncludeProjectFile] = useState(false);
  const [previewOpen, setPreviewOpen] = useState(false);
  const [preview, setPreview] = useState<DiagnosticBundleV1 | null>(null);
  const [projectSize, setProjectSize] = useState<number | null>(null);
  const [busyAction, setBusyAction] = useState<BusyAction | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [success, setSuccess] = useState<SuccessState | null>(null);
  const previewRequestVersion = useRef(0);
  const titleInputRef = useRef<HTMLInputElement>(null);

  const isJobCompatibility = presentation === 'job_compatibility';
  const isMachineTest = presentation === 'machine_test';
  const aliencellWifi = isMachineTest && machineTestController === 'aliencell_wifi';
  const checks = aliencellWifi ? ALIENCELL_WIFI_CHECKS
    : machineTestController === 'e3_10w' ? E3_CHECKS
    : machineTestController === 'lef01' ? LEF01_CHECKS
    : machineTestController === 'topwisdom' ? TOPWISDOM_CHECKS
    : VERIFICATION_CHECKS;
  const isMachineReport = presentation === 'machine_request' || isMachineTest;

  const doneRef = useRef<HTMLButtonElement>(null);
  const requiresDescription = kind === 'bug' || kind === 'crash';
  const requiresConnectionNote = kind === 'connectivity' && !isJobCompatibility;
  const busy = busyAction !== null;
  const projectTooLarge = projectSize !== null && projectSize > MAX_PROJECT_ATTACHMENT_RAW_BYTES;
  const hasChecklistInput = useMemo(
    () => isMachineTest && hasVerificationChecklistInput(checklist, checks),
    [checklist, checks, isMachineTest],
  );
  const composedNotes = useMemo(
    () => (isMachineTest ? formatVerificationChecklistReport(checklist, notes, checks) : notes),
    [checklist, checks, isMachineTest, notes],
  );

  const input = useMemo(() => ({
    kind,
    title: title.trim() || null,
    description: description.trim() || null,
    notes: composedNotes.trim() || null,
    reply_to_email: replyToEmail.trim() || null,
    include_project_file: isJobCompatibility || isMachineReport ? false : includeProjectFile,
    source_context: sourceContext ?? null,
  }), [composedNotes, description, includeProjectFile, isJobCompatibility, isMachineReport, kind, replyToEmail, sourceContext, title]);

  useEffect(() => {
    previewRequestVersion.current += 1;
    setPreview(null);
    setPreviewOpen(false);
  }, [input]);

  useEffect(() => {
    if (isMachineReport) return;
    let cancelled = false;
    const probe = {
      ...input,
      description: input.description || (requiresDescription ? t('dialog.feedback.draft_report') : null),
      include_project_file: false,
    };
    void feedbackService.previewReport(probe).then((bundle) => {
      if (!cancelled) {
        setProjectSize(bundle.project_metadata?.size_bytes ?? null);
      }
    }).catch(() => {
      if (!cancelled) setProjectSize(null);
    });
    return () => { cancelled = true; };
  }, [input, isMachineReport, requiresDescription, t]);

  const validationMessage = (requireSubmissionContext = true): string | null => {
    if (requireSubmissionContext && isMachineReport && title.trim().length === 0) {
      return t('dialog.feedback.validation_machine_model_required');
    }
    if (requiresDescription && description.trim().length === 0) {
      return t('dialog.feedback.validation_description_required');
    }
    if (requireSubmissionContext && requiresConnectionNote && composedNotes.trim().length === 0) {
      return t(isMachineReport
        ? 'dialog.feedback.validation_machine_details_required'
        : 'dialog.feedback.validation_connection_note_required');
    }
    if (title.length > MAX_FEEDBACK_TITLE_CHARS) {
      return t('dialog.feedback.validation_title_max', { max: MAX_FEEDBACK_TITLE_CHARS });
    }
    if (description.length > MAX_FEEDBACK_DESCRIPTION_CHARS) {
      return t('dialog.feedback.validation_description_max', { max: MAX_FEEDBACK_DESCRIPTION_CHARS });
    }
    if (composedNotes.length > MAX_FEEDBACK_DESCRIPTION_CHARS) {
      return t('dialog.feedback.validation_note_max', { max: MAX_FEEDBACK_DESCRIPTION_CHARS });
    }
    if (replyToEmail.length > MAX_FEEDBACK_REPLY_TO_EMAIL_CHARS) {
      return t('dialog.feedback.validation_reply_to_max', { max: MAX_FEEDBACK_REPLY_TO_EMAIL_CHARS });
    }
    if (includeProjectFile && projectTooLarge && projectSize !== null) {
      return t('dialog.feedback.validation_project_too_large', {
        size: byteLabel(projectSize),
        limit: byteLabel(MAX_PROJECT_ATTACHMENT_RAW_BYTES),
      });
    }
    return null;
  };

  const ensureValid = (requireSubmissionContext = true): boolean => {
    const message = validationMessage(requireSubmissionContext);
    if (message) {
      setError(message);
      return false;
    }
    return true;
  };

  const loadPreview = async () => {
    if (busy) return;
    setError(null);
    // Users may inspect the privacy preview before they have written the
    // controller details required to save or submit the report.
    setPreview(null);
    setPreviewOpen(false);
    if (!ensureValid(false)) return;
    setBusyAction('preview');
    const requestVersion = previewRequestVersion.current;
    try {
      const bundle = await feedbackService.previewReport(input);
      if (previewRequestVersion.current === requestVersion) {
        setPreview(bundle);
        setPreviewOpen(true);
      }
    } catch (previewError) {
      setError(wrapBackendError(String(previewError)));
    } finally {
      setBusyAction(null);
    }
  };

  const saveReport = async () => {
    setError(null);
    if (!ensureValid()) return;
    setBusyAction('save');
    try {
      const report = await feedbackService.saveReport(input);
      setSuccess({ type: 'saved', report });
    } catch (saveError) {
      if (!isUserCancel(saveError)) {
        setError(wrapBackendError(String(saveError)));
      }
    } finally {
      setBusyAction(null);
    }
  };

  const submitReport = async () => {
    setError(null);
    if (!ensureValid()) return;
    setBusyAction('submit');
    try {
      const report = await feedbackService.submitReport(input);
      setSuccess({ type: 'submitted', report });
    } catch (submitError) {
      setError(wrapBackendError(String(submitError)));
    } finally {
      setBusyAction(null);
    }
  };

  const notifyError = (reportError: unknown) => {
    useNotificationStore.getState().push(wrapBackendError(String(reportError)), 'error');
  };

  const formTitle = isMachineReport
    ? t(presentation === 'machine_request'
      ? 'dialog.feedback.title_machine_request'
      : 'dialog.feedback.title_machine_test')
    : isJobCompatibility
      ? t('dialog.feedback.title_job_compatibility')
      : kind === 'connectivity'
        ? t('dialog.feedback.title_connectivity')
        : t('dialog.feedback.title_bug');

  const frameTitle = success?.type === 'saved'
    ? t('dialog.feedback.report_saved')
    : success?.type === 'submitted'
      ? t('dialog.feedback.report_submitted')
      : formTitle;

  const footer = success?.type === 'saved' ? (
    <DialogFooter>
      <DialogButton
        tone={DIALOG_TONE.secondary}
        icon={<FolderOpen size={14} />}
        onClick={() => { void feedbackService.revealReport(success.report.path); }}
      >
        {t('dialog.feedback.reveal')}
      </DialogButton>
      <DialogButton ref={doneRef} tone={DIALOG_TONE.primary} onClick={onClose}>
        {t('dialog.feedback.done')}
      </DialogButton>
    </DialogFooter>
  ) : success?.type === 'submitted' ? (
    <DialogFooter>
      <DialogButton
        tone={DIALOG_TONE.secondary}
        icon={<Copy size={14} />}
        onClick={() => {
          void navigator.clipboard?.writeText(success.report.report_id);
        }}
      >
        {t('dialog.feedback.copy')}
      </DialogButton>
      <DialogButton ref={doneRef} tone={DIALOG_TONE.primary} onClick={onClose}>
        {t('dialog.feedback.done')}
      </DialogButton>
    </DialogFooter>
  ) : (
    <>
      {(error || busyAction) && (
        <div className="space-y-2 px-[18px] pt-3">
          {error && (
            <DialogNotice tone={DIALOG_TONE.error} role="alert">
              {error}
            </DialogNotice>
          )}
          {busyAction && (
            <DialogNotice tone={DIALOG_TONE.info}>
              {busyAction === 'submit'
                ? t('dialog.feedback.submitting_report')
                : busyAction === 'save'
                  ? t('dialog.feedback.saving_report')
                  : t('dialog.feedback.building_preview')}
            </DialogNotice>
          )}
        </div>
      )}
      <DialogFooter>
        <DialogButton tone={DIALOG_TONE.secondary} onClick={onClose}>
          {t('common.cancel')}
        </DialogButton>
        <DialogButton
          tone={DIALOG_TONE.secondary}
          disabled={busy}
          icon={<Save size={14} />}
          onClick={() => { void saveReport().catch(notifyError); }}
        >
          {busyAction === 'save' ? t('dialog.feedback.saving') : t('dialog.feedback.save_report_to_file')}
        </DialogButton>
        <DialogButton
          tone={DIALOG_TONE.primary}
          disabled={busy}
          icon={<Send size={14} />}
          onClick={() => { void submitReport().catch(notifyError); }}
        >
          {busyAction === 'submit' ? t('dialog.feedback.submitting') : kind === 'connectivity' ? t('dialog.feedback.send_to_beam_bench') : t('dialog.feedback.submit')}
        </DialogButton>
      </DialogFooter>
    </>
  );

  const content = success?.type === 'saved' ? (
    <div className="min-h-0 flex-1 overflow-y-auto px-[18px] py-3">
      <div className="break-all rounded-bb-control border border-bb-border bg-bb-bg p-3 font-mono text-label text-bb-text">
        {success.report.path}
      </div>
    </div>
  ) : success?.type === 'submitted' ? (
    <div className="min-h-0 flex-1 space-y-3 overflow-y-auto px-[18px] py-3 text-label text-bb-text">
      <p>{t('dialog.feedback.report_id_intro')}</p>
      <div className="break-all rounded-bb-control border border-bb-border bg-bb-bg p-3 font-mono text-readout font-semibold">
        {success.report.report_id}
      </div>
      <p className="text-hint text-bb-text-muted">
        {t('dialog.feedback.report_id_help')}
      </p>
    </div>
  ) : (
    <div className="min-h-0 flex-1 overflow-y-auto px-[18px] py-3">
      <div className="grid gap-3">
        {isMachineReport && (
          <DialogNotice role="none">
            {t(aliencellWifi
              ? 'dialog.feedback.aliencell_test_help'
              : presentation === 'machine_request'
                ? 'dialog.feedback.machine_request_help'
                : machineTestController ? 'presetChecks.testHelp' : 'dialog.feedback.machine_test_help')}
          </DialogNotice>
        )}
        {isJobCompatibility && (
          <DialogNotice role="none">
            <p>{t('dialog.feedback.job_compatibility_help')}</p>
            <div className="mt-2">
              <Button
                tone="quiet"
                onClick={() => {
                  void appService.openExternalUrl(PRIVACY_POLICY_URL).catch(notifyError);
                }}
              >
                {t('dialog.feedback.privacy_policy')}
              </Button>
            </div>
          </DialogNotice>
        )}
        <TextInput
          stacked
          label={t(isMachineReport
            ? 'dialog.feedback.field_machine_model'
            : 'dialog.feedback.field_title')}
          value={title}
          required={isMachineReport}
          inputRef={titleInputRef}
          maxLength={MAX_FEEDBACK_TITLE_CHARS}
          onChange={setTitle}
        />
        {presentation === 'machine_request' && <PresetMatches query={title} />}

        {isMachineTest && (
          <HardwareVerificationChecklist
            checks={checks}
            value={checklist}
            onChange={setChecklist}
            disabled={busy}
          />
        )}

        <TextArea
          label={isMachineReport
            ? t(presentation === 'machine_request'
              ? 'dialog.feedback.field_machine_request'
              : 'dialog.feedback.field_machine_test')
            : isJobCompatibility
              ? t('dialog.feedback.field_optional_comment')
              : kind === 'connectivity'
                ? t('dialog.feedback.field_connection_details')
                : t('dialog.feedback.field_description')}
          value={kind === 'connectivity' ? notes : description}
          maxLength={MAX_FEEDBACK_DESCRIPTION_CHARS}
          required={requiresDescription || (requiresConnectionNote && !hasChecklistInput)}
          rows={isMachineTest ? 4 : 5}
          onChange={(value) => {
            if (kind === 'connectivity') setNotes(value);
            else setDescription(value);
          }}
        />

        <TextInput
          stacked
          label={t(isMachineReport
            ? 'dialog.feedback.field_optional_reply_to'
            : 'dialog.feedback.field_reply_to')}
          value={replyToEmail}
          maxLength={MAX_FEEDBACK_REPLY_TO_EMAIL_CHARS}
          onChange={setReplyToEmail}
        />

        {!isJobCompatibility && !isMachineReport && (
          <label className={`flex items-start gap-2 rounded-bb-control border border-bb-border bg-bb-bg/50 p-2 text-label ${projectTooLarge ? 'text-bb-text-muted' : 'text-bb-text'}`}>
            <input type="checkbox" className="mt-0.5" checked={includeProjectFile} disabled={projectTooLarge}
              onChange={(event) => setIncludeProjectFile(event.target.checked)}
            />
            <span>
              {t('dialog.feedback.include_project_file')}
              <span className="block text-hint text-bb-text-muted">
                {projectTooLarge && projectSize !== null
                  ? t('dialog.feedback.validation_project_too_large', {
                      size: byteLabel(projectSize),
                      limit: byteLabel(MAX_PROJECT_ATTACHMENT_RAW_BYTES),
                    })
                  : t('dialog.feedback.include_project_file_help')}
              </span>
            </span>
          </label>
        )}

        <section className="overflow-hidden rounded-bb-panel border border-bb-border">
          <DialogButton
            tone={DIALOG_TONE.quiet}
            disabled={busy}
            className="w-full justify-between"
            onClick={() => {
              if (previewOpen) setPreviewOpen(false);
              else void loadPreview();
            }}
          >
            <span>{t('dialog.feedback.what_gets_sent')}</span>
            {previewOpen ? <EyeOff size={14} /> : <Eye size={14} />}
          </DialogButton>
          {(!isMachineReport || previewOpen) && (
            <div className="border-t border-bb-border px-3 py-2 text-hint text-bb-text-muted">
              {!isMachineReport && (
                <div className="grid grid-cols-2 gap-x-4 gap-y-1">
                  {[...SUBMIT_FEEDBACK_DISCLOSURE_FIELDS, ...DIAGNOSTIC_BUNDLE_DISCLOSURE_FIELDS.map((field) => `bundle.${field}`)]
                    .map((field) => <div key={field}>{fieldLabel(field)}</div>)}
                </div>
              )}
              {previewOpen && (
                <pre className="mt-3 max-h-64 overflow-auto rounded-bb-control bg-bb-bg p-3 text-hint text-bb-text">
                  {preview ? JSON.stringify(preview, null, 2) : t('dialog.feedback.loading')}
                </pre>
              )}
            </div>
          )}
        </section>
      </div>
    </div>
  );

  const checkFields: Record<string, string> = {};
  const checkChanges: Record<string, (v: string) => void> = {};
  const checkChoices: Record<string, readonly string[]> = {};
  if (isMachineTest) {
    checkFields.firmwareAndMods = '';
    checkChanges.firmwareAndMods = value => setChecklist(prev => ({ ...prev, firmwareAndMods: value.slice(0, MAX_FIRMWARE_MODS_CHARS) }));
    for (const { id } of checks) {
      const statusKey = id + '.status';
      const noteKey = id + '.note';
      checkFields[statusKey] = checklist.checks[id].status;
      checkFields[noteKey] = '';
      checkChoices[statusKey] = VERIFICATION_STATUS_ORDER;
      checkChanges[statusKey] = value => {
        const status = VERIFICATION_STATUS_ORDER.find(s => s === value);
        if (!status) throw new Error('Unknown check status.');
        setChecklist(prev => ({ ...prev, checks: { ...prev.checks, [id]: { ...prev.checks[id], status } } }));
      };
      checkChanges[noteKey] = value => setChecklist(prev => ({ ...prev, checks: {
        ...prev.checks, [id]: { ...prev.checks[id], note: value.slice(0, MAX_CHECK_NOTE_CHARS) },
      } }));
    }
  }
  const compact = success !== null;
  // The saved and sent windows open on Done. The form has always opened on the
  // machine model field for a machine report and on its first control (Close)
  // otherwise.
  const initialFocus = (dialog: HTMLElement) =>
    compact
      ? doneRef.current
      : isMachineReport && titleInputRef.current
        ? titleInputRef.current
        : dialog.querySelector<HTMLElement>(FOCUSABLE);
  return createPortal(
    <MovableResizableDialogFrame
      agentControls={{
        ...draftControls(
          { ...checkFields, kind, presentation, busy, error, success: success?.type, report: success?.report,
            titleLength: title.length, descriptionLength: description.length, notesLength: notes.length,
            hasReplyAddress: !!replyToEmail, previewReady: !!preview, title: '', description: '', notes: '', replyToEmail: '',
            includeProjectFile, projectTooLarge, previewOpen },
          busy || success ? {} : {
            ...checkChanges, title: setTitle, description: setDescription, notes: setNotes, replyToEmail: setReplyToEmail,
            includeProjectFile: isJobCompatibility || isMachineReport || projectTooLarge ? undefined : setIncludeProjectFile,
          }, undefined, checkChoices),
        actions: busy || success ? {} : {
          review: loadPreview, hide_review: previewOpen ? () => setPreviewOpen(false) : undefined,
          save: saveReport, submit: submitReport,
        },
      }}
      // The saved and sent screens open as their own smaller window, as they did before.
      key={success?.type ?? 'form'}
      title={frameTitle}
      titleId={TITLE_ID}
      testId="feedback-report-dialog"
      rememberFrame={!compact}
      initialWidth={compact ? 520 : 680}
      initialHeight={compact ? 280 : 640}
      minWidth={compact ? 380 : 440}
      minHeight={compact ? 220 : 360}
      onRequestClose={onClose}
      closeOnEscape={false}
      initialFocus={initialFocus}
      zIndexClassName="z-[9800]"
      footer={footer}
    >
      {content}
    </MovableResizableDialogFrame>,
    document.body,
  );
}
