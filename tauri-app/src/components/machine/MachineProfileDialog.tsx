import { draftControls } from '../../commands/dialogControl';
import type { ControllerSetup } from '../../types/onboarding';
import {
  createNewProfileDraft,
  draftToProfileInput,
  isProfileDraftDirty,
  patchProfileDraft,
  profileToDraft,
  sameProfileSnapshot,
  updateProfileDraftField,
} from '../../utils/profileDraft';
import { useSpeedTimeUnit } from '../../hooks/useSpeedTimeUnit';
import { machineCapabilities } from '../../utils/machineCapabilities';
import { useCallback, useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { useMachineStore } from '../../stores/machineStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { machineService } from '../../services/machineService';
import type { DeviceFileImportReport, MachineProfile } from '../../types/machine';
import { DeviceFileImportReview } from './DeviceFileImportReview';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { useOnboardingHost } from '../dialogs/LaserOnboardingDialog';
import { MachinePresetPanel } from './MachinePresetPanel';
import { useAppStore } from '../../stores/appStore';
import { Download, Plus, Save, Trash2, Upload } from '../../icons';
import { DIALOG_TONE, DialogButton, DialogFooter, DialogNotice } from '../shared/DialogPrimitives';
import { Section } from '../shared/Panel';
import { Button } from '../shared/Button';
import { ProfileIdentityAndBedFields } from './ProfileIdentityAndBedFields';
import {
  ProfileCapabilitiesFields,
  shouldShowProfileCapabilities,
} from './ProfileMotionAndSafetyFields';
import { ProfileOutputPolicyFields, shouldShowOutputPolicy } from './ProfileOutputPolicyFields';
import { ProfileCameraMetadataFields } from './ProfileCameraMetadataFields';
import { ProfileCalibrationFields } from './ProfileCalibrationFields';

interface MachineProfileDialogProps {
  onClose: () => void;
  onConnect?: (target: ControllerSetup) => void;
}
type PendingProfileAction =
  | { type: 'new' }
  | { type: 'select'; profile: MachineProfile }
  | { type: 'import'; path: string };

const START_END_GCODE_HELP_ID = 'machine-profile-start-end-gcode-help';
const SCANNING_OFFSET_TABLE_TEST_ID = 'machine-profile-scanning-offset-table';

function formatErrorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export function MachineProfileDialog({ onClose, onConnect }: MachineProfileDialogProps) {
  const onboarding = useOnboardingHost();
  const [connectAfterClose, setConnectAfterClose] = useState<ControllerSetup | null>(null);
  const { t } = useTranslation();
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  const profiles = useMachineStore((s) => s.profiles);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const loadProfiles = useMachineStore((s) => s.loadProfiles);
  const saveProfile = useMachineStore((s) => s.saveProfile);
  const deleteProfile = useMachineStore((s) => s.deleteProfile);
  const setActiveProfile = useMachineStore((s) => s.setActiveProfile);

  const [editingProfile, setEditingProfile] = useState<MachineProfile | null>(null);
  const speedTimeUnit = useSpeedTimeUnit(editingProfile);
  const [isDirty, setIsDirty] = useState(false);
  const initialProfile = useRef<MachineProfile | null>(null);
  useEffect(() => {
    if (!isDirty) initialProfile.current = editingProfile;
  }, [editingProfile, isDirty]);
  const [pendingDiscardAction, setPendingDiscardAction] = useState<PendingProfileAction | null>(null);
  const [closePromptVisible, setClosePromptVisible] = useState(false);
  const [deviceFileReview, setDeviceFileReview] = useState<DeviceFileImportReport | null>(null);
  const [deviceFileImporting, setDeviceFileImporting] = useState(false);
  const [deviceFileError, setDeviceFileError] = useState<string | null>(null);
  const editingProfileExists = editingProfile !== null
    && profiles.some((profile) => profile.id === editingProfile.id);

  useEffect(() => {
    loadProfiles();
  }, [loadProfiles]);

  useEffect(() => {
    if (!editingProfile) return;
    const refreshed = profiles.find((profile) => profile.id === editingProfile.id);
    if (!refreshed) {
      if (!isDirty) {
        setEditingProfile(null);
      }
      return;
    }
    if (!isDirty && !sameProfileSnapshot(editingProfile, refreshed)) {
      setEditingProfile(profileToDraft(refreshed));
    }
  }, [profiles, editingProfile, isDirty]);

  const createNewProfile = () => {
    setEditingProfile(createNewProfileDraft(t('dialog.machine_profile.new_profile')));
    setIsDirty(true);
  };

  const importProfileFromPath = async (path: string) => {
    try {
      const importedProfile = await machineService.importMachineProfile(path);
      await loadProfiles();
      setEditingProfile(profileToDraft(importedProfile));
      setIsDirty(false);
      useNotificationStore.getState().push(
        `${t('menus.file.import')} ${t('dialog.device_settings.profile')}: ${importedProfile.name}`,
        'success',
      );
    } catch (error) {
      useNotificationStore.getState().push(
        `${t('menus.file.import')} ${t('dialog.device_settings.profile')}: ${formatErrorMessage(error)}`,
        'error',
      );
    }
  };

  const runDiscardAction = (action: PendingProfileAction) => {
    if (action.type === 'new') {
      createNewProfile();
      return;
    }
    if (action.type === 'import') {
      if (isDirty) {
        const savedProfile = editingProfile
          ? profiles.find((profile) => profile.id === editingProfile.id)
          : null;
        setEditingProfile(savedProfile ? profileToDraft(savedProfile) : null);
        setIsDirty(false);
      }
      void importProfileFromPath(action.path);
      return;
    }
    setEditingProfile(profileToDraft(action.profile));
    setIsDirty(false);
  };

  const requestDiscardableAction = (action: PendingProfileAction) => {
    if (!isDirty) {
      runDiscardAction(action);
      return;
    }
    setPendingDiscardAction(action);
  };

  const handleNewProfile = () => {
    requestDiscardableAction({ type: 'new' });
  };

  const handleImport = async () => {
    try {
      const path = await machineService.pickMachineProfileImportPath();
      if (path) requestDiscardableAction({ type: 'import', path });
    } catch (error) {
      useNotificationStore.getState().push(
        `${t('menus.file.import')} ${t('dialog.device_settings.profile')}: ${formatErrorMessage(error)}`,
        'error',
      );
    }
  };

  const handleImportDeviceFile = async () => {
    try {
      const path = await machineService.pickDeviceFileImportPath();
      if (!path) return;
      const report = await machineService.previewDeviceFileImport(path);
      setDeviceFileError(null);
      setDeviceFileReview(report);
    } catch (error) {
      useNotificationStore.getState().push(
        `${t('dialog.machine_profile.import_device_file')}: ${formatErrorMessage(error)}`,
        'error',
      );
    }
  };

  const handleConfirmDeviceFileImport = async (selectedProfiles: MachineProfile[]) => {
    setDeviceFileImporting(true);
    setDeviceFileError(null);
    try {
      const imported = await machineService.applyDeviceFileImport(selectedProfiles);
      await loadProfiles();
      if (!isDirty && imported[0]) {
        setEditingProfile(profileToDraft(imported[0]));
        setIsDirty(false);
      }
      setDeviceFileReview(null);
      useNotificationStore.getState().push(
        t('dialog.machine_profile.device_file_imported', { count: imported.length }),
        'success',
      );
    } catch (error) {
      setDeviceFileError(formatErrorMessage(error));
    } finally {
      setDeviceFileImporting(false);
    }
  };

  const handleExport = async () => {
    if (!editingProfile || !editingProfileExists || isDirty) return;
    try {
      const path = await machineService.pickMachineProfileExportPath(editingProfile.name);
      if (!path) return;
      await machineService.exportMachineProfile(editingProfile.id, path);
      useNotificationStore.getState().push(
        `${t('menus.file.export')} ${t('dialog.device_settings.profile')}: ${editingProfile.name}`,
        'success',
      );
    } catch (error) {
      useNotificationStore.getState().push(
        `${t('menus.file.export')} ${t('dialog.device_settings.profile')}: ${formatErrorMessage(error)}`,
        'error',
      );
    }
  };

  const handleSelectProfile = (profile: MachineProfile) => {
    if (editingProfile?.id === profile.id) {
      return;
    }
    requestDiscardableAction({ type: 'select', profile });
  };

  const handleConfirmDiscard = () => {
    const action = pendingDiscardAction;
    setPendingDiscardAction(null);
    if (action) runDiscardAction(action);
  };

  const handleSave = useCallback(async (): Promise<boolean> => {
    if (!editingProfile) return true;
    try {
      const latest = useMachineStore.getState().profiles.find((p) => p.id === editingProfile.id);
      const payload = draftToProfileInput(editingProfile, initialProfile.current, latest);
      await saveProfile(payload);
      setEditingProfile(profileToDraft(payload));
      setIsDirty(false);
      return true;
    } catch {
      // Store already surfaced the error; preserve the current edits.
      return false;
    }
  }, [editingProfile, saveProfile]);

  const handleRequestClose = useCallback(() => {
    if (isDirty) {
      setClosePromptVisible(true);
      return;
    }
    onClose();
  }, [isDirty, onClose]);

  const handleSaveAndClose = async () => {
    if (await handleSave()) {
      onClose();
      if (connectAfterClose) onConnect?.(connectAfterClose);
    }
  };

  const handleDiscardAndClose = () => {
    setIsDirty(false);
    setClosePromptVisible(false);
    onClose();
    if (connectAfterClose) onConnect?.(connectAfterClose);
  };

  const handleDelete = async () => {
    if (!editingProfile) return;
    if (!editingProfileExists || editingProfile.id === activeProfileId) return;
    try {
      await deleteProfile(editingProfile.id);
      setEditingProfile(null);
      setIsDirty(false);
    } catch {
      // Store already surfaced the error; keep the current selection intact.
    }
  };

  const handleSetActive = async () => {
    if (!editingProfile) return;
    if ((!editingProfileExists || isDirty) && !(await handleSave())) return;
    await setActiveProfile(editingProfile.id);
  };

  const handlePresetApplied = (profile: MachineProfile) => {
    setEditingProfile(profileToDraft(profile));
    setIsDirty(false);
    void loadProfiles();
  };

  const updateField = <K extends keyof MachineProfile>(field: K, value: MachineProfile[K]) => {
    if (!editingProfile) return;
    const draft = updateProfileDraftField(editingProfile, field, value);
    setEditingProfile(draft);
    setIsDirty(isProfileDraftDirty(draft, profiles.find((profile) => profile.id === draft.id)));
  };

  const patchProfile = (patch: Partial<MachineProfile>) => {
    if (!editingProfile) return;
    const draft = patchProfileDraft(editingProfile, patch);
    setEditingProfile(draft);
    setIsDirty(isProfileDraftDirty(draft, profiles.find((profile) => profile.id === draft.id)));
  };
  const features = machineCapabilities(editingProfile);

  return createPortal(
    <MovableResizableDialogFrame
      agentControls={{
        ...draftControls({
          profiles: profiles.map(({ id, name }) => ({ id, name })), isDirty, closePromptVisible,
          activeProfileId, id: editingProfile?.id ?? '', name: editingProfile?.name ?? '',
        }, pendingDiscardAction || closePromptVisible ? {} : {
          id: id => { const p = profiles.find(option => option.id === id); if (p) handleSelectProfile(p); },
          name: editingProfile ? value => updateField('name', value) : undefined,
        }, editingProfile && !pendingDiscardAction && !closePromptVisible ? async () => { await handleSave(); } : undefined,
        { id: profiles.map(p => p.id) }),
        actions: closePromptVisible ? {
          keep_editing: () => { setConnectAfterClose(null); setClosePromptVisible(false); },
          save: handleSaveAndClose, discard_draft: handleDiscardAndClose,
        } : pendingDiscardAction ? {
          keep_editing: () => setPendingDiscardAction(null), discard_draft: handleConfirmDiscard,
        } : { new_profile: handleNewProfile, activate: editingProfile && editingProfile.id !== activeProfileId ? handleSetActive : undefined },
      }}
      title={t('dialog.machine_profile.title')}
      titleId="machine-profiles-dialog-title"
      testId="machine-profile-dialog"
      initialWidth={820}
      initialHeight={680}
      minWidth={620}
      minHeight={520}
      onRequestClose={handleRequestClose}
      closeOnBackdropClick
      footer={editingProfile ? (
        <DialogFooter
          leading={(
            <DialogButton
              tone={DIALOG_TONE.secondary}
              icon={<Trash2 size={13} />}
              onClick={handleDelete}
              disabled={!editingProfileExists || editingProfile.id === activeProfileId}
            >
              {t('dialog.machine_profile.delete')}
            </DialogButton>
          )}
        >
          <DialogButton
            tone={DIALOG_TONE.secondary}
            onClick={handleSetActive}
            disabled={editingProfile.id === activeProfileId}
          >
            {t('dialog.machine_profile.set_active')}
          </DialogButton>
          <DialogButton tone={DIALOG_TONE.primary} icon={<Save size={13} />} onClick={() => void handleSave()}>
            {t('common.save')}
          </DialogButton>
        </DialogFooter>
      ) : undefined}
    >
      <div className="flex min-h-0 flex-1 flex-col px-[18px] py-3">
        {closePromptVisible && (
          <div className="mb-3">
          <DialogNotice
            tone={DIALOG_TONE.warning}
            role="alert"
            actions={(
              <>
                <DialogButton tone={DIALOG_TONE.quiet} onClick={() => { setConnectAfterClose(null); setClosePromptVisible(false); }}>{t('dialog.machine_profile.keep_editing')}</DialogButton>
                <DialogButton tone={DIALOG_TONE.secondary} onClick={handleDiscardAndClose}>{t('dialog.machine_profile.discard')}</DialogButton>
                <DialogButton tone={DIALOG_TONE.primary} onClick={() => void handleSaveAndClose()}>{t('dialog.machine_profile.save_and_close')}</DialogButton>
              </>
            )}
          >
            {t('dialog.machine_profile.save_before_closing')}
          </DialogNotice>
          </div>
        )}
        {pendingDiscardAction && (
          <div className="mb-3">
            <DialogNotice
              tone={DIALOG_TONE.warning}
              role="alert"
              actions={(
                <>
                  <DialogButton tone={DIALOG_TONE.quiet} onClick={() => setPendingDiscardAction(null)}>{t('dialog.machine_profile.keep_editing')}</DialogButton>
                  <DialogButton tone={DIALOG_TONE.secondary} onClick={handleConfirmDiscard}>{t('dialog.machine_profile.discard')}</DialogButton>
                </>
              )}
            >
              {t('dialog.machine_profile.discard_unsaved')}
            </DialogNotice>
          </div>
        )}
        <div className="flex min-h-0 flex-1 gap-3 overflow-hidden">
          {/* Left column: Profile list */}
          <div className="flex w-44 shrink-0 flex-col gap-1.5 border-r border-bb-border pr-3">
            <ul className="flex-1 space-y-0.5 overflow-y-auto">
              {profiles.map((profile) => {
                const selected = editingProfile?.id === profile.id;
                return (
                  <li key={profile.id}>
                    {/* The selected profile is the teal selected value. */}
                    <Button
                      tone={selected ? 'tint' : 'quiet'}
                      wrap
                      aria-current={selected || undefined}
                      onClick={() => handleSelectProfile(profile)}
                      className="w-full"
                    >
                      <span className="min-w-0 flex-1 text-left">
                        {profile.name}
                        {profile.id === activeProfileId && (
                          <span className="ml-1 text-hint font-normal text-bb-text-muted">{t('dialog.machine_profile.active_marker')}</span>
                        )}
                      </span>
                    </Button>
                  </li>
                );
              })}
            </ul>
            <DialogButton
              icon={<Plus size={13} />}
              onClick={handleNewProfile}
              tone={DIALOG_TONE.primary}
            >
              {t('dialog.machine_profile.new')}
            </DialogButton>
            <div className="flex gap-1">
              <DialogButton
                icon={<Download size={13} />}
                onClick={() => void handleImport()}
                className="min-w-0 flex-1 px-2"
              >
                {t('menus.file.import')}
              </DialogButton>
              <DialogButton
                icon={<Upload size={13} />}
                onClick={() => void handleExport()}
                disabled={!editingProfileExists || isDirty}
                className="min-w-0 flex-1 px-2"
              >
                {t('menus.file.export')}
              </DialogButton>
            </div>
            <DialogButton
              icon={<Download size={13} />}
              onClick={() => void handleImportDeviceFile()}
              className="w-full px-2"
              data-testid="import-device-file-button"
            >
              {t('dialog.machine_profile.import_device_file')}
            </DialogButton>
          </div>

          {/* Right column: Edit form */}
          <div
            className="scrollbar-safe-edge min-w-0 flex-1 overflow-y-auto"
            data-testid="machine-profile-editor-scroll-region"
          >
            {editingProfile ? (
              <div>
                <Section>
                  <ProfileIdentityAndBedFields
                    profile={editingProfile}
                    features={features}
                    displayUnit={displayUnit}
                    speedTimeUnit={speedTimeUnit}
                    includeIdentityFields
                    updateField={updateField}
                  />
                  <MachinePresetPanel
                    onOnboard={(model, select) => onboarding.open((target) => {
                      if (target.kind === 'preset' && !target.galvo) {
                        select(target.id);
                        return;
                      }
                      if (isDirty) setConnectAfterClose(target);
                      else onConnect?.(target);
                      handleRequestClose();
                    }, undefined, model)}
                    profile={editingProfile}
                    profileExists={profiles.some((profile) => profile.id === editingProfile.id)}
                    dirty={isDirty}
                    onApplied={handlePresetApplied}
                  />
                </Section>
                <Section title={t('dialog.machine_profile.camera_metadata')}>
                  <ProfileCameraMetadataFields
                    profile={editingProfile}
                    updateField={updateField}
                  />
                </Section>
                {shouldShowOutputPolicy(features) && (
                  <Section title={t('dialog.machine_profile.output_policy')}>
                    <ProfileOutputPolicyFields
                      profile={editingProfile}
                      features={features}
                      updateField={updateField}
                      includeFramingAndFire
                      includeGcodeTransport
                      gcodeHelpId={START_END_GCODE_HELP_ID}
                    />
                  </Section>
                )}
                {shouldShowProfileCapabilities(features) && (
                  <Section title={t('dialog.machine_profile.capabilities')}>
                    <ProfileCapabilitiesFields
                      profile={editingProfile}
                      features={features}
                      displayUnit={displayUnit}
                      speedTimeUnit={speedTimeUnit}
                      updateField={updateField}
                      onPatchProfile={patchProfile}
                    />
                  </Section>
                )}
                <Section title={t('dialog.machine_profile.calibration')}>
                  <ProfileCalibrationFields
                    profile={editingProfile}
                    features={features}
                    displayUnit={displayUnit}
                    speedTimeUnit={speedTimeUnit}
                    updateField={updateField}
                    onPatchProfile={patchProfile}
                    scanningOffsetTableTestId={SCANNING_OFFSET_TABLE_TEST_ID}
                  />
                </Section>
              </div>
            ) : (
              <div className="mt-8 text-center text-label text-bb-text-muted">
                {t('dialog.machine_profile.select_profile')}
              </div>
            )}
          </div>
        </div>
      </div>
      {deviceFileReview && (
        <DeviceFileImportReview
          report={deviceFileReview}
          importing={deviceFileImporting}
          error={deviceFileError}
          onCancel={() => {
            setDeviceFileReview(null);
            setDeviceFileError(null);
          }}
          onImport={(selected) => void handleConfirmDeviceFileImport(selected)}
        />
      )}
    </MovableResizableDialogFrame>,
    document.body
  );
}
