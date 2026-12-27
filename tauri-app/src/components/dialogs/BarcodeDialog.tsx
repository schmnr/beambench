import { draftControls, inRange, serialStep } from '../../commands/dialogControl';
import { useState, useEffect, useRef } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { useProjectStore } from '../../stores/projectStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { useAppStore } from '../../stores/appStore';
import type { BarcodeType, ObjectData, QrErrorCorrection } from '../../types/project';
import type { VariableTextConfig } from '../../types/variableText';
import { defaultVariableTextConfig } from '../../utils/variableText';
import { LastNumberFields } from './LastNumberFields';
import { TextInput } from '../shared/TextInput';
import { NumberInput } from '../shared/NumberInput';
import { Select } from '../shared/Select';
import { Toggle } from '../shared/Toggle';
import { SegmentedControl } from '../shared/SegmentedControl';
import { mmToDisplay, displayToMm, roundDisplayLength, lengthStep, lengthUnitLabel, labelWithUnit } from '../../utils/lengthUnits';
import { QrCode } from '../../icons';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DIALOG_TONE, DialogButton, DialogFooter, DialogSection } from '../shared/DialogPrimitives';

interface BarcodeDialogProps {
  layerId: string;
  /** The serial barcode to change. Without it: the one selected barcode, if it carries a serial number. */
  objectId?: string;
  onClose: () => void;
}

const BARCODE_TYPES: BarcodeType[] = [
  'code128',
  'code39',
  'code93',
  'codabar',
  'standard_2_of_5',
  'ean13',
  'ean8',
  'upc_a',
  'qr_code',
  'data_matrix',
  'pdf417',
];

type QrPayloadMode = 'text' | 'wifi' | 'contact';
const QR_PAYLOAD_MODES: QrPayloadMode[] = ['text', 'wifi', 'contact'];

function isOneDimensional(type: BarcodeType): boolean {
  return ['code128', 'code39', 'code93', 'codabar', 'standard_2_of_5', 'ean13', 'ean8', 'upc_a'].includes(type);
}

const SERIAL_FIELD = '{Serial}';

type BarcodeData = Extract<ObjectData, { type: 'barcode' }>;

/**
 * The barcode this dialog changes instead of making a new one: the named
 * barcode or, with no name, the one selected barcode, when it carries a
 * serial number. Its number is set here.
 */
function serialBarcodeToEdit(objectId?: string): { id: string; data: BarcodeData; serial: VariableTextConfig } | null {
  const { project, selectedObjectIds } = useProjectStore.getState();
  if (!objectId && selectedObjectIds.length !== 1) return null;
  const id = objectId ?? selectedObjectIds[0];
  const object = project?.objects.find((entry) => entry.id === id);
  if (!object || object.locked || object.data.type !== 'barcode' || !object.data.variable_text) return null;
  return { id: object.id, data: object.data, serial: object.data.variable_text };
}

function escapeQrField(value: string): string {
  return value.replace(/([\\;,:"])/g, '\\$1');
}

export function BarcodeDialog({ layerId, objectId, onClose }: BarcodeDialogProps) {
  const { t } = useTranslation();
  const projectId = useProjectStore((s) => s.project?.metadata.project_id ?? null);
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  // Decided once, when the dialog opens.
  const [editing] = useState(() => serialBarcodeToEdit(objectId));
  const [barcodeType, setBarcodeType] = useState<BarcodeType>(editing?.data.barcode_type ?? 'qr_code');
  const [data, setData] = useState(editing?.serial.template ?? '');
  const [width, setWidth] = useState(30);
  const [height, setHeight] = useState(30);
  const [showText, setShowText] = useState(editing?.data.options?.show_text ?? true);
  const [qrErrorCorrection, setQrErrorCorrection] = useState<QrErrorCorrection>(editing?.data.options?.qr_error_correction ?? 'medium');
  const [dataMatrixForceSquare, setDataMatrixForceSquare] = useState(editing?.data.options?.data_matrix_force_square ?? false);
  // A serial number that steps after each completed job. Null: fixed data.
  const [serial, setSerial] = useState<VariableTextConfig['source'] | null>(editing?.serial.source ?? null);
  const [qrPayloadMode, setQrPayloadMode] = useState<QrPayloadMode>('text');
  const [wifiSsid, setWifiSsid] = useState('');
  const [wifiPassword, setWifiPassword] = useState('');
  const [wifiSecurity, setWifiSecurity] = useState('WPA');
  const [contactName, setContactName] = useState('');
  const [contactOrg, setContactOrg] = useState('');
  const [contactPhone, setContactPhone] = useState('');
  const [contactEmail, setContactEmail] = useState('');
  const initialProjectIdRef = useRef(projectId);

  const qrEccOptions: { value: QrErrorCorrection; label: string }[] = [
    { value: 'low', label: t('dialog.barcode.qr_ecc_low') },
    { value: 'medium', label: t('dialog.barcode.qr_ecc_medium') },
    { value: 'quartile', label: t('dialog.barcode.qr_ecc_quartile') },
    { value: 'high', label: t('dialog.barcode.qr_ecc_high') },
  ];
  const barcodeOptions: { value: BarcodeType; label: string }[] = BARCODE_TYPES.map((value) => ({
    value,
    label: t(`dialog.barcode.type_${value}`),
  }));

  const qrModeLabels: Record<QrPayloadMode, string> = {
    text: t('dialog.barcode.mode_text'),
    wifi: t('dialog.barcode.mode_wifi'),
    contact: t('dialog.barcode.mode_contact'),
  };

  const securityOptions = [
    { value: 'WPA', label: t('dialog.barcode.wifi_security_wpa') },
    { value: 'WEP', label: t('dialog.barcode.wifi_security_wep') },
    { value: 'nopass', label: t('dialog.barcode.wifi_security_none') },
  ];

  useEffect(() => {
    if (projectId !== initialProjectIdRef.current) {
      onClose();
    }
  }, [projectId, onClose]);

  const payload = (() => {
    if (barcodeType !== 'qr_code') return data.trim();
    if (qrPayloadMode === 'wifi') {
      return `WIFI:T:${escapeQrField(wifiSecurity)};S:${escapeQrField(wifiSsid)};P:${escapeQrField(wifiPassword)};;`;
    }
    if (qrPayloadMode === 'contact') {
      return [
        'BEGIN:VCARD',
        'VERSION:3.0',
        contactName ? `FN:${contactName}` : '',
        contactOrg ? `ORG:${contactOrg}` : '',
        contactPhone ? `TEL:${contactPhone}` : '',
        contactEmail ? `EMAIL:${contactEmail}` : '',
        'END:VCARD',
      ].filter(Boolean).join('\n');
    }
    return data.trim();
  })();

  const plainData = barcodeType !== 'qr_code' || qrPayloadMode === 'text';
  const serialSource = plainData ? serial : null;
  const serialProblem = serialSource !== null && (
    !payload.includes(SERIAL_FIELD)
    || !Number.isSafeInteger(serialSource.current) || !Number.isSafeInteger(serialSource.advanceBy)
    || serialSource.advanceBy === 0
  );
  const toggleSerial = (on: boolean) => {
    setSerial(on ? { ...defaultVariableTextConfig('').source, autoAdvance: true } : null);
    if (on && !data.includes(SERIAL_FIELD)) setData(`${data}${SERIAL_FIELD}`);
    if (!on) setData(data.split(SERIAL_FIELD).join(''));
  };
  const patchSerial = (patch: Partial<VariableTextConfig['source']>) => {
    setSerial((current) => (current ? { ...current, ...patch } : current));
  };

  const handleSubmit = async () => {
    if (!payload.trim() || serialProblem) return;
    const variableText = serialSource
      ? { template: payload.trim(), mode: 'serial_number' as const, offset: 0, source: { ...serialSource, autoAdvance: true } }
      : undefined;
    const options = {
      show_text: isOneDimensional(barcodeType) ? showText : false,
      qr_error_correction: qrErrorCorrection,
      data_matrix_force_square: barcodeType === 'data_matrix' ? dataMatrixForceSquare : false,
    };
    if (editing) {
      const store = useProjectStore.getState();
      const target = store.project?.objects.find((entry) => entry.id === editing.id);
      if (store.project?.metadata.project_id !== initialProjectIdRef.current || target?.data.type !== 'barcode' || target.locked) {
        onClose();
        return;
      }
      // The backend fills in `data` from the number.
      const saved = await store.updateObjectData(editing.id, {
        ...target.data, barcode_type: barcodeType, data: payload.trim(), options, variable_text: variableText,
      });
      if (saved) onClose();
      return;
    }
    const barcodeLabel = barcodeOptions.find((option) => option.value === barcodeType)?.label ?? barcodeType;
    const currentProject = useProjectStore.getState().project;
    const currentProjectId = currentProject?.metadata.project_id ?? null;

    if (currentProjectId !== initialProjectIdRef.current) {
      useNotificationStore.getState().push(t('dialog.barcode.error_project_changed'), 'warning');
      onClose();
      return;
    }

    if (currentProject && !currentProject.layers.some((layer) => layer.id === layerId)) {
      useNotificationStore.getState().push(t('dialog.barcode.error_layer_unavailable'), 'warning');
      onClose();
      return;
    }

    const created = await useProjectStore.getState().addObject(
      t('dialog.barcode.label_template', { type: barcodeLabel }),
      layerId,
      {
        type: 'barcode',
        barcode_type: barcodeType,
        data: payload.trim(),
        width,
        height,
        options,
        ...(variableText ? { variable_text: variableText } : {}),
      } as never,
      { min: { x: 0, y: 0 }, max: { x: width, y: height } },
    );
    if (created) {
      // A number per part and a parts count belong together, as for a
      // serial text: switch counting on unless the project already counts.
      if (variableText && !useProjectStore.getState().project?.production) {
        await useProjectStore.getState().setProductionRun(true, 0);
      }
      onClose();
    }
  };

  return createPortal(
    <MovableResizableDialogFrame
      agentControls={{
        ...draftControls(
          {
            editing: !!editing, data, barcodeType, width, height, showText, dataMatrixForceSquare, qrErrorCorrection, qrPayloadMode,
            wifiSsid, wifiSecurity, wifiPassword: '', contactName, contactOrg, contactPhone, contactEmail,
            serial: !!serialSource, current: serialSource?.current ?? 1, advanceBy: serialSource?.advanceBy ?? 1,
            padding: Number(serialSource?.fieldDefaults._serial_padding ?? 1), last: serialSource?.last ?? 0,
            hasLast: serialSource?.last != null, serialProblem,
          },
          {
            barcodeType: setBarcodeType, data: plainData ? setData : undefined,
            width: editing ? undefined : v => setWidth(inRange(v, 5, 500)),
            height: editing ? undefined : v => setHeight(inRange(v, 5, 500)),
            showText: setShowText, dataMatrixForceSquare: setDataMatrixForceSquare,
            qrErrorCorrection: setQrErrorCorrection, qrPayloadMode: editing || barcodeType !== 'qr_code' ? undefined : setQrPayloadMode,
            ...(barcodeType === 'qr_code' && qrPayloadMode === 'wifi' && { wifiSsid: setWifiSsid, wifiPassword: setWifiPassword, wifiSecurity: setWifiSecurity }),
            ...(barcodeType === 'qr_code' && qrPayloadMode === 'contact' && { contactName: setContactName, contactOrg: setContactOrg, contactEmail: setContactEmail, contactPhone: setContactPhone }),
            serial: plainData ? toggleSerial : undefined,
            ...(serialSource && {
              current: v => patchSerial({ current: inRange(v, -1e9, 1e9, true), start: v, end: v }),
              advanceBy: v => patchSerial({ advanceBy: serialStep(v) }),
              padding: v => patchSerial({ fieldDefaults: { ...serialSource.fieldDefaults, _serial_padding: String(inRange(v, 1, 12, true)) } }),
              last: v => patchSerial({ last: inRange(v, -1e9, 1e9, true) }),
            }),
          },
          payload.trim() && !serialProblem ? handleSubmit : undefined,
          { barcodeType: BARCODE_TYPES, qrPayloadMode: QR_PAYLOAD_MODES, qrErrorCorrection: qrEccOptions.map(o => o.value), wifiSecurity: securityOptions.map(o => o.value) },
        ),
        actions: { clear_last: serialSource?.last != null ? () => patchSerial({ last: null }) : undefined },
      }}
      title={t('dialog.barcode.title')}
      titleId="barcode-dialog-title"
      testId="barcode-dialog"
      initialWidth={460}
      initialHeight={520}
      minWidth={400}
      minHeight={400}
      onRequestClose={onClose}
      closeOnBackdropClick
      footer={(
        <DialogFooter>
          <DialogButton tone={DIALOG_TONE.secondary} onClick={onClose}>{t('common.cancel')}</DialogButton>
          <DialogButton tone={DIALOG_TONE.primary} data-testid="barcode-submit" onClick={() => void handleSubmit()} disabled={!payload.trim() || serialProblem}>
            {editing ? t('common.apply') : t('dialog.barcode.create')}
          </DialogButton>
        </DialogFooter>
      )}
    >
      <div className="min-h-0 flex-1 overflow-y-auto bg-bb-bg/20 p-4">
        <DialogSection icon={<QrCode size={14} />} title={t('dialog.barcode.title')}>
          <div className="space-y-3">
          <Select label={t('dialog.barcode.type')} value={barcodeType} options={barcodeOptions} onChange={(value) => setBarcodeType(value as BarcodeType)} selectClassName="w-36" />
          {barcodeType === 'qr_code' && !editing && (
            <SegmentedControl
              label={t('panels.variable_text.mode')}
              value={qrPayloadMode}
              onChange={setQrPayloadMode}
              options={QR_PAYLOAD_MODES.map((mode) => ({ value: mode, label: qrModeLabels[mode] }))}
            />
          )}
          {barcodeType !== 'qr_code' || qrPayloadMode === 'text' ? (
            <TextInput label={t('dialog.barcode.data')} value={data} onChange={setData} />
          ) : null}
          {plainData && (
            <Toggle label={t('dialog.barcode.serial')} testId="barcode-serial" checked={serial !== null} onChange={toggleSerial} />
          )}
          {serialSource && (
            <>
              <p className="text-hint text-bb-text-muted">{t('dialog.barcode.serial_hint', { field: SERIAL_FIELD })}</p>
              <NumberInput label={t('panels.variable_text.next_number')} testId="barcode-next-number" value={serialSource.current ?? 1} min={-1e9} max={1e9}
                onChange={(value) => patchSerial({ current: value, start: value, end: value })} />
              <NumberInput label={t('panels.variable_text.advance_by')} value={serialSource.advanceBy ?? 1} min={-1e6} max={1e6}
                onChange={(value) => patchSerial({ advanceBy: value })} />
              <NumberInput label={t('panels.variable_text.serial_padding')} value={Number(serialSource.fieldDefaults._serial_padding ?? 1)} min={1} max={12}
                onChange={(value) => patchSerial({ fieldDefaults: { ...serialSource.fieldDefaults, _serial_padding: String(Math.floor(value)) } })} />
              <LastNumberFields source={serialSource} onChange={(last) => patchSerial({ last })} />
            </>
          )}
          {barcodeType === 'qr_code' && qrPayloadMode === 'wifi' && (
            <>
              <TextInput label={t('dialog.barcode.ssid')} value={wifiSsid} onChange={setWifiSsid} />
              <TextInput label={t('dialog.barcode.password')} value={wifiPassword} onChange={setWifiPassword} />
              <Select label={t('dialog.barcode.security')} value={wifiSecurity} options={securityOptions} onChange={setWifiSecurity} selectClassName="w-36" />
            </>
          )}
          {barcodeType === 'qr_code' && qrPayloadMode === 'contact' && (
            <>
              <TextInput label={t('dialog.barcode.name')} value={contactName} onChange={setContactName} />
              <TextInput label={t('dialog.barcode.org')} value={contactOrg} onChange={setContactOrg} />
              <TextInput label={t('dialog.barcode.phone')} value={contactPhone} onChange={setContactPhone} />
              <TextInput label={t('dialog.barcode.email')} value={contactEmail} onChange={setContactEmail} />
            </>
          )}
          {/* An existing barcode is resized on the canvas. */}
          {!editing && (
            <>
              <NumberInput label={labelWithUnit(t('dialog.barcode.width'), lengthUnitLabel(displayUnit))} value={roundDisplayLength(mmToDisplay(width, displayUnit), displayUnit)} onChange={(v) => setWidth(displayToMm(v, displayUnit))} min={mmToDisplay(5, displayUnit)} max={mmToDisplay(500, displayUnit)} step={lengthStep(displayUnit, 1, 0.05)} />
              <NumberInput label={labelWithUnit(t('dialog.barcode.height'), lengthUnitLabel(displayUnit))} value={roundDisplayLength(mmToDisplay(height, displayUnit), displayUnit)} onChange={(v) => setHeight(displayToMm(v, displayUnit))} min={mmToDisplay(5, displayUnit)} max={mmToDisplay(500, displayUnit)} step={lengthStep(displayUnit, 1, 0.05)} />
            </>
          )}
          {isOneDimensional(barcodeType) && (
            <Toggle label={t('dialog.barcode.show_text')} checked={showText} onChange={setShowText} />
          )}
          {barcodeType === 'qr_code' && (
            <Select label={t('dialog.barcode.qr_error')} value={qrErrorCorrection} options={qrEccOptions} onChange={(value) => setQrErrorCorrection(value as QrErrorCorrection)} selectClassName="w-36" />
          )}
          {barcodeType === 'data_matrix' && (
            <Toggle label={t('dialog.barcode.force_square')} checked={dataMatrixForceSquare} onChange={setDataMatrixForceSquare} />
          )}
          </div>
        </DialogSection>
      </div>
    </MovableResizableDialogFrame>,
    document.body
  );
}
