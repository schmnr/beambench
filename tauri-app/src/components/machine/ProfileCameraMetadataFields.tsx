import { useTranslation } from 'react-i18next';
import type { MachineProfile } from '../../types/machine';
import type { ProfileFieldUpdater } from '../../utils/profileDraft';
import { TextInput } from '../shared/TextInput';
import { DIALOG_TONE, DialogButton } from '../shared/DialogPrimitives';

interface ProfileCameraMetadataFieldsProps {
  profile: Pick<
    MachineProfile,
    'selected_camera_id' | 'camera_calibration' | 'camera_alignment'
  >;
  updateField: ProfileFieldUpdater;
}

export function ProfileCameraMetadataFields({
  profile,
  updateField,
}: ProfileCameraMetadataFieldsProps) {
  const { t } = useTranslation();

  return (
    <>
      <TextInput
        label={t('dialog.device_settings.selected_camera')}
        value={profile.selected_camera_id ?? ''}
        onChange={(v) => updateField('selected_camera_id', v.trim() ? v.trim() : null)}
      />
      <CameraMetadataRow
        label={t('dialog.device_settings.calibration')}
        present={profile.camera_calibration !== null}
        onClear={() => updateField('camera_calibration', null)}
      />
      <CameraMetadataRow
        label={t('dialog.device_settings.alignment')}
        present={profile.camera_alignment !== null}
        onClear={() => updateField('camera_alignment', null)}
      />
    </>
  );
}

function CameraMetadataRow({
  label,
  present,
  onClear,
}: {
  label: string;
  present: boolean;
  onClear: () => void;
}) {
  const { t } = useTranslation();

  return (
    <div className="flex min-h-8 items-center justify-between gap-3 text-label">
      <span className="shrink-0 text-bb-text-muted">{label}</span>
      <div className="flex items-center gap-2">
        <span className={present ? 'text-bb-text' : 'text-bb-text-muted'}>
          {present ? t('dialog.device_settings.saved') : t('dialog.device_settings.none')}
        </span>
        {present && (
          <DialogButton tone={DIALOG_TONE.quiet} onClick={onClear}>
            {t('dialog.device_settings.clear')}
          </DialogButton>
        )}
      </div>
    </div>
  );
}
