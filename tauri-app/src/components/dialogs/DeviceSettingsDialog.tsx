import { ExperimentalDriverLink } from '../machine/FirstUsePanel';
import { useUiStore } from '../../stores/uiStore';
import { ToolButton } from '../shared/ToolButton';
import { BslHeightWizard } from '../machine/BslHeightWizard';
import { BslParameters } from '../machine/BslParameters';
import { isProbedSerialDriver, type ControllerSetup, type GalvoSetupRecord } from '../../types/onboarding';
import { onboardingService } from '../../services/onboardingService';
import { blankDossier } from '../../stores/onboardingStore';
import { isUsbCaptureUnsupportedPlatform } from '../../utils/platform';
import { cloneProfile, sameProfileSnapshot } from '../../utils/profileDraft';
import { MachineSpeedUnit } from '../machine/MachineSpeedUnit';
import { useSpeedTimeUnit } from '../../hooks/useSpeedTimeUnit';
import { activeCapabilities, machineCapabilities, presetSerialDriver } from '../../utils/machineCapabilities';
import { airAssistMode } from '../../utils/airAssist';
import { HomeOnConnectSetting } from '../machine/HomeOnConnectSetting';
import { BslImportedValues, BslSetup } from '../machine/BslSetup';
import { LaserConnectionMode } from '../machine/LaserConnectionMode';
import { useRemoteHostStore } from '../../stores/remoteHostStore';
import { type ReactNode, useCallback, useEffect, useId, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { useMachineStore } from '../../stores/machineStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { machineService } from '../../services/machineService';
import { BED_DIMENSION_MAX_MM, BSL_Z_MAX_DOWN_MM, DEFAULT_GALVO_Z_AXIS } from '../../types/machine';
import type {
  DeviceFileImportReport,
  DiscoveryCandidate,
  GalvoConnectionOptions,
  GalvoZAxisConfig,
  MachineProfile,
  ScanningOffsetEntry,
  SessionState,
} from '../../types/machine';
import { DeviceFileImportReview } from '../machine/DeviceFileImportReview';
import { TextInput } from '../shared/TextInput';
import { TextArea } from '../shared/TextArea';
import { NumberInput } from '../shared/NumberInput';
import { Toggle } from '../shared/Toggle';
import { Tooltip } from '../shared/Tooltip';
import { LaserOffsetFields } from '../machine/LaserOffsetFields';
import { SerialAdvancedFields } from '../machine/SerialAdvancedFields';
import { GrblMachineSettingsEditor } from './GrblMachineSettingsEditor';
import { RuidaMachineSettingsEditor } from './RuidaMachineSettingsEditor';
import { RuidaMagicKeyField } from './RuidaMagicKeyField';
import { RuidaRotarySection } from './RuidaRotarySection';
import { ZAxisFields } from '../machine/ZAxisFields';
import { Select } from '../shared/Select';
import { NumberStepper } from '../shared/NumberStepper';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { MachinePresetPanel } from '../machine/MachinePresetPanel';
import { useOnboardingHost } from './LaserOnboardingDialog';
import { ControllerChoiceControls } from '../machine/ControllerChoiceControls';
import {
  EMPTY_GALVO_CONNECTION_OPTIONS,
  GalvoConnectionSetup,
} from '../machine/GalvoConnectionSetup';
import { GalvoFirstUseWarning } from '../machine/GalvoFirstUseWarning';
import { BslUsbInspection } from '../machine/BslUsbInspection';
import { GalvoSourceLimits } from '../machine/GalvoSourceLimits';
import { GalvoHardwareTuningCard } from '../machine/GalvoHardwareTuningCard';
import { GalvoIoSettingsCard } from '../machine/GalvoIoSettingsCard';
import { ManualSerialConnection } from '../machine/ManualSerialConnection';
import { jczUsbDeviceId, jczUsbDeviceLabel } from '../../utils/jczUsb';
import { STATE_TONE_DOT_CLASS, movingRunState, useMachineTone } from '../machine/stateColors';
import { DeviceSection } from '../machine/DeviceSection';
import { Button } from '../shared/Button';
import { IconButton } from '../shared/IconButton';
import { EmptyState } from '../shared/EmptyState';
import {
  ACTIVE_CONNECTION_STATES,
  ALIENCELL_WIFI_DEFAULT_PORT,
  GCODE_DEFAULT_PORT,
  GCODE_HOST_PLACEHOLDER,
  LASERPECKER_HOST_PLACEHOLDER,
  XTOOL_F1_GCODE_PORT,
  XTOOL_F1_HOST,
  XTOOL_V2_DEFAULT_HOST,
  XTOOL_V2_DEFAULT_PORT,
  isXtoolF1Preset,
  NETWORK_TRANSPORT,
  RUIDA_HOST_PLACEHOLDER,
  SERIAL_TRANSPORT,
  USB_TRANSPORT,
  connectionEndpointMissing,
  defaultPortForDriverSwitch,
  normalizeNetworkEndpoint,
  xtoolM1DefaultHost,
  type ConnectionTransportKind,
  type NetworkControllerKind,
} from '../../utils/controllerConnection';
import {
  hiddenSerialPortCount,
  preferredSerialPortName,
  serialPortLabel,
  visibleSerialPorts,
} from '../../utils/serialPorts';
import {
  mmToDisplay,
  displayToMm,
  roundDisplayLength,
  lengthStep,
  lengthUnitLabel,
  labelWithUnit,
} from '../../utils/lengthUnits';
import {
  speedInputValue,
  displaySpeedToMmMin,
  speedStepForUnit,
  speedUnitLabel,
} from '../../utils/speedUnits';
import { useAppStore } from '../../stores/appStore';
import { SERIAL_BAUD_RATE_OPTIONS } from '../../constants/serial';
import {
  lihuiyuUsbDeviceId,
  lihuiyuUsbDeviceLabel,
  lihuiyuUsbHasIncompatibleWindowsDriver,
} from '../../utils/lihuiyuUsb';
import { XTOOL_V2_PAIRING_REQUIRED, backendErrorMessage, wrapBackendError } from '../../i18n/errors';
import { Download, Upload, Cable, Cpu, HardDrive, Radar, RefreshCw, Settings2, SlidersHorizontal, X } from '../../icons';
import {
  DialogButton,
  DialogNotice,
  DialogSectionHeader,
  DialogTabs,
  DIALOG_TONE,
  dialogControlClassName,
} from '../shared/DialogPrimitives';

interface DeviceSettingsDialogProps {
  onClose: () => void;
  initialTab?: TabId;
  initialSetup?: ControllerSetup;
}
const START_END_GCODE_HELP_ID = 'device-settings-start-end-gcode-help';

type TabId = 'connection' | 'machine' | 'grbl' | 'ruida_settings' | 'controller' | 'discovery' | 'profiles';
const ROTARY_TYPE_ROLLER = 'roller' as const;
const ROTARY_TYPE_CHUCK = 'chuck' as const;
const ROTARY_AXIS_X = 'x' as const;
const ROTARY_AXIS_Y = 'y' as const;
const ROTARY_AXIS_Z = 'z' as const;
const ROTARY_AXIS_A = 'a' as const;
type CloseGuardResult = Promise<boolean>;
type CandidateAction = Promise<void>;
type PendingProfileAction =
  | { type: 'connect'; target: ControllerSetup }
  | { type: 'new' }
  | { type: 'select'; profile: MachineProfile }
  | { type: 'import'; path: string };

type CloseGuard = {
  save: () => CloseGuardResult;
  discard: () => void;
};

/** Connection rows: a consistent minimum width that grows to the longest option, up to the row. */
const CONNECTION_SELECT_CLASS = 'min-w-[12rem]';
const WARNING_BOX_CLASS =
  'rounded-bb-control border border-bb-warning-border bg-bb-warning-bg px-2.5 py-1.5 text-label text-bb-warning-fg';

function formatErrorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function normalizeStringRecord(payload: unknown): Record<string, string> {
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
    return {};
  }

  return Object.fromEntries(Object.entries(payload).map(([key, value]) => [key, String(value)]));
}

/** The tab a setup hand-over from the laser setup wizard opens. */
function setupTab(target?: ControllerSetup): TabId {
  if (target?.kind === 'discovery') return 'discovery';
  return target?.kind === 'bsl_setup' || target?.kind === 'preset' ? 'profiles' : 'connection';
}

export function DeviceSettingsDialog({
  onClose,
  initialSetup,
  initialTab = setupTab(initialSetup),
}: DeviceSettingsDialogProps) {
  const { t } = useTranslation();
  const showGrbl = useMachineStore(s => activeCapabilities(s).grbl);
  const showRuidaSettings = useMachineStore(s => activeCapabilities(s).ruida);
  const loadProfiles = useMachineStore((s) => s.loadProfiles);
  useEffect(() => {
    void loadProfiles();
  }, [loadProfiles]);
  const [selectedTab, setActiveTab] = useState<TabId>(initialTab);
  const onboarding = useOnboardingHost();
  const [setup, setSetup] = useState({ target: initialSetup, revision: 0 });
  // Each galvo hand-over opens galvo setup once, not again on every visit.
  const [bslSetupShown, setBslSetupShown] = useState<number>();
  const bslSetupRequest = setup.target?.kind === 'bsl_setup' && setup.revision !== bslSetupShown
    ? setup.revision : undefined;
  const connect = (target?: ControllerSetup) => {
    setSetup((previous) => ({ target, revision: previous.revision + 1 }));
    setActiveTab(setupTab(target));
  };
  const openOnboarding = () => onboarding.open(connect);
  const activeTab =
    (!showGrbl && selectedTab === 'grbl') || (!showRuidaSettings && selectedTab === 'ruida_settings')
      ? 'machine'
      : selectedTab;
  const tabIdPrefix = `device-settings-${useId().replace(/:/g, '')}`;
  const [machineCloseGuard, setMachineCloseGuard] = useState<CloseGuard | null>(null);
  const [closePromptVisible, setClosePromptVisible] = useState(false);

  const handleRequestClose = useCallback(() => {
    if (machineCloseGuard) {
      setClosePromptVisible(true);
      return;
    }
    onClose();
  }, [machineCloseGuard, onClose]);

  const openDiagnostics = () => {
    useUiStore.getState().showPanel('connection_diagnostics');
    handleRequestClose();
  };

  const handleSaveAndClose = async () => {
    const guard = machineCloseGuard;
    if (!guard) {
      onClose();
      return;
    }
    if (await guard.save()) {
      onClose();
    }
  };

  const handleDiscardAndClose = () => {
    machineCloseGuard?.discard();
    setClosePromptVisible(false);
    onClose();
  };

  const tabs: { id: TabId; label: string; icon: ReactNode }[] = [
    {
      id: 'connection',
      label: t('dialog.device_settings.tab_connection'),
      icon: <Cable size={14} />,
    },
    {
      id: 'machine',
      label: t('dialog.device_settings.tab_machine'),
      icon: <Settings2 size={14} />,
    },
    {
      id: 'grbl',
      label: t('dialog.device_settings.tab_grbl'),
      icon: <SlidersHorizontal size={14} />,
    },
    {
      id: 'ruida_settings',
      label: t('dialog.device_settings.tab_ruida_settings'),
      icon: <SlidersHorizontal size={14} />,
    },
    {
      id: 'controller',
      label: t('dialog.device_settings.tab_controller'),
      icon: <Cpu size={14} />,
    },
    {
      id: 'discovery',
      label: t('dialog.device_settings.tab_discovery'),
      icon: <Radar size={14} />,
    },
    {
      id: 'profiles',
      label: t('dialog.device_settings.tab_profiles'),
      icon: <HardDrive size={14} />,
    },
  ];

  return createPortal(
    <MovableResizableDialogFrame
      title={t('dialog.device_settings.title')}
      titleId="dialog-title"
      testId="device-settings-dialog"
      initialWidth={900}
      initialHeight={680}
      minWidth={680}
      minHeight={520}
      onRequestClose={handleRequestClose}
      closeOnBackdropClick
    >
      <div className="flex min-h-0 flex-1 flex-col bg-bb-bg/20">
        {closePromptVisible && machineCloseGuard && (
          <div className="px-4 pt-3">
            <DialogNotice
              tone={DIALOG_TONE.warning}
              role="alert"
              actions={
                <>
                  <DialogButton
                    tone={DIALOG_TONE.quiet}
                    onClick={() => setClosePromptVisible(false)}
                  >
                    {t('dialog.device_settings.keep_editing')}
                  </DialogButton>
                  <DialogButton tone={DIALOG_TONE.secondary} onClick={handleDiscardAndClose}>
                    {t('dialog.device_settings.discard')}
                  </DialogButton>
                  <DialogButton
                    tone={DIALOG_TONE.primary}
                    onClick={() => void handleSaveAndClose()}
                  >
                    {t('dialog.device_settings.save_and_close')}
                  </DialogButton>
                </>
              }
            >
              {t('dialog.device_settings.save_before_closing')}
            </DialogNotice>
          </div>
        )}
        <DialogTabs
          tabs={tabs.filter(
            tab => (showGrbl || tab.id !== 'grbl') && (showRuidaSettings || tab.id !== 'ruida_settings'),
          )}
          activeTab={activeTab}
          onChange={setActiveTab}
          idPrefix={tabIdPrefix}
        />

        <div
          className="scrollbar-safe-edge min-h-0 flex-1 overflow-y-auto bg-bb-panel px-4 py-3"
          data-testid="device-settings-scroll-region"
          role="tabpanel"
          id={`${tabIdPrefix}-panel`}
          aria-labelledby={`${tabIdPrefix}-tab-${activeTab}`}
        >
          {/* Sections sit directly on the dialog surface, one column. The tab names the panel. */}
          <div className="mx-auto max-w-3xl">
            <div className="pb-2">
              <ConnectionTab onDiagnostics={openDiagnostics} onSetup={connect} key={setup.revision} initialSetup={setup.target} onOnboard={openOnboarding} active={activeTab === 'connection' && !onboarding.active} />
              <MachineTab
                active={activeTab === 'machine'}
                onCloseGuardChange={setMachineCloseGuard}
              />
              {activeTab === 'grbl' && <GrblTab />}
              {activeTab === 'ruida_settings' && <RuidaMachineSettingsEditor />}
              {activeTab === 'controller' && <ControllerTab />}
              {activeTab === 'discovery' && <DiscoveryTab onOnboard={openOnboarding} onBslAdded={connect} onSetup={connect} />}
              {activeTab === 'profiles' && <ProfilesTab preset={setup.target?.kind === 'preset' ? setup.target : undefined} onConnect={connect} onOnboard={onboarding.open}
                bslSetupRequest={bslSetupRequest} onBslSetupShown={setBslSetupShown} />}
            </div>
          </div>
        </div>
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}

function ConnectionTab({ active, onOnboard, initialSetup, onSetup, onDiagnostics }: {
  onDiagnostics(): void;
  onSetup: (target: ControllerSetup) => void;
  active: boolean; onOnboard: () => void; initialSetup?: ControllerSetup;
}) {
  const remoteEnabled = useRemoteHostStore((s) => s.enabled);
  const { t } = useTranslation();
  const sessionState = useMachineStore((s) => s.sessionState);
  // Same inputs as the top-bar connection pill, so the two dots always agree.
  const connectionTone = useMachineTone();
  const connectionRunState = useMachineStore((s) => movingRunState(s.sessionState, s.machineStatus?.run_state ?? null));
  const availablePorts = useMachineStore((s) => s.availablePorts);
  const availableLihuiyuUsbDevices = useMachineStore((s) => s.availableLihuiyuUsbDevices);
  const availableJczUsbDevices = useMachineStore((s) => s.availableJczUsbDevices);
  const galvoFirstUsePrompt = useMachineStore((s) => s.galvoFirstUsePrompt);
  const connectedPort = useMachineStore((s) => s.connectedPort);
  const profiles = useMachineStore((s) => s.profiles);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const loading = useMachineStore((s) => s.loading);
  const error = useMachineStore((s) => s.error);
  const controllerSelection = useMachineStore((s) => s.controllerSelection);
  const controllerConnectionChallenge = useMachineStore((s) => s.controllerConnectionChallenge);
  const connect = useMachineStore((s) => s.connect);
  const connectNetwork = useMachineStore((s) => s.connectNetwork);
  const pairXToolV2 = useMachineStore((s) => s.pairXToolV2);
  const xtoolV2Measure = useMachineStore((s) => s.xtoolV2Measure);
  const runtimeControllerModel = useMachineStore((s) => s.runtimeControllerModel);
  const connectUsb = useMachineStore((s) => s.connectUsb);
  const connectJczGalvo = useMachineStore((s) => s.connectJczGalvo);
  const disconnect = useMachineStore((s) => s.disconnect);
  const refreshPorts = useMachineStore((s) => s.refreshPorts);
  const refreshLihuiyuUsbDevices = useMachineStore((s) => s.refreshLihuiyuUsbDevices);
  const refreshJczUsbDevices = useMachineStore((s) => s.refreshJczUsbDevices);
  const setActiveProfile = useMachineStore((s) => s.setActiveProfile);
  const saveProfile = useMachineStore((s) => s.saveProfile);
  const setControllerSelection = useMachineStore((s) => s.setControllerSelection);

  const activeProfile = (profiles ?? []).find((p) => p.id === activeProfileId);
  const defaultBaudRate = activeProfile?.default_baud_rate ?? 115200;

  // A setup handoff belongs to this form only. Never restore a saved
  // endpoint over it or silently select another device if it disappears.
  const [setup, setSetup] = useState(() =>
    ACTIVE_CONNECTION_STATES.includes(sessionState) || initialSetup?.kind === 'discovery'
      || initialSetup?.kind === 'bsl_setup' || initialSetup?.kind === 'preset' ? undefined : initialSetup);
  const serialSetup = setup?.kind === 'serial' ? setup : undefined;
  const usbSetup = setup?.kind === 'usb' ? setup : undefined;
  const [selectedPort, setSelectedPort] = useState(serialSetup?.port.port_name ?? '');
  const [baudRate, setBaudRate] = useState(serialSetup?.baud ?? defaultBaudRate);
  const [showAllPorts, setShowAllPorts] = useState(false);
  const [transportKind, setTransportKind] = useState<ConnectionTransportKind>(usbSetup ? USB_TRANSPORT : SERIAL_TRANSPORT);
  const [networkHost, setNetworkHost] = useState('');
  const [networkPort, setNetworkPort] = useState(GCODE_DEFAULT_PORT);
  const [selectedUsbDeviceId, setSelectedUsbDeviceId] = useState('');
  const [galvoOptions, setGalvoOptions] = useState<GalvoConnectionOptions>(
    EMPTY_GALVO_CONNECTION_OPTIONS,
  );
  const galvoSelected =
    controllerSelection.mode === 'known_driver' && controllerSelection.driver === 'jcz_galvo';
  const xtoolM1Host = xtoolM1DefaultHost();
  // Its address is the same as the M1's on Windows and Linux, so the M1
  // clean-up below must leave it alone.
  const xtoolF1Preset = isXtoolF1Preset(activeProfile?.preset_id);
  const ruidaSelected =
    controllerSelection.mode === 'known_driver' && controllerSelection.driver === 'ruida';
  const laserPeckerSelected =
    controllerSelection.mode === 'known_driver' && controllerSelection.driver === 'laser_pecker';
  const xtoolM1Selected =
    controllerSelection.mode === 'known_driver' && controllerSelection.driver === 'xtool_m1';
  const xtoolD1Selected =
    controllerSelection.mode === 'known_driver' && controllerSelection.driver === 'xtool_d1';
  const xtoolV2Selected =
    controllerSelection.mode === 'known_driver' && controllerSelection.driver === 'xtool_v2';
  const aliencellWifiSelected =
    controllerSelection.mode === 'known_driver' && controllerSelection.driver === 'aliencell_wifi';
  const showAliencellSafetyNotice =
    aliencellWifiSelected ||
    runtimeControllerModel === 'aliencell_wifi' ||
    activeProfile?.firmware_type.trim().toLowerCase() === 'aliencell_wifi';
  const networkController: NetworkControllerKind = ruidaSelected
    ? 'ruida'
    : laserPeckerSelected
      ? 'laserpecker'
      : xtoolM1Selected
        ? 'xtool_m1'
        : xtoolV2Selected
          ? 'xtool_v2'
          : aliencellWifiSelected
            ? 'aliencell_wifi'
            : xtoolD1Selected ? 'xtool_d1' : 'gcode';
  useEffect(() => {
    if (xtoolD1Selected && transportKind === SERIAL_TRANSPORT) setBaudRate(230400);
    if (ruidaSelected && transportKind === SERIAL_TRANSPORT) setBaudRate(115200);
  }, [xtoolD1Selected, ruidaSelected, transportKind]);
  const previousNetworkController = useRef<NetworkControllerKind>('gcode');
  const isConnected = ACTIVE_CONNECTION_STATES.includes(sessionState);
  const restoredProfileKey = useRef<string | null>(null);

  useEffect(() => {
    if (setup) {
      setControllerSelection({ mode: 'known_driver', driver: setup.driver });
      // Drop the pre-scan list even if the refresh fails.
      if (setup.kind === 'serial') useMachineStore.setState({ availablePorts: [] });
    }
    if (!usbSetup) void refreshPorts();
  }, [setup, usbSetup, refreshPorts, setControllerSelection]);

  useEffect(() => {
    if (transportKind !== USB_TRANSPORT) return;
    if (usbSetup && usbSetup.driver === (galvoSelected ? 'jcz_galvo' : 'lihuiyu')) {
      useMachineStore.setState(galvoSelected ? { availableJczUsbDevices: [] } : { availableLihuiyuUsbDevices: [] });
    }
    // The two USB drivers list different boards. Listing never opens one.
    setSelectedUsbDeviceId('');
    if (galvoSelected) {
      void refreshJczUsbDevices();
    } else {
      void refreshLihuiyuUsbDevices();
    }
  }, [galvoSelected, refreshJczUsbDevices, refreshLihuiyuUsbDevices, transportKind, usbSetup]);

  // Start from what the last connection with this profile used. The laser
  // source is the user's earlier explicit choice, never a guess.
  const rememberedGalvo = usbSetup ? null : activeProfile?.galvo ?? null;
  useEffect(() => {
    if (!rememberedGalvo) {
      setGalvoOptions(EMPTY_GALVO_CONNECTION_OPTIONS);
      return;
    }
    const kind = rememberedGalvo.sources.length === 1 ? rememberedGalvo.sources[0].kind : null;
    setGalvoOptions({
      source_kind: kind === 'fiber' || kind === 'co2' || kind === 'uv' ? kind : null,
      swap_xy: rememberedGalvo.swap_xy,
      flip_x: rememberedGalvo.flip_x,
      flip_y: rememberedGalvo.flip_y,
      correction_file: rememberedGalvo.correction_file ?? null,
      first_use_acknowledged: false,
    });
  }, [rememberedGalvo]);

  useEffect(() => {
    if (!setup && connectedPort && availablePorts.some((port) => port.port_name === connectedPort)) {
      setSelectedPort(connectedPort);
    }
  }, [availablePorts, connectedPort, setup]);

  useEffect(() => {
    if (setup || isConnected) return;
    if (!activeProfile) {
      restoredProfileKey.current = null;
      return;
    }
    // Profiles can apply a preset while this tab stays mounted. Restore
    // once per controller choice and leave unsaved edits alone on refresh.
    const firmware = activeProfile.firmware_type.trim().toLowerCase();
    const key = `${activeProfile.id}:${firmware}:${activeProfile.preset_id ?? ''}:${activeProfile.default_baud_rate}`;
    if (restoredProfileKey.current === key) return;
    restoredProfileKey.current = key;
    // Direct USB has no persistent endpoint. A serial or network preference
    // from a previous preset belongs to that other controller.
    if (firmware === 'lihuiyu') {
      setTransportKind(USB_TRANSPORT);
      setControllerSelection({ mode: 'known_driver', driver: 'lihuiyu' });
      return;
    }
    const preference = activeProfile.connection_preference;
    const serialDriver = presetSerialDriver(activeProfile);
    if (serialDriver) {
      const serial = preference?.type === 'serial' ? preference : undefined;
      const sameDriver = serial?.controller_selection.mode === 'known_driver'
        && serial.controller_selection.driver === serialDriver;
      setTransportKind(SERIAL_TRANSPORT);
      setSelectedPort(serial?.port_name ?? '');
      setBaudRate(sameDriver ? serial.baud_rate : activeProfile.default_baud_rate);
      setControllerSelection({ mode: 'known_driver', driver: serialDriver });
      return;
    }
    if (!preference) {
      previousNetworkController.current = 'gcode';
      setTransportKind(SERIAL_TRANSPORT);
      setSelectedPort('');
      setBaudRate(activeProfile.default_baud_rate);
      setNetworkHost('');
      setNetworkPort(GCODE_DEFAULT_PORT);
      if (firmware === 'xtool_d1') {
        setControllerSelection({ mode: 'known_driver', driver: 'xtool_d1' });
        if (activeProfile.preset_id?.endsWith('_wifi')) {
          setTransportKind(NETWORK_TRANSPORT);
          setNetworkPort(8080);
        }
      } else if (firmware === 'xtool_v2') {
        previousNetworkController.current = 'xtool_v2';
        setTransportKind(NETWORK_TRANSPORT);
        setNetworkHost(XTOOL_V2_DEFAULT_HOST);
        setNetworkPort(XTOOL_V2_DEFAULT_PORT);
        setControllerSelection({ mode: 'known_driver', driver: 'xtool_v2' });
      } else if (firmware === 'aliencell_wifi') {
        previousNetworkController.current = 'aliencell_wifi';
        setTransportKind(NETWORK_TRANSPORT);
        setNetworkPort(ALIENCELL_WIFI_DEFAULT_PORT);
        setControllerSelection({ mode: 'known_driver', driver: 'aliencell_wifi' });
      } else if (firmware === 'ruida') {
        setControllerSelection({ mode: 'known_driver', driver: 'ruida' });
        setBaudRate(115200);
      } else {
        setControllerSelection({ mode: 'known_driver', driver: isProbedSerialDriver(firmware) ? firmware : 'grbl' });
        if (isXtoolF1Preset(activeProfile.preset_id)) {
          setTransportKind(NETWORK_TRANSPORT);
          setNetworkHost(XTOOL_F1_HOST);
          setNetworkPort(XTOOL_F1_GCODE_PORT);
        }
      }
      return;
    }

    previousNetworkController.current =
      preference.controller_selection.mode === 'known_driver' &&
      preference.controller_selection.driver === 'ruida'
        ? 'ruida'
        : preference.controller_selection.mode === 'known_driver' &&
            preference.controller_selection.driver === 'laser_pecker'
          ? 'laserpecker'
          : preference.controller_selection.mode === 'known_driver' &&
              preference.controller_selection.driver === 'xtool_m1'
            ? 'xtool_m1'
            : preference.controller_selection.mode === 'known_driver' && preference.controller_selection.driver === 'xtool_d1'
              ? 'xtool_d1'
              : preference.controller_selection.mode === 'known_driver' && preference.controller_selection.driver === 'xtool_v2'
                ? 'xtool_v2'
                : preference.controller_selection.mode === 'known_driver' && preference.controller_selection.driver === 'aliencell_wifi'
                  ? 'aliencell_wifi' : 'gcode';
    setControllerSelection(preference.controller_selection);
    if (preference.type === 'serial') {
      setTransportKind(SERIAL_TRANSPORT);
      setSelectedPort(preference.port_name);
      setBaudRate(preference.baud_rate);
      return;
    }

    setTransportKind(NETWORK_TRANSPORT);
    setNetworkHost(preference.host);
    setNetworkPort(preference.port);
  }, [activeProfile, isConnected, setControllerSelection, setup]);

  useEffect(() => {
    if (transportKind !== NETWORK_TRANSPORT) return;
    const previousController = previousNetworkController.current;
    previousNetworkController.current = networkController;
    setNetworkPort((current) =>
      defaultPortForDriverSwitch(current, previousController, networkController),
    );
    setNetworkHost((current) => {
      const host = current.trim();
      if (laserPeckerSelected && (host === '' || host === RUIDA_HOST_PLACEHOLDER)) {
        return LASERPECKER_HOST_PLACEHOLDER;
      }
      if (
        xtoolM1Selected &&
        (host === '' || host === RUIDA_HOST_PLACEHOLDER || host === LASERPECKER_HOST_PLACEHOLDER)
      ) {
        return xtoolM1Host;
      }
      if (
        xtoolV2Selected &&
        (host === '' || host === RUIDA_HOST_PLACEHOLDER || host === LASERPECKER_HOST_PLACEHOLDER)
      ) {
        return XTOOL_V2_DEFAULT_HOST;
      }
      if (
        !laserPeckerSelected &&
        !xtoolM1Selected &&
        !xtoolV2Selected &&
        !xtoolF1Preset &&
        (host === LASERPECKER_HOST_PLACEHOLDER || host === xtoolM1Host || host === XTOOL_V2_DEFAULT_HOST)
      ) {
        return '';
      }
      return current;
    });
  }, [
    laserPeckerSelected,
    networkController,
    transportKind,
    xtoolF1Preset,
    xtoolM1Host,
    xtoolM1Selected,
    xtoolV2Selected,
  ]);

  const selectedUsbDevice = galvoSelected
    ? undefined
    : availableLihuiyuUsbDevices.find(
        (candidate) => lihuiyuUsbDeviceId(candidate) === selectedUsbDeviceId,
      );
  const selectedJczDevice = galvoSelected
    ? availableJczUsbDevices.find((candidate) => jczUsbDeviceId(candidate) === selectedUsbDeviceId)
    : undefined;
  const incompatibleUsbDriver = lihuiyuUsbHasIncompatibleWindowsDriver(selectedUsbDevice);
  // A galvo connection needs the user's source choice and a board that runs
  // its own firmware.
  const galvoNotReady =
    transportKind === USB_TRANSPORT &&
    galvoSelected &&
    (galvoOptions.source_kind === null || selectedJczDevice?.needs_firmware === true);

  const normalizedNetworkEndpoint = normalizeNetworkEndpoint(networkHost, networkPort);

  const handleConnect = () => {
    if (!ACTIVE_CONNECTION_STATES.includes(sessionState)) {
      if (transportKind === NETWORK_TRANSPORT) {
        setNetworkHost(normalizedNetworkEndpoint.host);
        setNetworkPort(normalizedNetworkEndpoint.port);
        connectNetwork(normalizedNetworkEndpoint.host, normalizedNetworkEndpoint.port);
      } else if (transportKind === USB_TRANSPORT) {
        if (galvoSelected) {
          if (selectedJczDevice) {
            void connectJczGalvo(selectedJczDevice, {
              ...galvoOptions,
              first_use_acknowledged: false,
            });
          }
        } else if (selectedUsbDevice) {
          connectUsb(selectedUsbDevice);
        }
      } else {
        connect(selectedPort, baudRate);
      }
    } else {
      disconnect();
    }
  };

  const connectionPending = controllerConnectionChallenge !== null;
  const offerGalvoScan = transportKind === USB_TRANSPORT && galvoSelected &&
    !loading && !isConnected && !connectionPending && !availableJczUsbDevices.length;
  const endpointMissing = connectionEndpointMissing(
    transportKind,
    normalizedNetworkEndpoint.host,
    normalizedNetworkEndpoint.port,
    selectedUsbDeviceId,
    selectedPort,
  );
  const serialPortMissing =
    transportKind === SERIAL_TRANSPORT &&
    !(availablePorts ?? []).some((port) => port.port_name === selectedPort && (
      serialSetup?.port.port_name !== selectedPort ||
      ((serialSetup.port.vid ?? null) === (port.vid ?? null) &&
       (serialSetup.port.pid ?? null) === (port.pid ?? null))
    ));
  const isConnectDisabled =
    endpointMissing ||
    serialPortMissing ||
    loading ||
    connectionPending ||
    (transportKind === USB_TRANSPORT && !(selectedJczDevice || selectedUsbDevice)) ||
    incompatibleUsbDriver ||
    galvoNotReady ||
    galvoFirstUsePrompt !== null;

  const visiblePorts = visibleSerialPorts(availablePorts ?? [], showAllPorts, selectedPort);
  const hiddenPortCount = hiddenSerialPortCount(availablePorts ?? [], selectedPort);

  useEffect(() => {
    if (
      isConnected ||
      setup || selectedPort !== '' ||
      activeProfile?.connection_preference?.type === 'serial'
    ) return;
    const preferredPort = preferredSerialPortName(visiblePorts);
    if (preferredPort) setSelectedPort(preferredPort);
  }, [activeProfile?.connection_preference?.type, isConnected, selectedPort, visiblePorts, setup]);

  useEffect(() => {
    if (isConnected || selectedUsbDeviceId !== '') return;
    if (setup) {
      const device = usbSetup?.device;
      if (!device?.port_numbers.length) return;
      const devices = galvoSelected ? availableJczUsbDevices : availableLihuiyuUsbDevices;
      const match = devices.find((entry) =>
        entry.vendor_id === device.vendor_id && entry.product_id === device.product_id &&
        entry.bus_id === device.bus_id && entry.port_numbers.join('.') === device.port_numbers.join('.'));
      if (match) setSelectedUsbDeviceId('needs_firmware' in match ? jczUsbDeviceId(match) : lihuiyuUsbDeviceId(match));
      return;
    }
    if (galvoSelected) {
      const first = availableJczUsbDevices[0];
      if (first) setSelectedUsbDeviceId(jczUsbDeviceId(first));
      return;
    }
    const first = availableLihuiyuUsbDevices[0];
    if (first) setSelectedUsbDeviceId(lihuiyuUsbDeviceId(first));
  }, [
    availableJczUsbDevices,
    availableLihuiyuUsbDevices,
    galvoSelected,
    isConnected,
    selectedUsbDeviceId,
    setup,
    usbSetup,
  ]);

  const stateLabels: Record<SessionState, string> = {
    disconnected: t('dialog.device_settings.state_disconnected'),
    connecting: t('dialog.device_settings.state_connecting'),
    transport_open: t('dialog.device_settings.state_opening'),
    waiting_for_banner: t('dialog.device_settings.state_waiting'),
    validating: t('dialog.device_settings.state_validating'),
    ready: t('dialog.device_settings.state_ready'),
    running: t('dialog.device_settings.state_running'),
    paused: t('dialog.device_settings.state_paused'),
    alarm: t('dialog.device_settings.state_alarm'),
    error: t('dialog.device_settings.state_error'),
  };

  const portOptions = [
    {
      value: '',
      label:
        visiblePorts.length === 0
          ? t('dialog.device_settings.no_laser_ports')
          : t('dialog.device_settings.select_port'),
    },
    ...visiblePorts.map((port) => ({
      value: port.port_name,
      label: serialPortLabel(port),
    })),
  ];

  const profileOptions = (profiles ?? []).map((profile) => ({
    value: profile.id,
    label: profile.name,
  }));

  const usbDeviceOptions = galvoSelected
    ? [
        {
          value: '',
          label:
            availableJczUsbDevices.length === 0
              ? t('controller_choice.no_jcz_usb_devices')
              : t('controller_choice.select_usb_device'),
        },
        ...availableJczUsbDevices.map((device) => ({
          value: jczUsbDeviceId(device),
          label: jczUsbDeviceLabel(device),
        })),
      ]
    : [
        {
          value: '',
          label:
            availableLihuiyuUsbDevices.length === 0
              ? t('controller_choice.no_usb_devices')
              : t('controller_choice.select_usb_device'),
        },
        ...availableLihuiyuUsbDevices.map((device) => ({
          value: lihuiyuUsbDeviceId(device),
          label: lihuiyuUsbDeviceLabel(device),
        })),
      ];

  if (!active) {
    return null;
  }
  if (remoteEnabled) {
    return (
      <div data-testid="connection-tab" className="flex flex-col gap-3 px-3">
        <LaserConnectionMode />
        <DialogNotice>{t('remote_host.remote_controls')}</DialogNotice>
      </div>
    );
  }

  const profileControl = (
    <Select
      label={t('dialog.device_settings.profile')}
      value={activeProfileId ?? ''}
      options={profileOptions}
      onChange={(v) => { setSetup(undefined); void setActiveProfile(v || null); }}
      disabled={isConnected || loading || connectionPending || (profiles ?? []).length === 0}
      selectClassName={CONNECTION_SELECT_CLASS}
    />
  );
  if (!setup && activeProfile?.firmware_type.toLowerCase() === 'bsl') {
    return (
      <div className="space-y-2 px-3" data-testid="connection-tab">
        <LaserConnectionMode />
        {profileControl}
        {(isConnected || sessionState === 'validating') && (activeProfile.galvo?.g3_import || activeProfile.galvo?.g3_focus_distance)
          && !activeProfile.galvo.other_bsl_machine && activeProfile.galvo.g3_lift_half_mm_pulses != null
          && activeProfile.galvo.sources.some(source => source.kind === 'fiber')
          && !activeProfile.rotary_enabled && activeProfile.galvo.g3_z_axis_index === 1
          && <BslHeightWizard key={activeProfile.id} profileId={activeProfile.id}
            ready={!loading && sessionState === 'ready'} />}
        {activeProfile.galvo?.g3_import && <BslParameters key={activeProfile.id} galvo={activeProfile.galvo} profileId={activeProfile.id} />}
        {activeProfile.galvo?.g3_import && <BslImportedValues record={activeProfile.galvo.g3_import} />}
        {isConnected ? (
          <div className="flex flex-wrap items-center justify-between gap-2">
            <p className="text-label text-bb-text-muted">{stateLabels[sessionState]}</p>
            <DialogButton disabled={loading} onClick={() => void disconnect()}>
              {t('dialog.device_settings.disconnect')}
            </DialogButton>
          </div>
        ) : <DiscoveryTab bslProfile onOnboard={onOnboard} onSetup={onSetup} />}
        {error && <p role="alert" className="text-label text-bb-error-fg">{wrapBackendError(error)}</p>}
      </div>
    );
  }
  return (
    <div className="space-y-2 px-3" data-testid="connection-tab">
      <LaserConnectionMode />
      <Select
        label={t('controller_choice.transport')}
        value={transportKind}
        options={[
          { value: SERIAL_TRANSPORT, label: t('controller_choice.transport_serial') },
          { value: NETWORK_TRANSPORT, label: t('controller_choice.transport_network') },
          { value: USB_TRANSPORT, label: t('controller_choice.transport_usb') },
        ]}
        onChange={(value) => setTransportKind(value as ConnectionTransportKind)}
        disabled={isConnected || connectionPending}
        selectClassName={CONNECTION_SELECT_CLASS}
      />

      {transportKind === SERIAL_TRANSPORT ? (
        <>
          <div className="flex items-center gap-1">
            <div className="min-w-0 flex-1">
              <Select
                label={t('dialog.device_settings.port')}
                value={selectedPort}
                options={portOptions}
                onChange={setSelectedPort}
                disabled={isConnected || connectionPending}
                selectClassName={CONNECTION_SELECT_CLASS}
              />
            </div>
            <IconButton
              size="xs"
              icon={<RefreshCw size={14} />}
              label={t('dialog.device_settings.refresh_ports')}
              onClick={() => void refreshPorts()}
              disabled={isConnected || connectionPending}
            />
          </div>
          {hiddenPortCount > 0 && (
            <Toggle
              label={t('dialog.device_settings.show_all_ports', { count: hiddenPortCount })}
              checked={showAllPorts}
              disabled={isConnected || connectionPending}
              onChange={setShowAllPorts}
            />
          )}
          {ruidaSelected && !loading && visiblePorts.length === 0 && (
            <DialogNotice tone={DIALOG_TONE.warning} role="status" testId="ruida-usb-no-port-hint">
              {t('controller_choice.ruida_usb_no_port_hint')}
            </DialogNotice>
          )}

          <Select
            label={t('dialog.device_settings.baud_rate')}
            value={String(baudRate)}
            options={SERIAL_BAUD_RATE_OPTIONS}
            onChange={(v) => setBaudRate(Number(v))}
            disabled={isConnected || connectionPending}
            selectClassName={CONNECTION_SELECT_CLASS}
          />
        </>
      ) : transportKind === NETWORK_TRANSPORT ? (
        <>
          <label className="flex min-h-8 items-center justify-between gap-3 text-label">
            <span className="shrink-0 text-bb-text-muted">{t('controller_choice.network_host')}</span>
            <TextInput
              labelHidden
              label={t('controller_choice.network_host')}
              value={networkHost}
              onChange={setNetworkHost}
              disabled={isConnected || connectionPending}
              placeholder={
                ruidaSelected
                  ? RUIDA_HOST_PLACEHOLDER
                  : laserPeckerSelected
                    ? LASERPECKER_HOST_PLACEHOLDER
                    : xtoolM1Selected
                      ? xtoolM1Host
                      : xtoolV2Selected
                        ? XTOOL_V2_DEFAULT_HOST
                        : xtoolD1Selected || aliencellWifiSelected ? '192.168.1.100' : GCODE_HOST_PLACEHOLDER
              }
              inputWidthClassName="min-w-[12rem]"
              data-testid="device-settings-network-host"
            />
          </label>
          <label className="flex min-h-8 items-center justify-between gap-3 text-label">
            <span className="shrink-0 text-bb-text-muted">
              {t(ruidaSelected ? 'controller_choice.udp_port' : 'controller_choice.tcp_port')}
            </span>
            <NumberStepper
              aria-label={t(ruidaSelected ? 'controller_choice.udp_port' : 'controller_choice.tcp_port')}
              min={1}
              max={65535}
              value={networkPort}
              onChange={(event) => setNetworkPort(Number(event.target.value))}
              disabled={isConnected || connectionPending}
              className={`${dialogControlClassName} w-24 text-right tabular-nums`}
              data-testid="device-settings-network-port"
            />
          </label>
        </>
      ) : (
        <>
          <div className="flex items-center gap-1">
            <div className="min-w-0 flex-1">
              <Select
                label={t('controller_choice.usb_device')}
                value={selectedUsbDeviceId}
                options={usbDeviceOptions}
                onChange={setSelectedUsbDeviceId}
                disabled={isConnected || connectionPending}
                selectClassName={CONNECTION_SELECT_CLASS}
              />
            </div>
            <IconButton
              size="xs"
              icon={<RefreshCw size={14} />}
              label={t('controller_choice.refresh_usb_devices')}
              onClick={() =>
                void (galvoSelected ? refreshJczUsbDevices() : refreshLihuiyuUsbDevices())
              }
              disabled={isConnected || connectionPending || loading}
            />
          </div>
          {!loading && (galvoSelected ? availableJczUsbDevices : availableLihuiyuUsbDevices).length === 0 && (
            <p className="text-hint text-bb-text-muted">
              {t('controller_choice.usb_serial_hint', {
                serial: t('controller_choice.transport_serial'),
              })}
            </p>
          )}
          {incompatibleUsbDriver && (
            <DialogNotice tone={DIALOG_TONE.warning} role="alert" testId="lihuiyu-windows-driver-warning">
              <p>
                {t('controller_choice.lihuiyu_windows_driver_incompatible', {
                  driver: selectedUsbDevice?.driver || t('common.unknown'),
                })}
              </p>
              <p className="mt-1">{t('controller_choice.lihuiyu_windows_driver_tradeoff')}</p>
            </DialogNotice>
          )}
        </>
      )}

      <ControllerChoiceControls disabled={isConnected} transportKind={transportKind} />

      {ruidaSelected && activeProfile && (
        <RuidaMagicKeyField
          value={activeProfile.ruida_magic_key}
          disabled={isConnected || connectionPending}
          onChange={(ruida_magic_key) => {
            void saveProfile({ ...activeProfile, ruida_magic_key });
          }}
        />
      )}

      {showAliencellSafetyNotice && (
        <DialogNotice tone={DIALOG_TONE.warning} role="status" testId="aliencell-wifi-safety-notice">
          {t('dialog.device_settings.aliencell_wifi_safety_notice')}
        </DialogNotice>
      )}

      {transportKind === USB_TRANSPORT && galvoSelected && (
        <GalvoConnectionSetup
          onSetup={onSetup}
          onScan={offerGalvoScan ? onOnboard : undefined}
          options={galvoOptions}
          onChange={setGalvoOptions}
          fieldWidthMm={activeProfile?.bed_width_mm ?? 0}
          fieldHeightMm={activeProfile?.bed_height_mm ?? 0}
          needsFirmware={selectedJczDevice?.needs_firmware === true}
          usbPath={selectedJczDevice && `${selectedJczDevice.bus_id} / ${selectedJczDevice.port_numbers.join('.')}`}
          disabled={isConnected || connectionPending || loading}
        />
      )}
      <GalvoFirstUseWarning />

      {profileControl}

      {/* One row for Connect and Disconnect: state left, button right, so the button stays put. */}
      <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
        <div className="flex min-w-0 items-center gap-2 text-label">
          <div className={`h-2 w-2 shrink-0 rounded-full ${STATE_TONE_DOT_CLASS[connectionTone]}`} data-testid="device-settings-connection-dot" />
          <span className="text-bb-text-muted">
            {connectionRunState ? t(`panels.machine.status.run_state.${connectionRunState}`) : stateLabels[sessionState]}
          </span>
        </div>
        <DialogButton
          tone={isConnected ? DIALOG_TONE.secondary : DIALOG_TONE.primary}
          onClick={handleConnect}
          disabled={!isConnected && isConnectDisabled}
        >
          {isConnected ? t('dialog.device_settings.disconnect') : t('dialog.device_settings.connect')}
        </DialogButton>
      </div>

      {((isConnected && runtimeControllerModel === 'xtool_v2') ||
        (!isConnected &&
          transportKind === NETWORK_TRANSPORT &&
          xtoolV2Selected &&
          Boolean(error?.includes(XTOOL_V2_PAIRING_REQUIRED)))) && (
        <div className="flex flex-wrap items-center justify-end gap-2">
          {isConnected && runtimeControllerModel === 'xtool_v2' && (
            <DialogButton
              tone={DIALOG_TONE.secondary}
              onClick={() => void xtoolV2Measure()}
              disabled={loading}
              data-testid="device-settings-xtool-v2-measure"
            >
              {t('panels.machine.laser.xtool_v2_measure')}
            </DialogButton>
          )}
          {!isConnected &&
            transportKind === NETWORK_TRANSPORT &&
            xtoolV2Selected &&
            Boolean(error?.includes(XTOOL_V2_PAIRING_REQUIRED)) && (
              <DialogButton
                tone={DIALOG_TONE.primary}
                onClick={() => {
                  setNetworkHost(normalizedNetworkEndpoint.host);
                  setNetworkPort(normalizedNetworkEndpoint.port);
                  void pairXToolV2(normalizedNetworkEndpoint.host, normalizedNetworkEndpoint.port);
                }}
                disabled={isConnectDisabled}
                data-testid="device-settings-xtool-v2-pair"
              >
                {t('dialog.device_settings.xtool_v2_pair')}
              </DialogButton>
            )}
        </div>
      )}

      {active && isConnected && !remoteEnabled && <ExperimentalDriverLink onOpen={onDiagnostics} />}

      {error && (
        <DialogNotice tone={DIALOG_TONE.error} role="alert" testId="device-settings-connection-error">
          {wrapBackendError(error)}
        </DialogNotice>
      )}

      {transportKind === SERIAL_TRANSPORT && !isConnected && (
        <ManualSerialConnection
          portName={selectedPort}
          baudRate={baudRate}
          disabled={connectionPending || (Boolean(serialSetup) && serialPortMissing)}
        />
      )}

      {!isConnected && !offerGalvoScan && (
        <div className="border-t border-bb-border pt-2">
          <Button
            tone="default"
            onClick={onOnboard}
            disabled={connectionPending}
            data-testid="connection-tab-laser-not-listed"
          >
            {t('dialog.onboarding.title_scan')}
          </Button>
        </div>
      )}
    </div>
  );
}

function MachineTab({
  active,
  onCloseGuardChange,
}: {
  active: boolean;
  onCloseGuardChange: (guard: CloseGuard | null) => void;
}) {
  const { t } = useTranslation();
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  const profiles = useMachineStore((s) => s.profiles);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const saveProfile = useMachineStore((s) => s.saveProfile);
  const activeProfile = profiles.find((p) => p.id === activeProfileId);

  const [draftsByProfileId, setDraftsByProfileId] = useState<
    Record<
      string,
      {
        draft: MachineProfile;
        dirty: boolean;
      }
    >
  >({});

  useEffect(() => {
    setDraftsByProfileId((current) => {
      const next: Record<string, { draft: MachineProfile; dirty: boolean }> = {};
      let changed = Object.keys(current).length !== profiles.length;

      for (const profile of profiles) {
        const existing = current[profile.id];
        if (!existing) {
          next[profile.id] = { draft: cloneProfile(profile), dirty: false };
          changed = true;
          continue;
        }

        if (!existing.dirty && !sameProfileSnapshot(existing.draft, profile)) {
          next[profile.id] = { draft: cloneProfile(profile), dirty: false };
          changed = true;
          continue;
        }

        next[profile.id] = existing;
      }

      return changed ? next : current;
    });
  }, [profiles]);

  const currentDraft = activeProfileId ? draftsByProfileId[activeProfileId] : undefined;
  const editProfile = currentDraft?.draft ?? (activeProfile ? cloneProfile(activeProfile) : null);
  const speedTimeUnit = useSpeedTimeUnit(editProfile);

  const updateField = <K extends keyof MachineProfile>(field: K, value: MachineProfile[K]) => {
    if (!activeProfileId || !editProfile) return;
    const draft = { ...editProfile, [field]: value };
    setDraftsByProfileId((current) => ({
      ...current,
      [activeProfileId]: {
        draft,
        dirty: !sameProfileSnapshot(draft, activeProfile),
      },
    }));
  };

  const updateFields = (patch: Partial<MachineProfile>) => {
    if (!activeProfileId || !editProfile) return;
    const draft = { ...editProfile, ...patch };
    setDraftsByProfileId((current) => ({
      ...current,
      [activeProfileId]: {
        draft,
        dirty: !sameProfileSnapshot(draft, activeProfile),
      },
    }));
  };

  const handleSave = useCallback(async (): CloseGuardResult => {
    if (!editProfile) return true;
    try {
      await saveProfile(editProfile);
      setDraftsByProfileId((current) => ({
        ...current,
        [editProfile.id]: {
          draft: cloneProfile(editProfile),
          dirty: false,
        },
      }));
      return true;
    } catch {
      // Store already surfaced the error; preserve the current edits.
      return false;
    }
  }, [editProfile, saveProfile]);

  const handleDiscard = useCallback(() => {
    if (!activeProfileId || !activeProfile) return;
    setDraftsByProfileId((current) => ({
      ...current,
      [activeProfileId]: {
        draft: cloneProfile(activeProfile),
        dirty: false,
      },
    }));
  }, [activeProfile, activeProfileId]);

  useEffect(() => {
    if (currentDraft?.dirty) {
      onCloseGuardChange({
        save: handleSave,
        discard: handleDiscard,
      });
      return () => onCloseGuardChange(null);
    }
    onCloseGuardChange(null);
    return undefined;
  }, [currentDraft?.dirty, handleDiscard, handleSave, onCloseGuardChange]);

  const originOptions = [
    { value: 'bottom_left', label: t('dialog.device_settings.origin_bottom_left') },
    { value: 'top_left', label: t('dialog.device_settings.origin_top_left') },
    { value: 'top_right', label: t('dialog.device_settings.origin_top_right') },
  ];
  const ruidaTableAxisOptions = [
    { value: 'disabled', label: t('dialog.machine_profile.none') },
    { value: 'z', label: 'Z' },
    { value: 'u', label: 'U' },
  ];

  const runtime = useMachineStore(s => s.connectionPreview ? null : s.capabilities);
  const model = useMachineStore(s => s.connectionPreview ? null : s.runtimeControllerModel);
  const sessionState = useMachineStore(s => s.sessionState);
  const [rotaryTurning, setRotaryTurning] = useState(false);
  const [rotaryTurnError, setRotaryTurnError] = useState<string | null>(null);
  if (!active) {
    return null;
  }

  const features = machineCapabilities(editProfile, model, runtime);
  const isRuida = features.driver === 'ruida';
  const canTestGalvoRotary =
    features.galvoRotary &&
    sessionState === 'ready' &&
    (model === 'bsl' || model === 'jcz_lmc');
  const canTestGcodeRotary =
    !features.galvoRotary &&
    !isRuida &&
    !features.lihuiyu &&
    features.rotary &&
    sessionState === 'ready' &&
    runtime?.supports_rotary === true;

  const handleGalvoRotaryTestTurn = async (direction: 1 | -1) => {
    if (!editProfile || rotaryTurning) return;
    const spr = editProfile.galvo_rotary_steps_per_rotation ?? 3200;
    const steps = Math.round(spr) * direction;
    setRotaryTurning(true);
    setRotaryTurnError(null);
    try {
      await machineService.galvoRotaryTurn(steps, spr);
    } catch (error) {
      setRotaryTurnError(backendErrorMessage(error));
    } finally {
      setRotaryTurning(false);
    }
  };

  const handleGcodeRotaryTestTurn = async (direction: 1 | -1) => {
    if (!editProfile || rotaryTurning) return;
    setRotaryTurning(true);
    setRotaryTurnError(null);
    try {
      await machineService.gcodeRotaryTestTurn(direction, {
        axis: editProfile.rotary_axis ?? ROTARY_AXIS_Y,
        mmPerRotation: editProfile.rotary_mm_per_rotation ?? 50,
        reverseDirection: editProfile.rotary_reverse_direction ?? false,
      });
    } catch (error) {
      setRotaryTurnError(backendErrorMessage(error));
    } finally {
      setRotaryTurning(false);
    }
  };
  if (!editProfile) {
    return (
      <div className="px-3 pt-5" data-testid="machine-tab">
        <EmptyState title={t('dialog.device_settings.no_active_profile')} />
      </div>
    );
  }

  return (
    <div data-testid="machine-tab">
      <div className="space-y-1 px-3">
        <NumberInput
          label={labelWithUnit(t('dialog.device_settings.bed_width'), lengthUnitLabel(displayUnit))}
          value={roundDisplayLength(mmToDisplay(editProfile.bed_width_mm, displayUnit), displayUnit)}
          onChange={(v) => updateField('bed_width_mm', displayToMm(v, displayUnit))}
          min={mmToDisplay(1, displayUnit)}
          max={mmToDisplay(BED_DIMENSION_MAX_MM, displayUnit)}
          step={lengthStep(displayUnit, 1, 0.05)}
        />
        <NumberInput
          label={labelWithUnit(t('dialog.device_settings.bed_height'), lengthUnitLabel(displayUnit))}
          value={roundDisplayLength(mmToDisplay(editProfile.bed_height_mm, displayUnit), displayUnit)}
          onChange={(v) => updateField('bed_height_mm', displayToMm(v, displayUnit))}
          min={mmToDisplay(1, displayUnit)}
          max={mmToDisplay(BED_DIMENSION_MAX_MM, displayUnit)}
          step={lengthStep(displayUnit, 1, 0.05)}
        />
        <MachineSpeedUnit value={editProfile.speed_time_unit} onChange={v => updateField('speed_time_unit', v)} />
        <NumberInput
          label={labelWithUnit(
            t('dialog.device_settings.max_speed'),
            speedUnitLabel(displayUnit, speedTimeUnit),
          )}
          value={speedInputValue(editProfile.max_speed_mm_min, displayUnit, speedTimeUnit)}
          onChange={(v) =>
            updateField('max_speed_mm_min', displaySpeedToMmMin(v, displayUnit, speedTimeUnit))
          }
          min={speedInputValue(100, displayUnit, speedTimeUnit)}
          max={editProfile.galvo ? undefined : speedInputValue(50000, displayUnit, speedTimeUnit)}
          step={speedStepForUnit(displayUnit, speedTimeUnit)}
        />
        <NumberInput
          label={t('dialog.device_settings.max_power')}
          value={editProfile.max_power_percent}
          onChange={(v) => updateField('max_power_percent', v)}
          min={1}
          max={100}
        />
        {!features.galvo && (<>
          <Toggle
            label={t('dialog.device_settings.homing')}
            checked={editProfile.homing_enabled}
            onChange={(v) => updateField('homing_enabled', v)}
          />
          <HomeOnConnectSetting value={editProfile.home_on_connect ?? false} onChange={(v) => updateField('home_on_connect', v)} />
          <Select
            label={t('dialog.device_settings.origin')}
            value={editProfile.origin ?? 'bottom_left'}
            options={originOptions}
            onChange={(v) => updateField('origin', v as MachineProfile['origin'])}
          />
        </>)}
        <Toggle
          label={t('dialog.device_settings.job_checklist')}
          checked={editProfile.job_checklist ?? false}
          onChange={(v) => updateField('job_checklist', v)}
        />
        <Toggle
          label={t('dialog.device_settings.frame_continuously')}
          checked={editProfile.frame_continuously ?? false}
          onChange={(v) => updateField('frame_continuously', v)}
        />
        {!features.galvo && (<>
          {isRuida ? (
            <>
              <Select
                label={t('dialog.machine_profile.ruida_table_axis')}
                value={editProfile.ruida_table_axis ?? 'disabled'}
                options={ruidaTableAxisOptions}
                onChange={(v) =>
                  updateFields({
                    supports_z_moves: false,
                    ruida_table_axis: v as MachineProfile['ruida_table_axis'],
                  })
                }
              />
              {(editProfile.ruida_table_axis ?? 'disabled') !== 'disabled' && (
                <NumberInput
                  label={labelWithUnit(
                    t('dialog.machine_profile.ruida_table_feed'),
                    speedUnitLabel(displayUnit, speedTimeUnit),
                  )}
                  value={speedInputValue(editProfile.z_move_feed_mm_min ?? 300, displayUnit, speedTimeUnit)}
                  onChange={(v) =>
                    updateField('z_move_feed_mm_min', Math.max(1, displaySpeedToMmMin(v, displayUnit, speedTimeUnit)))
                  }
                  min={speedInputValue(1, displayUnit, speedTimeUnit)}
                  step={speedStepForUnit(displayUnit, speedTimeUnit)}
                />
              )}
            </>
          ) : (
            <>
              <Toggle
                label={t('dialog.device_settings.laser_on_framing')}
                checked={editProfile.laser_on_when_framing ?? false}
                onChange={(v) => updateField('laser_on_when_framing', v)}
              />
              <Toggle
                label={t('dialog.device_settings.enable_laser_fire_button')}
                checked={editProfile.enable_laser_fire_button ?? false}
                onChange={(v) => updateField('enable_laser_fire_button', v)}
              />
              {(editProfile.enable_laser_fire_button ?? false) && (
                <NumberInput
                  label={t('dialog.device_settings.default_fire_power_percent')}
                  value={editProfile.default_fire_power_percent ?? 1}
                  onChange={(v) =>
                    updateField('default_fire_power_percent', Math.min(100, Math.max(0.1, v)))
                  }
                  min={0.1}
                  max={100}
                  step={0.1}
                />
              )}
            </>
          )}
          <NumberInput
            label={t('dialog.device_settings.tab_pulse_width')}
            value={editProfile.tab_pulse_width_ms ?? 0}
            onChange={(v) => updateField('tab_pulse_width_ms', v)}
            min={0}
            max={10000}
            step={1}
          />
          <Toggle
            label={t('dialog.device_settings.cnc_machine')}
            checked={editProfile.cnc_machine ?? false}
            onChange={(v) => updateField('cnc_machine', v)}
          />
        </>)}
      </div>

      {!features.galvo && !isRuida && !features.lihuiyu && (
        <DeviceSection testId="z-axis-settings" title={t('dialog.device_settings.z_axis')}>
          <ZAxisFields
            profile={editProfile}
            displayUnit={displayUnit}
            speedTimeUnit={speedTimeUnit}
            onChangeSupportsZ={(v) => updateField('supports_z_moves', v)}
            onChangeFeed={(v) => updateField('z_move_feed_mm_min', v)}
            onChangeMode={(v) => updateField('z_mode', v)}
            onChangeReverse={(v) => updateField('z_reverse_direction', v)}
            onChangeOptimize={(v) => updateField('optimize_z_moves', v)}
          />
        </DeviceSection>
      )}

      {features.genericGalvoZProfile && editProfile.galvo && (() => {
        const zAxis: GalvoZAxisConfig = {
          ...DEFAULT_GALVO_Z_AXIS,
          ...(editProfile.galvo.z_axis ?? {}),
        };
        const updateZAxis = (patch: Partial<GalvoZAxisConfig>) => {
          if (!editProfile.galvo) return;
          updateField('galvo', {
            ...editProfile.galvo,
            z_axis: { ...zAxis, ...patch },
          });
        };
        const maxLimitMm = features.bsl ? BSL_Z_MAX_DOWN_MM : 200;
        return (
          <DeviceSection testId="galvo-z-axis-settings" title={t('dialog.device_settings.galvo_z_axis')}>
            <Toggle
              testId="galvo-z-axis-enabled-toggle"
              label={t('dialog.device_settings.galvo_z_axis_enable')}
              checked={zAxis.enabled}
              onChange={(enabled) => updateZAxis({ enabled })}
              className="w-full"
              labelFirst
            />
            {zAxis.enabled && (
              <>
                {features.bsl && (
                  <div className={WARNING_BOX_CLASS}>
                    {t('dialog.device_settings.galvo_z_axis_bsl_note', { max: BSL_Z_MAX_DOWN_MM })}
                  </div>
                )}
                <NumberInput
                  testId="galvo-z-axis-steps-per-mm"
                  label={t('dialog.device_settings.galvo_z_axis_steps_per_mm')}
                  value={zAxis.steps_per_mm}
                  onChange={(v) => updateZAxis({ steps_per_mm: Math.max(1, v) })}
                  min={1}
                  max={100000}
                  step={10}
                />
                <NumberInput
                  testId="galvo-z-axis-max-travel"
                  label={labelWithUnit(
                    t('dialog.device_settings.galvo_z_axis_max_travel'),
                    lengthUnitLabel(displayUnit),
                  )}
                  value={roundDisplayLength(
                    mmToDisplay(Math.min(zAxis.max_travel_mm, maxLimitMm), displayUnit),
                    displayUnit,
                  )}
                  onChange={(v) =>
                    updateZAxis({
                      max_travel_mm: Math.min(maxLimitMm, Math.max(0.5, displayToMm(v, displayUnit))),
                    })
                  }
                  min={mmToDisplay(0.5, displayUnit)}
                  max={roundDisplayLength(mmToDisplay(maxLimitMm, displayUnit), displayUnit)}
                  step={lengthStep(displayUnit, 1, 0.05)}
                />
                {!features.bsl && (
                  <Toggle
                    testId="galvo-z-axis-reverse-toggle"
                    label={t('dialog.device_settings.galvo_z_axis_reverse')}
                    checked={zAxis.reverse}
                    onChange={(reverse) => updateZAxis({ reverse })}
                    className="w-full"
                    labelFirst
                  />
                )}
              </>
            )}
          </DeviceSection>
        );
      })()}

      {(features.rotary || editProfile.rotary_enabled) && (
        <DeviceSection testId="rotary-settings" title={t('dialog.device_settings.rotary_attachment')}>
          {isRuida ? (
            <RuidaRotarySection
              profile={editProfile}
              displayUnit={displayUnit}
              sessionState={sessionState}
              connectedToRuida={model === 'ruida'}
              updateField={updateField}
            />
          ) : (
            <>
          <Toggle
            label={t('dialog.device_settings.enable_rotary')}
            checked={editProfile.rotary_enabled ?? false}
            onChange={(v) => updateField('rotary_enabled', v)}
            className="w-full"
            labelFirst
          />
          {features.rotary && editProfile.rotary_enabled && (
            <>
              <div className={WARNING_BOX_CLASS}>
                {t(
                  features.galvoRotary
                    ? 'dialog.device_settings.galvo_rotary_safety'
                    : 'dialog.device_settings.rotary_safety',
                )}
              </div>
              <Select
                label={t('dialog.device_settings.rotary_type')}
                value={editProfile.rotary_type ?? ROTARY_TYPE_ROLLER}
                options={[
                  {
                    value: ROTARY_TYPE_ROLLER,
                    label: t('dialog.device_settings.rotary_type_roller'),
                  },
                  {
                    value: ROTARY_TYPE_CHUCK,
                    label: t('dialog.device_settings.rotary_type_chuck'),
                  },
                ]}
                onChange={(v) => updateField('rotary_type', v as 'roller' | 'chuck')}
              />
              {features.galvoRotary ? (
                <>
                  <NumberInput
                    label={t('dialog.device_settings.galvo_rotary_steps_per_rotation')}
                    value={editProfile.galvo_rotary_steps_per_rotation ?? 3200}
                    onChange={(v) => updateField('galvo_rotary_steps_per_rotation', v)}
                    min={1}
                    step={100}
                  />
                  <NumberInput
                    label={labelWithUnit(
                      t('dialog.device_settings.galvo_rotary_strip_width'),
                      lengthUnitLabel(displayUnit),
                    )}
                    value={roundDisplayLength(
                      mmToDisplay(editProfile.galvo_rotary_strip_width_mm ?? 5, displayUnit),
                      displayUnit,
                    )}
                    onChange={(v) =>
                      updateField('galvo_rotary_strip_width_mm', displayToMm(v, displayUnit))
                    }
                    min={mmToDisplay(0.5, displayUnit)}
                    step={lengthStep(displayUnit, 0.5, 0.02)}
                  />
                  <Tooltip label={t('dialog.device_settings.galvo_rotary_overlap_hint')}>
                    <div>
                      <NumberInput
                        testId="device-galvo-rotary-overlap"
                        label={labelWithUnit(
                          t('dialog.device_settings.galvo_rotary_overlap'),
                          lengthUnitLabel(displayUnit),
                        )}
                        value={roundDisplayLength(
                          mmToDisplay(editProfile.galvo_rotary_overlap_mm ?? 0, displayUnit),
                          displayUnit,
                        )}
                        onChange={(v) =>
                          updateField(
                            'galvo_rotary_overlap_mm',
                            Math.min(2, Math.max(0, displayToMm(v, displayUnit))),
                          )
                        }
                        min={0}
                        max={roundDisplayLength(mmToDisplay(2, displayUnit), displayUnit)}
                        step={lengthStep(displayUnit, 0.02, 0.001)}
                      />
                    </div>
                  </Tooltip>
                  <Toggle
                    testId="device-galvo-rotary-whole-shapes"
                    label={t('dialog.device_settings.galvo_rotary_run_whole_shapes')}
                    checked={editProfile.galvo_rotary_run_whole_shapes ?? false}
                    onChange={(v) => updateField('galvo_rotary_run_whole_shapes', v)}
                    className="w-full"
                    labelFirst
                  />
                  {editProfile.galvo_rotary_run_whole_shapes && (
                    <NumberInput
                      testId="device-galvo-rotary-max-shape-size"
                      label={labelWithUnit(
                        t('dialog.device_settings.galvo_rotary_max_shape_size'),
                        lengthUnitLabel(displayUnit),
                      )}
                      value={roundDisplayLength(
                        mmToDisplay(
                          editProfile.galvo_rotary_max_shape_size_mm &&
                            editProfile.galvo_rotary_max_shape_size_mm > 0
                            ? editProfile.galvo_rotary_max_shape_size_mm
                            : (editProfile.galvo_rotary_strip_width_mm ?? 5),
                          displayUnit,
                        ),
                        displayUnit,
                      )}
                      onChange={(v) =>
                        updateField(
                          'galvo_rotary_max_shape_size_mm',
                          Math.max(0, displayToMm(v, displayUnit)),
                        )
                      }
                      min={0}
                      step={lengthStep(displayUnit, 0.5, 0.02)}
                    />
                  )}
                </>
              ) : (
                <>
                  <Select
                    label={t('dialog.device_settings.rotary_axis')}
                    value={editProfile.rotary_axis ?? ROTARY_AXIS_Y}
                    options={[
                      { value: ROTARY_AXIS_X, label: t('dialog.device_settings.rotary_axis_x') },
                      { value: ROTARY_AXIS_Y, label: t('dialog.device_settings.rotary_axis_y') },
                      { value: ROTARY_AXIS_Z, label: t('dialog.device_settings.rotary_axis_z') },
                      ...((features.rotaryAxisA || editProfile.rotary_axis === ROTARY_AXIS_A)
                        ? [{ value: ROTARY_AXIS_A, label: t('dialog.device_settings.rotary_axis_a') }]
                        : []),
                    ]}
                    onChange={(v) => updateField('rotary_axis', v as MachineProfile['rotary_axis'])}
                  />
                  <NumberInput
                    label={labelWithUnit(
                      t('dialog.device_settings.rotary_mm_per_rotation'),
                      lengthUnitLabel(displayUnit),
                    )}
                    value={roundDisplayLength(
                      mmToDisplay(editProfile.rotary_mm_per_rotation ?? 50, displayUnit),
                      displayUnit,
                    )}
                    onChange={(v) => updateField('rotary_mm_per_rotation', displayToMm(v, displayUnit))}
                    min={mmToDisplay(0.001, displayUnit)}
                    step={lengthStep(displayUnit, 0.1, 0.005)}
                  />
                </>
              )}
              {(editProfile.rotary_type ?? ROTARY_TYPE_ROLLER) === ROTARY_TYPE_ROLLER && (
                <NumberInput
                  label={labelWithUnit(
                    t('dialog.device_settings.rotary_roller_diameter'),
                    lengthUnitLabel(displayUnit),
                  )}
                  value={roundDisplayLength(
                    mmToDisplay(editProfile.rotary_roller_diameter_mm ?? 16, displayUnit),
                    displayUnit,
                  )}
                  onChange={(v) =>
                    updateField('rotary_roller_diameter_mm', displayToMm(v, displayUnit))
                  }
                  min={mmToDisplay(0.001, displayUnit)}
                  step={lengthStep(displayUnit, 0.1, 0.005)}
                />
              )}
              <NumberInput
                label={labelWithUnit(
                  t('dialog.device_settings.rotary_object_diameter'),
                  lengthUnitLabel(displayUnit),
                )}
                value={roundDisplayLength(
                  mmToDisplay(editProfile.rotary_object_diameter_mm ?? 75, displayUnit),
                  displayUnit,
                )}
                onChange={(v) =>
                  updateField('rotary_object_diameter_mm', displayToMm(v, displayUnit))
                }
                min={mmToDisplay(0.001, displayUnit)}
                step={lengthStep(displayUnit, 0.1, 0.005)}
              />
              <div className="text-hint text-bb-text-muted">
                {t('dialog.device_settings.rotary_circumference', {
                  value: roundDisplayLength(
                    mmToDisplay(
                      Math.PI * (editProfile.rotary_object_diameter_mm ?? 75),
                      displayUnit,
                    ),
                    displayUnit,
                  ),
                  unit: lengthUnitLabel(displayUnit),
                })}
              </div>
              {features.galvoRotary && (
                <Toggle
                  label={t('dialog.device_settings.galvo_rotary_front_to_back')}
                  checked={editProfile.galvo_rotary_front_to_back ?? false}
                  onChange={(v) => updateField('galvo_rotary_front_to_back', v)}
                  className="w-full"
                  labelFirst
                />
              )}
              <Toggle
                label={t('dialog.device_settings.rotary_reverse')}
                checked={editProfile.rotary_reverse_direction ?? false}
                onChange={(v) => updateField('rotary_reverse_direction', v)}
                className="w-full"
                labelFirst
              />
              {!features.galvoRotary && (editProfile.rotary_axis ?? ROTARY_AXIS_Y) === ROTARY_AXIS_Z && (
                <div className="text-hint text-bb-text-muted">
                  {t('dialog.device_settings.rotary_z_note')}
                </div>
              )}
              {(canTestGalvoRotary || canTestGcodeRotary) && (
                <div className="space-y-1 pt-1" data-testid="rotary-test-turn-controls">
                  <div className="flex gap-1.5">
                    <Button
                      size="compact"
                      data-testid="rotary-test-turn-forward"
                      disabled={rotaryTurning}
                      onClick={() =>
                        void (canTestGalvoRotary
                          ? handleGalvoRotaryTestTurn(1)
                          : handleGcodeRotaryTestTurn(1))
                      }
                    >
                      {t('dialog.device_settings.galvo_rotary_test_turn')}
                    </Button>
                    <Button
                      size="compact"
                      data-testid="rotary-test-turn-reverse"
                      disabled={rotaryTurning}
                      onClick={() =>
                        void (canTestGalvoRotary
                          ? handleGalvoRotaryTestTurn(-1)
                          : handleGcodeRotaryTestTurn(-1))
                      }
                    >
                      {t('dialog.device_settings.galvo_rotary_test_reverse')}
                    </Button>
                  </div>
                  {rotaryTurnError && (
                    <div className="text-hint text-bb-error">{rotaryTurnError}</div>
                  )}
                </div>
              )}
            </>
          )}
            </>
          )}
        </DeviceSection>
      )}

      <DeviceSection title={t('dialog.device_settings.camera_metadata')}>
        <TextInput
          label={t('dialog.device_settings.selected_camera')}
          value={editProfile.selected_camera_id ?? ''}
          onChange={(v) => updateField('selected_camera_id', v.trim() ? v.trim() : null)}
        />
        <CameraMetadataRow
          label={t('dialog.device_settings.calibration')}
          present={editProfile.camera_calibration !== null}
          onClear={() => updateField('camera_calibration', null)}
        />
        <CameraMetadataRow
          label={t('dialog.device_settings.alignment')}
          present={editProfile.camera_alignment !== null}
          onClear={() => updateField('camera_alignment', null)}
        />
      </DeviceSection>

      {!features.galvo && !isRuida && (
        <DeviceSection title={t('dialog.device_settings.output_policy')}>
          <Toggle
            label={t('dialog.device_settings.constant_power')}
            checked={editProfile.use_constant_power ?? false}
            onChange={(v) => updateField('use_constant_power', v)}
          />
          <Toggle
            label={t('dialog.device_settings.emit_s_every_g1')}
            checked={editProfile.emit_s_every_g1 ?? false}
            onChange={(v) => updateField('emit_s_every_g1', v)}
          />
          <NumberInput
            label={t('dialog.device_settings.s_value_max')}
            value={editProfile.s_value_max ?? 1000}
            onChange={(v) => updateField('s_value_max', Math.max(1, Math.round(v)))}
            min={1}
            step={1}
          />
          <Toggle
            label={t('dialog.device_settings.use_g0_for_overscan')}
            checked={editProfile.use_g0_for_overscan ?? true}
            onChange={(v) => updateField('use_g0_for_overscan', v)}
          />
          <SerialAdvancedFields
            profile={editProfile}
            showGrblJogMode={features.grbl}
            onChangeDtrMode={(mode) => updateField('serial_dtr_mode', mode)}
            onChangeGrblJogMode={(mode) => updateField('grbl_jog_mode', mode)}
          />
        </DeviceSection>
      )}

      <DeviceSection title={t('dialog.device_settings.calibration')}>
        <Toggle
          label={t('dialog.device_settings.enable_dot_width')}
          checked={editProfile.enable_dot_width ?? false}
          onChange={(v) => updateField('enable_dot_width', v)}
          className="w-full"
          labelFirst
        />
        {(editProfile.enable_dot_width ?? false) && (
          <NumberInput
            label={labelWithUnit(
              t('dialog.device_settings.dot_width'),
              lengthUnitLabel(displayUnit),
            )}
            value={roundDisplayLength(
              mmToDisplay(editProfile.dot_width_mm ?? 0, displayUnit),
              displayUnit,
            )}
            onChange={(v) => updateField('dot_width_mm', displayToMm(v, displayUnit))}
            min={mmToDisplay(0, displayUnit)}
            max={mmToDisplay(1, displayUnit)}
            step={lengthStep(displayUnit, 0.01, 0.0005)}
          />
        )}
        {!features.galvo && (<>
          <LaserOffsetFields
            profile={editProfile}
            displayUnit={displayUnit}
            onChangeEnabled={(v) => updateField('enable_laser_offset', v)}
            onChangeX={(v) => updateField('laser_offset_x', v)}
            onChangeY={(v) => updateField('laser_offset_y', v)}
          />
          <Toggle
            label={t('dialog.device_settings.enable_scanning_offset')}
            checked={editProfile.enable_scanning_offset ?? false}
            onChange={(v) => updateField('enable_scanning_offset', v)}
          />
          {(editProfile.enable_scanning_offset ?? false) && (
            <ScanningOffsetTable
              speedTimeUnit={speedTimeUnit}
              entries={editProfile.scanning_offsets ?? []}
              onChange={(entries) => updateField('scanning_offsets', entries)}
            />
          )}
        </>)}
      </DeviceSection>

      {activeProfile?.galvo && <GalvoSourceLimits profile={activeProfile} />}
      {activeProfile?.galvo && (features.jcz || features.bsl) && (
        <GalvoHardwareTuningCard profile={activeProfile} bsl={features.bsl} jcz={features.jcz} />
      )}
      {activeProfile?.galvo && <GalvoIoSettingsCard profile={activeProfile} />}

      <div className="flex justify-end px-3 pt-4">
        <DialogButton
          tone={DIALOG_TONE.primary}
          data-testid="machine-save-btn"
          onClick={() => void handleSave()}
        >
          {t('common.save')}
        </DialogButton>
      </div>
    </div>
  );
}

function ScanningOffsetTable({
  speedTimeUnit,
  entries,
  onChange,
}: {
  speedTimeUnit: ReturnType<typeof useSpeedTimeUnit>;
  entries: ScanningOffsetEntry[];
  onChange: (entries: ScanningOffsetEntry[]) => void;
}) {
  const { t } = useTranslation();
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  const handleAdd = () => {
    onChange([...entries, { speed_mm_min: 1000, offset_mm: 0.1 }]);
  };

  const handleRemove = (index: number) => {
    onChange(entries.filter((_, i) => i !== index));
  };

  const handleUpdate = (index: number, field: keyof ScanningOffsetEntry, value: number) => {
    const updated = entries.map((entry, i) => (i === index ? { ...entry, [field]: value } : entry));
    onChange(updated);
  };

  return (
    <div className="space-y-1 pb-1" data-testid="scanning-offset-table">
      <div className="flex gap-2 text-hint font-medium text-bb-text-muted">
        <span className="flex-1">
          {labelWithUnit(
            t('dialog.device_settings.speed'),
            speedUnitLabel(displayUnit, speedTimeUnit),
          )}
        </span>
        <span className="flex-1">
          {labelWithUnit(t('dialog.device_settings.offset'), lengthUnitLabel(displayUnit))}
        </span>
        <span className="w-7" />
      </div>
      {entries.map((entry, i) => (
        <div key={i} className="flex items-center gap-2">
          <NumberStepper
            value={speedInputValue(entry.speed_mm_min, displayUnit, speedTimeUnit)}
            onChange={(e) =>
              handleUpdate(
                i,
                'speed_mm_min',
                displaySpeedToMmMin(parseFloat(e.target.value) || 0, displayUnit, speedTimeUnit),
              )
            }
            containerClassName="min-w-0 flex-1"
            className={`${dialogControlClassName} w-full text-right tabular-nums`}
            min={0}
            step={speedStepForUnit(displayUnit, speedTimeUnit)}
          />
          <NumberStepper
            value={roundDisplayLength(mmToDisplay(entry.offset_mm, displayUnit), displayUnit)}
            onChange={(e) =>
              handleUpdate(
                i,
                'offset_mm',
                displayToMm(parseFloat(e.target.value) || 0, displayUnit),
              )
            }
            containerClassName="min-w-0 flex-1"
            className={`${dialogControlClassName} w-full text-right tabular-nums`}
            step={lengthStep(displayUnit, 0.01, 0.0005)}
          />
          <IconButton
            size="xs"
            icon={<X size={14} />}
            label={t('dialog.device_settings.remove_entry')}
            onClick={() => handleRemove(i)}
          />
        </div>
      ))}
      <DialogButton onClick={handleAdd}>{t('dialog.device_settings.add_entry')}</DialogButton>
    </div>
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

function GrblTab() {
  return <GrblMachineSettingsEditor />;
}

function ControllerTab() {
  const { t } = useTranslation();
  const [info, setInfo] = useState<Record<string, string>>({});
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;

    setLoading(true);
    setError(null);
    machineService
      .getControllerInfo()
      .then((i) => {
        if (cancelled) return;
        setInfo(normalizeStringRecord(i));
        setLoading(false);
      })
      .catch((err) => {
        if (cancelled) return;
        setInfo({});
        setError(formatErrorMessage(err));
        setLoading(false);
      });

    return () => {
      cancelled = true;
    };
  }, []);

  const entries = Object.entries(info).sort(([a], [b]) => a.localeCompare(b));

  return (
    <div className="px-3" data-testid="controller-tab">
      {loading ? (
        <div className="pt-4 text-center text-label text-bb-text-muted">
          {t('dialog.device_settings.loading_controller_info')}
        </div>
      ) : error ? (
        <div className="pt-4 text-center text-label text-bb-error-fg" data-testid="controller-error">
          {error}
        </div>
      ) : entries.length === 0 ? (
        <div className="pt-2">
          <EmptyState title={t('dialog.device_settings.no_controller_info')} />
        </div>
      ) : (
        <div className="divide-y divide-bb-border">
          {entries.map(([key, value]) => (
            <div key={key} className="flex min-h-8 items-center justify-between gap-2 py-0.5 text-label">
              <span className="text-bb-text-muted">{key}</span>
              <span className="font-mono text-bb-text">{value}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

function isBslUsbCandidate({ identity, transport_kind }: Pick<DiscoveryCandidate, 'identity' | 'transport_kind'>): boolean {
  return transport_kind === 'usb_packet' && identity.vendor_id === 0x04b4 && identity.product_id === 0x1004;
}

function DiscoveryTab({ bslProfile = false, onBslAdded, onSetup, onOnboard }: {
  bslProfile?: boolean; onBslAdded?: () => void; onSetup: (target: ControllerSetup) => void; onOnboard: () => void;
}) {
  const { t } = useTranslation();
  const discoveryState = useMachineStore((s) => s.discoveryState) ?? {
    phase: 'idle' as const,
    status_text: t('dialog.device_settings.waiting_for_connection'),
    candidates: [],
    scanned_serial_count: 0,
    scanned_tcp_count: 0,
    scanned_usb_count: 0,
    started_at: null,
    completed_at: null,
  };
  const loading = useMachineStore((s) => s.loading);
  const refreshDiscoveryState = useMachineStore((s) => s.refreshDiscoveryState);
  const startDiscovery = useMachineStore((s) => s.startDiscovery);
  const cancelDiscovery = useMachineStore((s) => s.cancelDiscovery);
  const connectCandidate = useMachineStore((s) => s.connectCandidate);
  const bootstrapProfileFromCandidate = useMachineStore((s) => s.bootstrapProfileFromCandidate);
  const candidateActionInFlightRef = useRef(false);
  const candidates = bslProfile ? discoveryState.candidates.filter(isBslUsbCandidate) : discoveryState.candidates;
  const hasBslCandidate = candidates.some(isBslUsbCandidate);
  const sessionState = useMachineStore((s) => s.sessionState);
  const requestedScan = useRef(false);
  useEffect(() => {
    if (bslProfile && !requestedScan.current) {
      requestedScan.current = true;
      void startDiscovery();
    }
  }, [bslProfile, startDiscovery]);
  // Status is read directly over USB.
  const [hasBslStatus, setHasBslStatus] = useState(false);
  useEffect(() => {
    if (!hasBslCandidate) return;
    let current = true;
    void machineService.bslStatusAvailable().then(
      available => { if (current) setHasBslStatus(available); },
      () => { if (current) setHasBslStatus(false); },
    );
    return () => { current = false; };
  }, [hasBslCandidate]);
  const bslNoControlLabel = hasBslStatus
    ? 'dialog.device_settings.bsl_status_read_only'
    : 'dialog.device_settings.bsl_identification_only';
  const [pendingCandidateId, setPendingCandidateId] = useState<string | null>(null);
  // The board whose row setup was opened on. One card at a time, under that row.
  // Every scan names the boards anew, so the board is known by its USB port.
  const [bslSetupFor, setBslSetupFor] = useState<string | null>(null);
  const [bslConnectFailure, setBslConnectFailure] = useState<{
    key: string;
    sendable: GalvoSetupRecord | null;
  } | null>(null);
  const bslConnectSeqRef = useRef(0);
  useEffect(() => () => { bslConnectSeqRef.current += 1; }, []);
  const onboarding = useOnboardingHost();
  const windowsCaptureUnavailable = isUsbCaptureUnsupportedPlatform();
  const boardKey = (candidate: DiscoveryCandidate) => candidate.identity.usb_path || candidate.id;
  const bslSetupOpen = bslSetupFor !== null && candidates.some((candidate) => boardKey(candidate) === bslSetupFor);

  const runCandidateAction = async (candidateId: string, action: () => CandidateAction) => {
    if (candidateActionInFlightRef.current || loading) return;
    candidateActionInFlightRef.current = true;
    setPendingCandidateId(candidateId);
    try {
      await action();
    } finally {
      candidateActionInFlightRef.current = false;
      setPendingCandidateId(null);
    }
  };

  const connectDiscoveryCandidate = async (candidate: DiscoveryCandidate) => {
    const seq = ++bslConnectSeqRef.current;
    const key = boardKey(candidate);
    if (isBslUsbCandidate(candidate)) setBslConnectFailure(null);
    await connectCandidate(candidate.id);
    if (bslConnectSeqRef.current !== seq) return;
    if (!isBslUsbCandidate(candidate)) return;
    const { error: connectError, lastConnectRecordId } = useMachineStore.getState();
    if (!connectError) {
      setBslConnectFailure(null);
      return;
    }
    const sendable = await (
      onboardingService.galvoSetup?.(lastConnectRecordId ?? undefined).catch(() => null)
      ?? Promise.resolve(null)
    );
    if (bslConnectSeqRef.current !== seq) return;
    setBslConnectFailure({ key, sendable });
  };

  const openBslHandshakeReview = () => {
    if (!bslConnectFailure?.sendable) return;
    const dossier = { ...blankDossier(), brand_and_model: '', motion_kind: 'galvo' as const };
    onboarding.openReview(
      dossier,
      bslConnectFailure.sendable.fingerprint ?? null,
      bslConnectFailure.sendable.record_id ?? null,
      onSetup,
    );
  };

  return (
    // Embedded in the Connection tab for a BSL profile, the header spans the row like a section.
    <div data-testid="discovery-tab" className={bslProfile ? '-mx-3' : undefined}>
      <DialogSectionHeader
        title={t('dialog.device_settings.device_discovery')}
        description={bslProfile ? undefined : discoveryState.status_text}
        actions={
          <>
            <DialogButton onClick={() => void refreshDiscoveryState()}>
              {t('dialog.device_settings.refresh')}
            </DialogButton>
            <DialogButton
              tone={DIALOG_TONE.primary}
              disabled={loading}
              onClick={() => void startDiscovery()}
            >
              {t('dialog.device_settings.scan')}
            </DialogButton>
            {discoveryState.phase === 'scanning' && (
              <DialogButton onClick={() => void cancelDiscovery()}>
                {t('common.cancel')}
              </DialogButton>
            )}
          </>
        }
      />

      <div className="space-y-2 px-3 pt-2">
      {!bslProfile && <div className="text-hint text-bb-text-muted">
        {t('dialog.device_settings.discovery_counts', {
          serial: discoveryState.scanned_serial_count,
          tcp: discoveryState.scanned_tcp_count,
          usb: discoveryState.scanned_usb_count,
        })}
      </div>}

      {candidates.length === 0 ? (
        <EmptyState
          title={t(bslProfile && discoveryState.phase === 'completed'
            ? 'controller_choice.no_usb_devices'
            : 'dialog.device_settings.no_discovery_candidates')}
          action={
            discoveryState.phase === 'completed' ? (
              <Button
                className="mt-1"
                onClick={onOnboard}
                data-testid="discovery-tab-laser-not-listed"
              >
                {t('panels.machine.preset.laser_not_listed')}
              </Button>
            ) : undefined
          }
        />
      ) : (
        <div className="space-y-2">
          {import.meta.env.DEV && hasBslCandidate && !bslProfile && (
            <BslUsbInspection key={discoveryState.completed_at} hasSdk={hasBslStatus} />
          )}
          <div className="divide-y divide-bb-border">
          {candidates.map((candidate) => {
            // The backend words this entry in English. Use the catalog so the
            // name and the reason follow the app language.
            const isBsl = isBslUsbCandidate(candidate);
            const bslStatusConnection = isBsl && candidate.controller_model === 'bsl' && !candidate.unsupported_reason;
            const displayName = !isBsl
              ? candidate.identity.display_name
              : bslStatusConnection
                ? t('dialog.device_settings.bsl_galvo_laser_usb')
                : `${t('dialog.device_settings.bsl_usb_device')} (04b4:1004)`;
            const unsupportedReason = isBsl && candidate.unsupported_reason
              ? t(bslNoControlLabel)
              : candidate.unsupported_reason;
            return (
            <div key={candidate.id} data-testid="discovery-candidate" className="space-y-1.5 py-2.5">
              <div className="flex items-start justify-between gap-2">
                <div className="min-w-0">
                  <div className="truncate text-label font-medium text-bb-text">
                    {displayName}
                  </div>
                  {!bslProfile && <>
                    <div className="text-hint text-bb-text-muted">
                      {candidate.controller_family} / {candidate.controller_model} /{' '}
                      {candidate.transport_kind}
                    </div>
                    <div className="text-hint text-bb-text-muted">{candidate.status_text}</div>
                  </>}
                  {bslProfile && candidates.length > 1 && (
                    <div className="text-hint text-bb-text-muted">{candidate.identity.usb_path}</div>
                  )}
                  {bslStatusConnection && (
                    <div className="text-hint text-bb-text-muted">{t('dialog.device_settings.bsl_sdk_status_only')}</div>
                  )}
                </div>
                {!bslProfile && candidate.controller_model !== 'unknown' && (
                  <div className="whitespace-nowrap text-hint tabular-nums text-bb-text-muted">
                    {(candidate.confidence * 100).toFixed(0)}%
                  </div>
                )}
              </div>
              <div className="flex flex-wrap gap-1.5">
                {/* A galvo laser needs more than a bare profile, so it gets its own setup. */}
                {!bslProfile && isBsl && <DialogButton
                  disabled={bslSetupOpen}
                  onClick={() => setBslSetupFor(boardKey(candidate))}
                >
                  {t('dialog.device_settings.bsl_setup_this_laser')}
                </DialogButton>}
                {!bslProfile && !isBsl && <DialogButton
                  disabled={loading || pendingCandidateId === candidate.id}
                  onClick={() =>
                    void runCandidateAction(candidate.id, () =>
                      bootstrapProfileFromCandidate(candidate.id, candidate.identity.display_name),
                    )
                  }
                >
                  {t('dialog.device_settings.bootstrap_profile')}
                </DialogButton>}
                <DialogButton
                  tone={DIALOG_TONE.primary}
                  disabled={
                    loading ||
                    pendingCandidateId !== null ||
                    ACTIVE_CONNECTION_STATES.includes(sessionState) ||
                    candidate.product_tier === 'unavailable' ||
                    Boolean(candidate.unsupported_reason?.trim())
                  }
                  aria-describedby={
                    candidate.unsupported_reason
                      ? `discovery-unsupported-${candidate.id}`
                      : undefined
                  }
                  onClick={() =>
                    void runCandidateAction(candidate.id, () => connectDiscoveryCandidate(candidate))
                  }
                >
                  {t('dialog.device_settings.connect')}
                </DialogButton>
              </div>
              {/* Why Connect is unavailable, readable while the button is disabled. */}
              {unsupportedReason && (
                <div
                  id={`discovery-unsupported-${candidate.id}`}
                  className="text-hint text-bb-warning-fg"
                >
                  {unsupportedReason}
                </div>
              )}
              {isBsl && bslConnectFailure?.key === boardKey(candidate) && (
                <DialogNotice tone={DIALOG_TONE.warning} testId="bsl-connect-escalation">
                  <div className="space-y-2">
                    <p>
                      {t(windowsCaptureUnavailable
                        ? 'dialog.device_settings.bsl_connect_escalation_non_windows'
                        : 'dialog.device_settings.bsl_connect_escalation_windows')}
                    </p>
                    <div className="flex flex-wrap gap-1.5">
                      {!windowsCaptureUnavailable && (
                        <DialogButton
                          tone={DIALOG_TONE.primary}
                          onClick={onOnboard}
                          data-testid="bsl-connect-open-capture"
                        >
                          {t('dialog.device_settings.bsl_setup_open_capture_wizard')}
                        </DialogButton>
                      )}
                      {bslConnectFailure.sendable && (
                        <DialogButton
                          onClick={openBslHandshakeReview}
                          data-testid="bsl-connect-send-handshake"
                        >
                          {t('dialog.device_settings.bsl_connect_send_handshake')}
                        </DialogButton>
                      )}
                    </div>
                  </div>
                </DialogNotice>
              )}
              {/* Opens on the row that was clicked, so it cannot land out of view. */}
              {isBsl && bslSetupFor === boardKey(candidate) && <div className="pt-1">
                <BslSetup
                  key={boardKey(candidate)}
                  usbPath={candidate.identity.usb_path || undefined}
                  onOnboard={(model) => onboarding.open(onSetup, undefined, model)}
                  onSetup={(target) => { setBslSetupFor(null); onSetup(target); }}
                  onClose={() => setBslSetupFor(null)}
                  onAdded={onBslAdded}
                />
              </div>}
            </div>
            );
          })}
          </div>
          {discoveryState.phase === 'completed' && (
            <div className="flex flex-wrap justify-center gap-2 pt-2">
              {!candidates.some((candidate) => candidate.controller_model !== 'unknown') && (
                <Button
                  onClick={onOnboard}
                  data-testid="discovery-tab-laser-not-listed"
                >
                  {t('panels.machine.preset.laser_not_listed')}
                </Button>
              )}
              <Button
                tone="quiet"
                onClick={onOnboard}
                data-testid="discovery-record-missing-feature"
              >
                {t('dialog.device_settings.record_laser_or_feature')}
              </Button>
            </div>
          )}
        </div>
      )}
      </div>
    </div>
  );
}

function ProfilesTab({ onConnect, onOnboard, bslSetupRequest, onBslSetupShown, preset }: {
  preset?: Extract<ControllerSetup, { kind: 'preset' }>;
  onConnect: (target: ControllerSetup) => void;
  /** Set by a hand-over of a galvo laser, which opens galvo setup. */
  bslSetupRequest?: number;
  onBslSetupShown?: (request: number) => void;
  onOnboard: ReturnType<typeof useOnboardingHost>['open'];
}) {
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
  const profileFeatures = machineCapabilities(editingProfile);
  const [isDirty, setIsDirty] = useState(false);
  const [bslSetupOpen, setBslSetupOpen] = useState(false);
  // The machine chosen from the presets that setup was opened for, if any.
  const [galvoPresetName, setGalvoPresetName] = useState<string | undefined>();
  const bslSetupCard = useRef<HTMLDivElement>(null);
  const openGalvoSetup = (presetName?: string) => {
    // An open card keeps going: a new one would find the laser busy while the
    // first still reads it. Bring the open card into view instead.
    if (bslSetupOpen) {
      if (presetName) setGalvoPresetName(presetName);
      bslSetupCard.current?.scrollIntoView?.({ block: 'nearest' });
      return;
    }
    setGalvoPresetName(presetName);
    setBslSetupOpen(true);
  };
  useEffect(() => {
    if (bslSetupRequest === undefined) return;
    setGalvoPresetName(undefined);
    setBslSetupOpen(true);
    onBslSetupShown?.(bslSetupRequest);
  }, [bslSetupRequest, onBslSetupShown]);
  const [pendingDiscardAction, setPendingDiscardAction] = useState<PendingProfileAction | null>(
    null,
  );
  const [deviceFileReview, setDeviceFileReview] = useState<DeviceFileImportReport | null>(null);
  const [deviceFileImporting, setDeviceFileImporting] = useState(false);
  const [deviceFileError, setDeviceFileError] = useState<string | null>(null);
  const editingProfileExists =
    editingProfile !== null && profiles.some((profile) => profile.id === editingProfile.id);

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
      setEditingProfile(cloneProfile(refreshed));
    }
  }, [profiles, editingProfile, isDirty]);

  const createNewProfile = () => {
    const newProfile: MachineProfile = {
      id: crypto.randomUUID(),
      name: t('dialog.device_settings.new_profile'),
      preset_id: null,
      preset_version: null,
      bed_width_mm: 400,
      bed_height_mm: 400,
      max_speed_mm_min: 3000,
      max_power_percent: 100,
      s_value_max: 1000,
      homing_enabled: true,
      default_baud_rate: 115200,
      firmware_type: 'GRBL',
      notes: '',
      origin: 'bottom_left',
      laser_offset_x: 0,
      laser_offset_y: 0,
      enable_laser_offset: false,
      swap_xy: false,
      selected_camera_id: null,
      camera_calibration: null,
      camera_alignment: null,
      job_checklist: false,
      frame_continuously: false,
      laser_on_when_framing: false,
      tab_pulse_width_ms: 0,
      cnc_machine: false,
      use_constant_power: false,
      emit_s_every_g1: false,
      use_g0_for_overscan: true,
      air_assist_on_gcode: 'M7',
      air_assist_off_gcode: 'M9',
      air_assist_on_delay_ms: 0,
      job_header_gcode: '',
      job_footer_gcode: '',
      transfer_mode: 'buffered',
      preferred_default_origin: null,
      enable_dot_width: false,
      dot_width_mm: 0,
      enable_scanning_offset: false,
      scanning_offsets: [],
      supports_z_moves: false,
      z_move_feed_mm_min: 300,
      z_mode: 'relative_temporary',
      z_reverse_direction: false,
      optimize_z_moves: false,
      enable_laser_fire_button: false,
      default_fire_power_percent: 1,
    };
    setEditingProfile(newProfile);
    setIsDirty(true);
  };

  const importProfileFromPath = async (path: string) => {
    try {
      const importedProfile = await machineService.importMachineProfile(path);
      await loadProfiles();
      setEditingProfile(cloneProfile(importedProfile));
      setIsDirty(false);
      useNotificationStore
        .getState()
        .push(
          `${t('menus.file.import')} ${t('dialog.device_settings.profile')}: ${importedProfile.name}`,
          'success',
        );
    } catch (error) {
      useNotificationStore
        .getState()
        .push(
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
    if (action.type === 'import' || action.type === 'connect') {
      // A preset handover can leave this editor mounted after Discard.
      if (isDirty) {
        const savedProfile = editingProfile
          ? profiles.find((profile) => profile.id === editingProfile.id)
          : null;
        setEditingProfile(savedProfile ? cloneProfile(savedProfile) : null);
        setIsDirty(false);
      }
      if (action.type === 'connect') onConnect(action.target);
      else void importProfileFromPath(action.path);
      return;
    }
    setEditingProfile(cloneProfile(action.profile));
    setIsDirty(false);
  };

  const requestDiscardableAction = (action: PendingProfileAction) => {
    if (!isDirty) {
      runDiscardAction(action);
      return;
    }
    setPendingDiscardAction(action);
  };

  const onboardFromProfile = (model: string, select: (id: string) => void) =>
    onOnboard(target => {
      if (target.kind === 'preset') select(target.id);
      else requestDiscardableAction({ type: 'connect', target });
    }, undefined, model);

  const handleNewProfile = () => {
    requestDiscardableAction({ type: 'new' });
  };

  const handleImport = async () => {
    try {
      const path = await machineService.pickMachineProfileImportPath();
      if (path) requestDiscardableAction({ type: 'import', path });
    } catch (error) {
      useNotificationStore
        .getState()
        .push(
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
      useNotificationStore
        .getState()
        .push(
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
        setEditingProfile(cloneProfile(imported[0]));
        setIsDirty(false);
      }
      setDeviceFileReview(null);
      useNotificationStore
        .getState()
        .push(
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
      useNotificationStore
        .getState()
        .push(
          `${t('menus.file.export')} ${t('dialog.device_settings.profile')}: ${editingProfile.name}`,
          'success',
        );
    } catch (error) {
      useNotificationStore
        .getState()
        .push(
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

  const handleSave = async (): Promise<boolean> => {
    if (!editingProfile) return true;
    try {
      await saveProfile(editingProfile);
      setIsDirty(false);
      return true;
    } catch {
      // Store already surfaced the error; preserve the current edits.
      return false;
    }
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
    setEditingProfile(cloneProfile(profile));
    setIsDirty(false);
    void loadProfiles();
  };

  const updateField = <K extends keyof MachineProfile>(field: K, value: MachineProfile[K]) => {
    if (!editingProfile) return;
    const draft = { ...editingProfile, [field]: value };
    setEditingProfile(draft);
    setIsDirty(!sameProfileSnapshot(draft, profiles.find(profile => profile.id === draft.id)));
  };
  const originOptions = [
    { value: 'bottom_left', label: t('dialog.device_settings.origin_bottom_left') },
    { value: 'top_left', label: t('dialog.device_settings.origin_top_left') },
    { value: 'top_right', label: t('dialog.device_settings.origin_top_right') },
  ];
  const transferModeOptions = [
    { value: 'buffered', label: t('dialog.device_settings.transfer_buffered') },
    { value: 'synchronous', label: t('dialog.device_settings.transfer_synchronous') },
  ];
  const airCommandOptions = [
    { value: 'M7', label: 'M7' },
    { value: 'M8', label: 'M8' },
    { value: 'custom', label: t('dialog.device_settings.custom') },
  ];

  const handleBslSetupTarget = (target: ControllerSetup) => {
    setBslSetupOpen(false);
    requestDiscardableAction({ type: 'connect', target });
  };

  const openRecordFeature = () => {
    const targetProfile =
      editingProfile ??
      profiles.find((p) => p.id === activeProfileId) ??
      (profiles.length === 1 ? profiles[0] : undefined);
    const launch = (previousReportId?: string) => {
      onOnboard(onConnect, undefined, targetProfile?.name, {
        mode: 'followup',
        motionKind: targetProfile?.galvo ? 'galvo' : undefined,
        previousReportId,
      });
    };
    const targetName = targetProfile?.name.trim().toLowerCase();
    if (!targetName || !onboardingService.listLasers) {
      launch();
      return;
    }
    void onboardingService.listLasers()
      .then((lasers) => {
        const sameName = lasers.filter(
          (laser) => laser.brand_and_model.trim().toLowerCase() === targetName,
        );
        const uniqueReportId =
          sameName.length === 1 ? sameName[0].last_report_id?.trim() || undefined : undefined;
        launch(uniqueReportId);
      })
      .catch(() => {
        launch();
      });
  };

  return (
    <div className="px-3" data-testid="profiles-tab">
      {preset && !editingProfile && !bslSetupOpen && (
        <div className="mb-3 space-y-2 text-label">
          <strong>{preset.name}</strong>
          {preset.galvo
            ? <DialogButton onClick={() => openGalvoSetup(preset.name)}>{t('dialog.device_settings.bsl_setup_this_laser')}</DialogButton>
            : <p>{t('dialog.onboarding.choose_profile')}</p>}
        </div>
      )}
      {bslSetupOpen && <div ref={bslSetupCard} className="pb-3">
        <BslSetup
          presetName={galvoPresetName}
          onSetup={handleBslSetupTarget}
          onOnboard={(model) => onOnboard(handleBslSetupTarget, undefined, model ?? galvoPresetName)}
          onClose={() => setBslSetupOpen(false)}
        />
      </div>}
      {pendingDiscardAction && (
        <div className="pb-3">
          <DialogNotice
            tone={DIALOG_TONE.warning}
            actions={
              <>
                <DialogButton tone={DIALOG_TONE.quiet} onClick={() => setPendingDiscardAction(null)}>
                  {t('dialog.device_settings.keep_editing')}
                </DialogButton>
                <DialogButton tone={DIALOG_TONE.secondary} onClick={handleConfirmDiscard}>
                  {t('dialog.device_settings.discard')}
                </DialogButton>
              </>
            }
          >
            {t('dialog.device_settings.discard_unsaved')}
          </DialogNotice>
        </div>
      )}
      <div className="flex min-h-[250px] gap-3">
        {/* Left column: Profile list */}
        <div className="flex w-44 shrink-0 flex-col gap-1.5 border-r border-bb-border pr-3">
          <ul className="flex-1 space-y-0.5 overflow-y-auto">
            {profiles.map((profile) => {
              const selected = editingProfile?.id === profile.id;
              return (
                <li key={profile.id}>
                  <button onClick={() => handleSelectProfile(profile)}
                    type="button"
                    aria-current={selected ? 'true' : undefined}
                    className={`w-full rounded-bb-control px-2 py-1.5 text-left text-label transition-colors ${
                      selected
                        ? 'bg-bb-accent/[0.14] font-medium text-bb-accent'
                        : 'text-bb-text-soft hover:bg-bb-hover hover:text-bb-text'
                    }`}
                  >
                    {profile.name}
                    {profile.id === activeProfileId && (
                      <span className="ml-1 text-hint text-bb-text-muted">{t('dialog.device_settings.active_marker')}</span>
                    )}
                  </button>
                </li>
              );
            })}
          </ul>
          <DialogButton tone={DIALOG_TONE.primary} onClick={handleNewProfile}>
            {t('dialog.device_settings.new')}
          </DialogButton>
          <DialogButton onClick={() => openGalvoSetup()} disabled={bslSetupOpen}>
            {t('dialog.device_settings.bsl_setup')}
          </DialogButton>
          <DialogButton
            tone={DIALOG_TONE.quiet}
            onClick={openRecordFeature}
            data-testid="profiles-record-feature"
          >
            {t('dialog.device_settings.record_laser_or_feature')}
          </DialogButton>
          <DialogButton
            onClick={() => void handleImportDeviceFile()}
            data-testid="import-device-file-button"
          >
            {t('dialog.machine_profile.import_device_file')}
          </DialogButton>
          <div className="flex flex-wrap items-center justify-center gap-1.5">
            <ToolButton label={t('menus.file.import')} icon={<Upload size={16} aria-hidden />}
              onClick={() => void handleImport()} />
            <ToolButton label={t('menus.file.export')} icon={<Download size={16} aria-hidden />}
              onClick={() => void handleExport()}
              disabled={!editingProfileExists || isDirty} />
          </div>
        </div>

        {/* Right column: Edit form */}
        <div className="min-w-0 flex-1 overflow-y-auto">
          {editingProfile ? (
            <div>
              <div className="space-y-1 px-3">
              <TextInput
                label={t('dialog.device_settings.name')}
                value={editingProfile.name}
                onChange={(v) => updateField('name', v)}
              />
              <NumberInput
                label={labelWithUnit(
                  t('dialog.device_settings.width_mm'),
                  lengthUnitLabel(displayUnit),
                )}
                value={roundDisplayLength(
                  mmToDisplay(editingProfile.bed_width_mm, displayUnit),
                  displayUnit,
                )}
                onChange={(v) => updateField('bed_width_mm', displayToMm(v, displayUnit))}
                min={mmToDisplay(1, displayUnit)}
                max={mmToDisplay(BED_DIMENSION_MAX_MM, displayUnit)}
                step={lengthStep(displayUnit, 1, 0.05)}
              />
              <NumberInput
                label={labelWithUnit(
                  t('dialog.device_settings.height_mm'),
                  lengthUnitLabel(displayUnit),
                )}
                value={roundDisplayLength(
                  mmToDisplay(editingProfile.bed_height_mm, displayUnit),
                  displayUnit,
                )}
                onChange={(v) => updateField('bed_height_mm', displayToMm(v, displayUnit))}
                min={mmToDisplay(1, displayUnit)}
                max={mmToDisplay(BED_DIMENSION_MAX_MM, displayUnit)}
                step={lengthStep(displayUnit, 1, 0.05)}
              />
              <MachineSpeedUnit value={editingProfile.speed_time_unit} onChange={v => updateField('speed_time_unit', v)} />
              <NumberInput
                label={labelWithUnit(
                  t('dialog.device_settings.max_speed_short'),
                  speedUnitLabel(displayUnit, speedTimeUnit),
                )}
                value={speedInputValue(editingProfile.max_speed_mm_min, displayUnit, speedTimeUnit)}
                onChange={(v) =>
                  updateField(
                    'max_speed_mm_min',
                    displaySpeedToMmMin(v, displayUnit, speedTimeUnit),
                  )
                }
                min={speedInputValue(100, displayUnit, speedTimeUnit)}
                max={editingProfile.galvo ? undefined : speedInputValue(50000, displayUnit, speedTimeUnit)}
                step={speedStepForUnit(displayUnit, speedTimeUnit)}
              />
              <NumberInput
                label={t('dialog.device_settings.max_power_short')}
                value={editingProfile.max_power_percent}
                onChange={(v) => updateField('max_power_percent', v)}
                min={1}
                max={100}
              />
              {!profileFeatures.galvo && (<>
              <Toggle
                label={t('dialog.device_settings.homing')}
                checked={editingProfile.homing_enabled}
                onChange={(v) => updateField('homing_enabled', v)}
              />
              <HomeOnConnectSetting value={editingProfile.home_on_connect ?? false} onChange={(v) => updateField('home_on_connect', v)} />
              <Select
                label={t('dialog.device_settings.baud_rate')}
                value={String(editingProfile.default_baud_rate)}
                options={SERIAL_BAUD_RATE_OPTIONS}
                onChange={(v) => updateField('default_baud_rate', Number(v))}
              />
              </>)}
              <TextInput
                label={t('dialog.device_settings.firmware')}
                value={editingProfile.firmware_type}
                onChange={(v) => updateField('firmware_type', v)}
              />
              {!profileFeatures.galvo && (<>
              <Select
                label={t('dialog.device_settings.origin')}
                value={editingProfile.origin ?? 'bottom_left'}
                options={originOptions}
                onChange={(v) => updateField('origin', v as MachineProfile['origin'])}
              />
              </>)}
              <TextInput
                label={t('dialog.device_settings.notes')}
                value={editingProfile.notes}
                onChange={(v) => updateField('notes', v)}
              />
              </div>
              <DeviceSection testId="machine-preset-section" title={t('panels.machine.preset.title')}>
                <MachinePresetPanel
                  inSection
                  presetRequest={preset}
                  onOnboard={onboardFromProfile}
                  profile={editingProfile}
                  profileExists={profiles.some((profile) => profile.id === editingProfile.id)}
                  dirty={isDirty}
                  onApplied={handlePresetApplied}
                  onGalvoSetup={openGalvoSetup}
                />
              </DeviceSection>
              <DeviceSection title={t('dialog.device_settings.camera_metadata')}>
                  <TextInput
                    label={t('dialog.device_settings.selected_camera')}
                    value={editingProfile.selected_camera_id ?? ''}
                    onChange={(v) => updateField('selected_camera_id', v.trim() ? v.trim() : null)}
                  />
                  <CameraMetadataRow
                    label={t('dialog.device_settings.calibration')}
                    present={editingProfile.camera_calibration !== null}
                    onClear={() => updateField('camera_calibration', null)}
                  />
                  <CameraMetadataRow
                    label={t('dialog.device_settings.alignment')}
                    present={editingProfile.camera_alignment !== null}
                    onClear={() => updateField('camera_alignment', null)}
                  />
              </DeviceSection>
              {!profileFeatures.galvo && profileFeatures.driver !== 'ruida' && (<>
              <DeviceSection title={t('dialog.device_settings.output_policy')}>
                  <Toggle
                    label={t('dialog.device_settings.constant_power')}
                    checked={editingProfile.use_constant_power ?? false}
                    onChange={(v) => updateField('use_constant_power', v)}
                  />
                  <Toggle
                    label={t('dialog.device_settings.laser_on_framing')}
                    checked={editingProfile.laser_on_when_framing ?? false}
                    onChange={(v) => updateField('laser_on_when_framing', v)}
                  />
                  <Toggle
                    label={t('dialog.device_settings.enable_laser_fire_button')}
                    checked={editingProfile.enable_laser_fire_button ?? false}
                    onChange={(v) => updateField('enable_laser_fire_button', v)}
                  />
                  {(editingProfile.enable_laser_fire_button ?? false) && (
                    <NumberInput
                      label={t('dialog.device_settings.default_fire_power_percent')}
                      value={editingProfile.default_fire_power_percent ?? 1}
                      onChange={(v) =>
                        updateField('default_fire_power_percent', Math.min(100, Math.max(0.1, v)))
                      }
                      min={0.1}
                      max={100}
                      step={0.1}
                    />
                  )}
                  <Toggle
                    label={t('dialog.device_settings.emit_s_every_g1')}
                    checked={editingProfile.emit_s_every_g1 ?? false}
                    onChange={(v) => updateField('emit_s_every_g1', v)}
                  />
                  <NumberInput
                    label={t('dialog.device_settings.s_value_max')}
                    value={editingProfile.s_value_max ?? 1000}
                    onChange={(v) => updateField('s_value_max', Math.max(1, Math.round(v)))}
                    min={1}
                    step={1}
                  />
                  <Toggle
                    label={t('dialog.device_settings.use_g0_for_overscan')}
                    checked={editingProfile.use_g0_for_overscan ?? true}
                    onChange={(v) => updateField('use_g0_for_overscan', v)}
                  />
                  {airAssistMode(editingProfile) === 'gcode' && (
                    <>
                      <Select
                        label={t('dialog.device_settings.air_command')}
                        value={
                          (editingProfile.air_assist_on_gcode ?? 'M7').trim() === 'M8'
                            ? 'M8'
                            : (editingProfile.air_assist_on_gcode ?? 'M7').trim() === 'M7'
                              ? 'M7'
                              : 'custom'
                        }
                        options={airCommandOptions}
                        onChange={(v) => {
                          if (v === 'M7' || v === 'M8') updateField('air_assist_on_gcode', v);
                        }}
                      />
                      <TextInput
                        label={t('dialog.device_settings.air_on_gcode')}
                        value={editingProfile.air_assist_on_gcode ?? 'M7'}
                        onChange={(v) => updateField('air_assist_on_gcode', v)}
                      />
                      <TextInput
                        label={t('dialog.device_settings.air_off_gcode')}
                        value={editingProfile.air_assist_off_gcode ?? 'M9'}
                        onChange={(v) => updateField('air_assist_off_gcode', v)}
                      />
                      <NumberInput
                        label={t('dialog.device_settings.air_delay')}
                        value={editingProfile.air_assist_on_delay_ms ?? 0}
                        onChange={(v) =>
                          updateField('air_assist_on_delay_ms', Math.max(0, Math.round(v)))
                        }
                        min={0}
                        step={50}
                      />
                    </>
                  )}
                  <TextArea
                    label={t('dialog.device_settings.job_header')}
                    value={editingProfile.job_header_gcode ?? ''}
                    onChange={(v) => updateField('job_header_gcode', v)}
                    monospace
                    describedBy={START_END_GCODE_HELP_ID}
                  />
                  <TextArea
                    label={t('dialog.device_settings.job_footer')}
                    value={editingProfile.job_footer_gcode ?? ''}
                    onChange={(v) => updateField('job_footer_gcode', v)}
                    monospace
                    describedBy={START_END_GCODE_HELP_ID}
                  />
                  <div id={START_END_GCODE_HELP_ID} className="text-hint text-bb-text-muted">
                    {t('dialog.device_settings.header_footer_help')}
                  </div>
                  <Select
                    label={t('dialog.device_settings.streaming')}
                    value={editingProfile.transfer_mode ?? 'buffered'}
                    options={transferModeOptions}
                    onChange={(v) =>
                      updateField('transfer_mode', v as MachineProfile['transfer_mode'])
                    }
                  />
                  {(editingProfile.transfer_mode ?? 'buffered') === 'synchronous' && (
                    <div className="text-hint text-bb-warning-fg">
                      {t('dialog.device_settings.synchronous_warning')}
                    </div>
                  )}
                  <SerialAdvancedFields
                    profile={editingProfile}
                    showGrblJogMode={profileFeatures.grbl}
                    onChangeDtrMode={(mode) => updateField('serial_dtr_mode', mode)}
                    onChangeGrblJogMode={(mode) => updateField('grbl_jog_mode', mode)}
                  />
              </DeviceSection>
              </>)}
              <DeviceSection title={t('dialog.device_settings.calibration')}>
                  <Toggle
                    label={t('dialog.device_settings.enable_dot_width')}
                    checked={editingProfile.enable_dot_width ?? false}
                    onChange={(v) => updateField('enable_dot_width', v)}
                    className="w-full"
                    labelFirst
                  />
                  {(editingProfile.enable_dot_width ?? false) && (
                    <NumberInput
                      label={labelWithUnit(
                        t('dialog.device_settings.dot_width'),
                        lengthUnitLabel(displayUnit),
                      )}
                      value={roundDisplayLength(
                        mmToDisplay(editingProfile.dot_width_mm ?? 0, displayUnit),
                        displayUnit,
                      )}
                      onChange={(v) => updateField('dot_width_mm', displayToMm(v, displayUnit))}
                      min={mmToDisplay(0, displayUnit)}
                      max={mmToDisplay(1, displayUnit)}
                      step={lengthStep(displayUnit, 0.01, 0.0005)}
                    />
                  )}
                  {!profileFeatures.galvo && (<>
                  <LaserOffsetFields
                    profile={editingProfile}
                    displayUnit={displayUnit}
                    onChangeEnabled={(v) => updateField('enable_laser_offset', v)}
                    onChangeX={(v) => updateField('laser_offset_x', v)}
                    onChangeY={(v) => updateField('laser_offset_y', v)}
                  />
                  <Toggle
                    label={t('dialog.device_settings.enable_scanning_offset')}
                    checked={editingProfile.enable_scanning_offset ?? false}
                    onChange={(v) => updateField('enable_scanning_offset', v)}
                  />
                  {(editingProfile.enable_scanning_offset ?? false) && (
                    <ScanningOffsetTable
                      speedTimeUnit={speedTimeUnit}
                      entries={editingProfile.scanning_offsets ?? []}
                      onChange={(entries) => updateField('scanning_offsets', entries)}
                    />
                  )}
                  </>)}
              </DeviceSection>
            </div>
          ) : (
            <div className="px-3 pt-5">
              <EmptyState title={t('dialog.device_settings.select_profile')} />
            </div>
          )}
        </div>
      </div>

      {/* Action buttons */}
      {editingProfile && (
        <div className="flex flex-wrap justify-end gap-2 pt-4">
          <DialogButton tone={DIALOG_TONE.primary} onClick={() => void handleSave()}>
            {t('common.save')}
          </DialogButton>
          <DialogButton
            tone={DIALOG_TONE.danger}
            onClick={handleDelete}
            disabled={!editingProfileExists || editingProfile.id === activeProfileId}
          >
            {t('dialog.device_settings.delete')}
          </DialogButton>
          <DialogButton
            onClick={handleSetActive}
            disabled={editingProfile.id === activeProfileId}
          >
            {t('dialog.device_settings.set_active')}
          </DialogButton>
        </div>
      )}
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
    </div>
  );
}
