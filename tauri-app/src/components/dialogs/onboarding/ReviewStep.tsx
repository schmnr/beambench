import { canProbeSerial } from '../../../services/onboardingNews';
import { PrivateArchive } from './PrivateArchive';
import { PresetMatches, type SetupHandler } from '../../machine/PresetMatches';
import { ReportQuestion } from './ReportQuestion';
import { TextArea } from '../../shared/TextArea';
import { TextInput } from '../../shared/TextInput';
import { invoke } from '../../../services/invoke';
import { plan, traceStats } from '../../../services/laserEvidenceAnalysis';
import { useDriverBundle } from './DriverBundle';
import { ownerSpecs, supportReport, type Evidence } from '../../../services/laserEvidence';
import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Eye, EyeOff, Save, Send } from '../../../icons';
import { Button } from '../../shared/Button';
import { DIALOG_TONE, DialogButton } from '../../shared/DialogPrimitives';
import { feedbackService } from '../../../services/feedbackService';
import { onboardingService } from '../../../services/onboardingService';
import { useReportDossier, useOnboardingStore } from '../../../stores/onboardingStore';
import { isUserCancel } from '../../../utils/userCancel';
import type { FeedbackReportInput } from '../../../types/feedback';

export function ReviewStep({ setup }: { setup?: SetupHandler }) {
  const { t } = useTranslation();
  const problem = useOnboardingStore(s => s.problem);
  const scanOutcome = useOnboardingStore(s => s.scanOutcome);
  const counts = useOnboardingStore(s => s.emptyScan);
  const shareCounts = useOnboardingStore(s => s.shareCounts);
  const retryScan = useOnboardingStore(s => s.retryScan);
  const triage = useOnboardingStore((s) => s.triage);
  const dossier = useReportDossier();
  const replyToEmail = useOnboardingStore((s) => s.replyToEmail);
  const networkOnly = useOnboardingStore((s) => s.networkOnly);
  const goToStep = useOnboardingStore((s) => s.goToStep);
  const markSent = useOnboardingStore((s) => s.markSent);
  const setError = useOnboardingStore((s) => s.setError);
  const galvoSource = useOnboardingStore((s) => s.galvoReview);
  const galvoReview = galvoSource !== null;
  const fingerprintOverride = useOnboardingStore((s) => s.fingerprintOverride);

  const evidence = useOnboardingStore((s) => s.evidence);
  const manual = useOnboardingStore((s) => s.manual);
  const advanced = useOnboardingStore((s) => s.advancedCapture);
  const updateDossier = useOnboardingStore((s) => s.updateDossier);
  const [details, setDetails] = useState<unknown>(null);
  const [shareDetails, setShareDetails] = useState(false);
  const [busyAction, setBusyAction] = useState<'preview' | 'save' | 'submit' | 'details' | null>(null);
  const { controls, selected, withSessions, saving, include } = useDriverBundle(busyAction !== null);
  const attachment = useMemo(() => {
    if (!selected && !shareDetails) return null;
    return JSON.stringify({ ...(selected ?? { schema: 'beam-bench-transfers-v1', recordings: [] }),
      diagnostics: shareDetails ? details : undefined });
  }, [selected, shareDetails, details]);
  const packet = useMemo(() => supportReport({
    ...evidence,
    idle: include.includes('idle') ? evidence.idle : undefined,
    connect: include.includes('connect') ? evidence.connect : undefined,
  }, triage, networkOnly), [evidence, triage, networkOnly, include]);
  const findings = useMemo(() => plan(evidence, dossier, triage, packet.transport), [evidence, dossier, triage, packet.transport]);
  const completed = evidence.recordingId !== 'bsl-passive-status-v1' ||
    (evidence.build?.trim() && evidence.validation && (
      findings.traces.some((r) => r.offlineCheck && r.statusRequests >= 2 && selected?.recordings.some(c => c.action === r.action))
      || (withSessions && evidence.sessions?.some(({trace}) => trace.offlineCheck && traceStats(trace.frames ?? []).statusRequests >= 2))
    ));
  const hasEvidence = Object.entries(evidence).some(([key, value]) =>
    key === 'ownerSpecs' ? Boolean(ownerSpecs(value as Evidence['ownerSpecs'])) : Boolean(value),
  );
  const canIdentify = !manual && !galvoReview && !networkOnly && !advanced && !hasEvidence &&
    triage && !triage.probe_transcript.length && canProbeSerial(triage);
  const canRetryScan = (manual || (galvoReview && !fingerprintOverride)) && !hasEvidence;
  const hasTrace = Boolean(packet.idle || packet.connect || (withSessions && evidence.sessions?.length));
  const needsConsent = !!selected || hasTrace;
  const [approval, approve] = useState<unknown>(null);
  const consentKey = useMemo(() => ({selected, packet}), [selected, packet]);
  const approved = approval === consentKey;
  const invalidName = galvoReview && (!dossier.brand_and_model.trim() ||
    dossier.brand_and_model.trim() === t('dialog.device_settings.bsl_setup_default_name'));
  const [previewOpen, setPreviewOpen] = useState(false);
  const [preview, setPreview] = useState<unknown>(null);

  const notesSummary = useMemo(() => {
    const parts: string[] = [];
    if (dossier.laser_sources.trim()) parts.push(`Sources: ${dossier.laser_sources.trim()}`);
    parts.push(`Motion: ${dossier.motion_kind}`);
    if (dossier.workspace_mm) {
      parts.push(`Work area: ${dossier.workspace_mm[0]} x ${dossier.workspace_mm[1]} mm`);
    }
    if (networkOnly) parts.push('Connection: Wi-Fi or network cable');
    if (dossier.manual_url?.trim()) parts.push(`Manual: ${dossier.manual_url.trim()}`);
    if (dossier.willing_to_test) parts.push('Willing to test new versions: yes');
    if (dossier.notes.trim()) parts.push(dossier.notes.trim());
    return parts.join('\n') || dossier.brand_and_model.trim();
  }, [dossier, networkOnly]);

  const description = useMemo(() => {
    if (!manual && !problem && !hasEvidence && !triage?.probe_transcript.length) return null;
    if (galvoSource) return JSON.stringify({ schema: packet.schema, setup: galvoSource, problem });
    const emptyScan = manual && counts && shareCounts && scanOutcome === 'no_device_detected'
      ? { usbBefore: counts.usb_before, usbAfter: counts.usb_after, serialBefore: counts.serial_before,
          serialAfter: counts.serial_after, usbSerialAfter: counts.usb_serial_after }
      : undefined;
    const report = { ...packet, emptyScan, problem: problem || undefined, scan: scanOutcome ??
      (networkOnly ? 'network' : packet.scan) };
    const summary = JSON.stringify(report, (key, value) => selected && key === 'prefixHex' ? undefined : value);
    if (summary.length <= 10_000) return summary;
    const compact = JSON.stringify(report, (key, value) =>
      ['samples', 'priorComparison', 'featureFeedback'].includes(key) ? undefined : value);
    return compact.length <= 10_000 ? compact : JSON.stringify({ schema: packet.schema, transport: packet.transport, scan: report.scan, emptyScan, serialChecks: packet.serialChecks,
      serialOpenFailures: packet.serialOpenFailures, serialSilent: packet.serialSilent,
      serialResponses: packet.serialResponses, problem: report.problem, truncated: true });
  }, [manual, hasEvidence, packet, selected, problem, scanOutcome, galvoSource, networkOnly, shareCounts, counts, triage]);

  const reportInput = useMemo<FeedbackReportInput>(
    () => ({
      kind: 'connectivity',
      title: dossier.brand_and_model.trim(),
      description,
      notes: notesSummary,
      reply_to_email: replyToEmail.trim() || null,
      include_project_file: false,
      source_context: {
        source: 'laser_onboarding',
        feature: 'machine_onboarding',
      },
    }),
    [dossier.brand_and_model, notesSummary, replyToEmail, description],
  );

  const session = useOnboardingStore((s) => s.session);
  const isCurrent = () => useOnboardingStore.getState().session === session;

  const handleTogglePreview = async () => {
    if (previewOpen) {
      setPreviewOpen(false);
      return;
    }
    setBusyAction('preview');
    setError(null);
    try {
      if (galvoReview) await onboardingService.stageDossier(dossier);
      const request = await feedbackService.previewOnboardingReport(reportInput);
      if (!isCurrent()) return;
      setPreview(request);
      setPreviewOpen(true);
    } catch (err) {
      if (isCurrent()) setError(String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const [nonce] = useState(() => Array.from(crypto.getRandomValues(new Uint8Array(32)),
    (byte) => byte.toString(16).padStart(2, '0')).join(''));
  const deliver = async (action: 'save' | 'submit') => {
    if (busyAction || saving || invalidName || useOnboardingStore.getState().delivering || (needsConsent && !approved)) return;
    setBusyAction(action);
    useOnboardingStore.setState({ delivering: true, error: null });
    try {
      if (galvoReview) await onboardingService.stageDossier(dossier);
      if (!isCurrent()) return;
      const receipt = attachment && action === 'submit'
        ? { reportId: (await feedbackService.submitDiscoveryReport(reportInput, attachment, nonce)).report_id, withBundle: true }
        : action === 'submit'
        ? { reportId: (await feedbackService.submitReport(reportInput)).report_id }
        : { savedPath: (await feedbackService.saveReport(reportInput, attachment ?? undefined)).path };
      if (!isCurrent()) return;
      // A subsequent local write failure must never invite a second submission.
      markSent({ ...receipt, remembered: false });
      // A galvo review, or a resumed request, is about a laser already
      // remembered: a scan alone cannot tell lasers with one board apart.
      const fingerprint = fingerprintOverride ?? triage?.fingerprint;
      if (fingerprint) {
        try {
          const reportId = action === 'submit' && 'reportId' in receipt ? receipt.reportId : undefined;
          if (action === 'submit' && hasTrace && completed && evidence.recordingId) {
            await onboardingService.rememberLaser(fingerprint, dossier, true, evidence.recordingId, reportId);
          } else if (reportId) {
            await onboardingService.rememberLaser(fingerprint, dossier, true, undefined, reportId);
          } else {
            await onboardingService.rememberLaser(fingerprint, dossier, action === 'submit');
          }
          if (isCurrent()) useOnboardingStore.setState({ remembered: true });
        } catch {
          if (isCurrent()) setError(t('dialog.onboarding.remember_failed'));
        }
      }
    } catch (err) {
      if (isCurrent() && !isUserCancel(err)) setError(String(err));
    } finally {
      if (isCurrent()) useOnboardingStore.setState({ delivering: false });
      setBusyAction(null);
    }
  };

  const loadDetails = async () => {
    setBusyAction('details');
    try {
      const value = await invoke<unknown>('onboarding_discovery_details');
      if (isCurrent()) setDetails(value);
    } catch (err) {
      if (isCurrent()) setError(String(err));
    } finally { setBusyAction(null); }
  };
  const handleSave = () => void deliver('save');
  const handleSubmit = () => void deliver('submit');

  function reportSummary() {
    if (galvoSource === 'jcz') {
      return fingerprintOverride
        ? t('dialog.onboarding.review_jcz_usb_included')
        : t('dialog.onboarding.review_jcz_no_usb');
    }
    if (galvoSource === 'bsl') return t('dialog.onboarding.review_galvo_setup_included');
    if (scanOutcome) return t(`dialog.onboarding.${scanOutcome}`);
    if (manual) return t('dialog.onboarding.evidence.manualSummary');
    if (networkOnly) return t('dialog.onboarding.review_network_only');
    const diff = triage?.diff;
    const count = diff
      ? diff.usb_devices.length + diff.serial_ports.length + diff.cameras.length + diff.network_interfaces.length
      : 0;
    return t('dialog.onboarding.review_devices_count', { count });
  }

  return (
    <div className="space-y-4" data-testid="onboarding-review-step">
      <div className="space-y-1.5 rounded-bb-control border border-bb-border bg-bb-bg p-3 text-label text-bb-text">
        {galvoReview ? <>
          <TextInput label={t('dialog.onboarding.field_brand_model')} value={dossier.brand_and_model}
            maxLength={200} disabled={!!busyAction} onChange={brand_and_model => { updateDossier({brand_and_model}); setPreviewOpen(false); }} />
          {invalidName && <p className="text-hint text-bb-warning-fg">{t('dialog.onboarding.validation_model_required')}</p>}
          <PresetMatches query={dossier.brand_and_model} setup={setup} galvo disabled={!!busyAction} />
          <ReportQuestion disabled={!!busyAction} onChange={() => setPreviewOpen(false)} />
          <TextArea label={t('dialog.onboarding.field_notes')} value={dossier.notes} rows={3} maxLength={8000}
            disabled={!!busyAction} onChange={notes => { updateDossier({notes}); setPreviewOpen(false); }} />
        </> : <div className="font-semibold">{dossier.brand_and_model}</div>}
        {!galvoReview && problem && <ReportQuestion readOnly />}
        {setup && manual && !galvoReview && problem === 'preset' && !advanced && canRetryScan && (
          <PresetMatches query={dossier.brand_and_model} setup={setup}
            galvo={dossier.motion_kind === 'galvo'} disabled={!!busyAction || saving} />
        )}
        <div className="text-bb-text-muted">{reportSummary()}</div>
        {manual && counts && scanOutcome === 'no_device_detected' && (
          <label className="flex items-start gap-2 text-hint text-bb-text-muted">
            <input type="checkbox" checked={shareCounts} disabled={!!busyAction || saving}
              data-testid="review-share-counts" onChange={event => {
                useOnboardingStore.setState({ shareCounts: event.target.checked });
                setPreviewOpen(false);
              }} />
            {t('dialog.onboarding.share_counts', {
              usb: `${counts.usb_before} → ${counts.usb_after}`,
              serial: `${counts.serial_before} → ${counts.serial_after}`,
              identified: counts.usb_serial_after,
            })}
          </label>
        )}
        {dossier.laser_sources && <p>{dossier.laser_sources}</p>}
        {packet.transport !== 'other' && !galvoReview && !networkOnly &&
          <p>{t(`dialog.onboarding.evidence.${packet.transport}`)}</p>}
        {dossier.motion_kind !== 'unknown' && <p>{t(`dialog.onboarding.motion_${dossier.motion_kind}`)}</p>}
        {triage && <p>{triage.tier === 'known_protocol' ? t('dialog.onboarding.found_known')
          : t('controller_choice.unknown_controller')}</p>}
        {canIdentify && (
          <div className="flex flex-wrap items-center gap-2">
            <span>{t('dialog.onboarding.choose_laser_port')}</span>
            <Button disabled={!!busyAction || saving} onClick={() => goToStep('found')}
              data-testid="review-identify-controller">{t('dialog.onboarding.title_found')}</Button>
          </div>
        )}
        {canRetryScan && (
          <Button disabled={!!busyAction || saving} onClick={retryScan}>{t('dialog.onboarding.title_scan')}</Button>
        )}
        {dossier.willing_to_test && !replyToEmail.trim() &&
          <p className="text-hint text-bb-warning-fg">{t('dialog.onboarding.email_hint')}</p>}
        {!dossier.willing_to_test && !replyToEmail.trim() && (dossier.motion_kind === 'galvo' || evidence.captureMode === 'followup') &&
          <p className="text-hint text-bb-text-muted" data-testid="review-optional-email-note">{t('dialog.onboarding.checklist.review_email_optional')}</p>}
        {hasTrace && (
          <p className="text-hint text-bb-text-muted" data-testid="review-traffic-vs-verified">
            {t('dialog.onboarding.checklist.traffic_vs_verified_note')}
          </p>
        )}
        {triage && triage.probe_transcript.length > 0 && (
          <div className="text-bb-text-muted">
            {t('dialog.onboarding.review_probe_included', {
              count: triage.probe_transcript.length,
            })}
          </div>
        )}
        {triage && <div className="text-bb-text-muted">
          {t('dialog.onboarding.review_diff_only_note')}
        </div>}
      </div>

      {!galvoReview && advanced && <details className="space-y-2 text-label text-bb-text">
        <summary className="cursor-pointer">{t('dialog.onboarding.evidence.developer')}</summary>
        <ul>{findings.next.map((k) => <li key={k}>{t('dialog.onboarding.evidence.need_' + k)}</li>)}</ul>
        {!findings.next.length && <p>{t('dialog.onboarding.evidence.allCollected')}</p>}
        <pre className="max-h-48 overflow-auto text-hint">{JSON.stringify(findings, null, 2)}</pre>
      </details>}
      {!completed && <p>{t('dialog.onboarding.evidence.candidateMissing')}</p>}
      <PrivateArchive disabled={!!busyAction || saving} />
      {!galvoReview && controls}
      {!galvoReview && triage && (triage.diff.usb_devices.length === 1 || triage.probe_transcript.some(s => s.reply_hex)) &&
        <div className="space-y-2">
          {!details ? <Button disabled={!!busyAction} busy={busyAction === 'details'} onClick={() => void loadDetails()}>
            {t('dialog.onboarding.evidence.previewDetails')}
          </Button> : <>
            <pre className="max-h-40 overflow-auto text-hint">{JSON.stringify(details, null, 2)}</pre>
            <label><input type="checkbox" checked={shareDetails} disabled={!!busyAction}
              onChange={ev => setShareDetails(ev.target.checked)} /> {t('dialog.onboarding.evidence.shareDetails')}</label>
          </>}
        </div>}
      {!galvoReview && (advanced || needsConsent) && <div className="space-y-2 rounded-bb-control border border-bb-border p-3 text-label text-bb-text">
        {advanced && <>
        <strong>{t('dialog.onboarding.evidence.reportName')}</strong>
        <p>{t('dialog.onboarding.evidence.validationNote')}</p>
        <strong>{t('dialog.onboarding.evidence.coverage')}</strong>
        <p>{packet.missing.length ? t('dialog.onboarding.evidence.gaps', { gaps: packet.missing.join(', ') })
          : t('dialog.onboarding.evidence.unverified')}</p>
        </>}
        {needsConsent && (
          <>
            {selected ? <p>{t('dialog.onboarding.evidence.fullReady')}</p> : <>
            <p>{t('dialog.onboarding.evidence.reviewHint')}</p>
            <pre className="max-h-44 overflow-auto whitespace-pre-wrap break-all bg-bb-bg p-2 font-mono text-hint">
              {JSON.stringify({ idle: packet.idle, connect: packet.connect }, null, 2)}
            </pre></>}
            <label className="flex items-start gap-2">
              <input type="checkbox" checked={approved} disabled={busyAction !== null}
                onChange={(e) => approve(e.target.checked ? consentKey : null)} />
              {t('dialog.onboarding.evidence.approve')}
            </label>
          </>
        )}
      </div>}

      <section className="overflow-hidden rounded-bb-panel border border-bb-border">
        <DialogButton
          tone={DIALOG_TONE.quiet}
          disabled={busyAction !== null}
          className="w-full justify-between"
          onClick={() => void handleTogglePreview()}
          data-testid="onboarding-preview-toggle"
        >
          <span>{t('dialog.feedback.what_gets_sent')}</span>
          {previewOpen ? <EyeOff size={14} /> : <Eye size={14} />}
        </DialogButton>
        {previewOpen && (
          <div className="border-t border-bb-border p-3">
            <pre
              className="max-h-56 overflow-auto rounded-bb-control bg-bb-bg p-2 text-hint text-bb-text"
              data-testid="onboarding-preview-json"
            >
              {preview ? JSON.stringify(attachment ? { report: preview, attachment: JSON.parse(attachment) } : preview, null, 2) : t('dialog.feedback.loading')}
            </pre>
          </div>
        )}
      </section>

      <div className="flex flex-wrap items-center justify-between gap-2 pt-2">
        <Button
          tone="default"
          disabled={busyAction !== null}
          onClick={() => goToStep('dossier')}
        >
          {galvoReview ? t('dialog.onboarding.evidence.moreDetails') : t('dialog.onboarding.back_button')}
        </Button>
        <div className="flex flex-wrap gap-2">
          <Button
            tone="default"
            icon={<Save size={14} />}
            busy={busyAction === 'save'}
            disabled={invalidName || saving || (needsConsent && !approved) || (busyAction !== null && busyAction !== 'save')}
            onClick={handleSave}
            data-testid="onboarding-save-file-btn"
          >
            {t('dialog.feedback.save_report_to_file')}
          </Button>
          <Button
            tone="primary"
            icon={<Send size={14} />}
            busy={busyAction === 'submit'}
            disabled={invalidName || saving || (needsConsent && !approved) || (busyAction !== null && busyAction !== 'submit')}
            onClick={handleSubmit}
            data-testid="onboarding-submit-btn"
          >
            {t('dialog.feedback.send_to_beam_bench')}
          </Button>
        </div>
      </div>
    </div>
  );
}
