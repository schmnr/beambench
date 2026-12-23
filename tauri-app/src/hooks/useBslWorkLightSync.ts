import { useEffect, useRef } from 'react';
import {
  cancelQueuedBslWorkLight,
  clearBslWorkLightConnection,
  syncBslWorkLightOnConnect,
} from '../services/bslWorkLight';
import { backendErrorMessage } from '../i18n/errors';
import { machineService } from '../services/machineService';
import { notifyMachineError } from '../services/usbAccess';
import { useMachineStore } from '../stores/machineStore';
import { useRemoteHostStore } from '../stores/remoteHostStore';
import { useBslStatusOnly } from './useBslStatusOnly';

/**
 * Sync a known G3 laser's camera work light to its saved state as soon as
 * the machine connects and reports idle — even while the app is still in
 * Design mode — so switching into Run mode does not trigger a surprise light
 * change.
 */
export function useBslWorkLightSync(): void {
  const remote = useRemoteHostStore((s) => s.enabled);
  const sessionState = useMachineStore((s) => s.sessionState);
  const connectionPreview = useMachineStore((s) => s.connectionPreview);
  const runtimeControllerModel = useMachineStore((s) => s.runtimeControllerModel);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const profiles = useMachineStore((s) => s.profiles);

  const activeProfile = Array.isArray(profiles)
    ? profiles.find((profile) => profile.id === activeProfileId)
    : undefined;
  const bslProfile = activeProfile?.firmware_type === 'bsl' && activeProfile.galvo ? activeProfile : null;
  const statusOnly = useBslStatusOnly(bslProfile);
  const bslSession = !remote && !connectionPreview && runtimeControllerModel === 'bsl'
    && bslProfile !== null && !statusOnly;
  const connected = bslSession
    && sessionState !== 'disconnected'
    && sessionState !== 'connecting'
    && sessionState !== 'validating';
  const ready = bslSession && sessionState === 'ready';
  const syncOnConnect = bslSession && !bslProfile.galvo!.other_bsl_machine;
  const adjustable = syncOnConnect && Boolean(bslProfile.galvo!.g3_source_selector);
  const profileId = bslProfile?.id;

  const canSendRef = useRef(false);
  canSendRef.current = connected && ready;

  useEffect(() => {
    if (!connected) {
      clearBslWorkLightConnection();
    }
  }, [connected]);

  useEffect(() => {
    if (!ready) {
      cancelQueuedBslWorkLight();
    }
  }, [ready]);

  useEffect(() => {
    if (!connected || !ready || !syncOnConnect) return;
    let current = true;
    void Promise.all([
      machineService.bslStatusAvailable().catch(() => false),
      machineService.bslWorkLightConfigured().catch(() => false),
    ]).then(([status, configured]) => {
      if (!current || !status || !configured) return;
      syncBslWorkLightOnConnect({
        profileId,
        adjustable,
        canSend: () => current && canSendRef.current,
        onError: (error) => {
          if (current) notifyMachineError(backendErrorMessage(error));
        },
      });
    });
    return () => { current = false; };
  }, [connected, ready, syncOnConnect, profileId, adjustable]);
}
