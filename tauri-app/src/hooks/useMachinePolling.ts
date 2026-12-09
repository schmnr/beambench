import { useRemoteHostStore } from '../stores/remoteHostStore';
import { useEffect, useRef } from 'react';
import { useMachineStore } from '../stores/machineStore';
import { useVariableTextStore } from '../stores/variableTextStore';
import { useNotificationStore } from '../stores/notificationStore';
import i18n from '../i18n';

/**
 * Polling hook for machine status and job progress.
 * - Status poll (adaptive): 2000ms when idle (ready), 500ms when active (running/paused/alarm)
 * - Job poll (250ms): active when job is running or paused
 */
export function useMachinePolling() {
  const remote = useRemoteHostStore((s) => s.enabled);
  const sessionState = useMachineStore((s) => s.sessionState);
  const hasController = useMachineStore((s) => s.runtimeControllerModel !== null);
  const jobProgress = useMachineStore((s) => s.jobProgress);
  const refreshStatus = useMachineStore((s) => s.refreshStatus);
  const refreshSessionState = useMachineStore((s) => s.refreshSessionState);
  const refreshJobProgress = useMachineStore((s) => s.refreshJobProgress);
  const hydrateSession = useMachineStore((s) => s.hydrateSession);

  // Discover external connections and retry a temporary validating state. A
  // known controller keeps its port and capabilities while the SDK is busy.
  useEffect(() => {
    if (remote) return;
    if (sessionState !== 'disconnected' && sessionState !== 'validating') return;

    const validating = sessionState === 'validating';
    const refresh = validating && hasController ? refreshSessionState : hydrateSession;
    void refresh();
    const interval = setInterval(() => void refresh(), validating ? 500 : 2000);

    return () => clearInterval(interval);
  }, [remote, sessionState, hasController, hydrateSession, refreshSessionState]);

  // Status polling: active when connected, adaptive interval
  useEffect(() => {
    if (remote) return;
    const connectedStates = ['ready', 'running', 'paused', 'alarm'];
    if (!connectedStates.includes(sessionState)) return;

    const activeStates = ['running', 'paused', 'alarm'];
    const interval_ms = activeStates.includes(sessionState) ? 500 : 2000;

    refreshStatus();
    refreshSessionState();

    const interval = setInterval(() => {
      refreshStatus();
      refreshSessionState();
    }, interval_ms);

    return () => clearInterval(interval);
  }, [remote, sessionState, refreshStatus, refreshSessionState]);

  // Job polling: active while a staged, ready, running, or paused job can change state
  // Auto-clear terminal job states after a brief display period
  const prevJobStateRef = useRef<string | null>(null);
  useEffect(() => {
    if (remote) return;
    const currentState = jobProgress?.state ?? null;
    const prevState = prevJobStateRef.current;
    prevJobStateRef.current = currentState;

    if (!jobProgress) return;

    // Capture job start time when transitioning to running
    if (currentState === 'running' && prevState !== 'running') {
      useVariableTextStore.getState().captureJobStartTime();
    }

    // Preparing is a potentially long staged transfer (Ruida upload, Lihuiyu
    // packet stream); poll it so progress and terminal transitions don't rely
    // solely on event delivery.
    const activeJobStates = ['preparing', 'ready_to_run', 'running', 'paused'];
    if (activeJobStates.includes(jobProgress.state)) {
      const interval = setInterval(() => {
        refreshJobProgress();
      }, 250);
      return () => clearInterval(interval);
    }

    // Terminal states (completed, failed, cancelled): clear after 3s so user sees final status
    const terminalStates = ['completed', 'failed', 'cancelled'];
    if (terminalStates.includes(jobProgress.state)) {
      // The pass a sliced job stopped in is what "Start at pass" needs to
      // continue it, so it stays on screen after the progress bar clears.
      const stopped = jobProgress.state === 'failed' || jobProgress.state === 'cancelled';
      if (stopped && prevState !== currentState && jobProgress.depth_pass) {
        useNotificationStore.getState().push(
          i18n.t('panels.machine.job_progress.depth_stopped', {
            pass: jobProgress.depth_pass.pass,
            total: jobProgress.depth_pass.total,
          }),
          'info',
          { autoDismissMs: null, instruction: true },
        );
      }
      const timeout = setTimeout(() => {
        useMachineStore.setState({ jobProgress: null });
        useVariableTextStore.getState().clearJobStartTime();
      }, 3000);
      return () => clearTimeout(timeout);
    }
  }, [remote, jobProgress, refreshJobProgress]);
}
