import { activeCapabilities } from './machineCapabilities';
import { useMachineStore } from '../stores/machineStore';
import { getPanelTypeId, PANEL_REGISTRY } from '../panels/panelRegistry';

type MachineState = ReturnType<typeof useMachineStore.getState>;

/**
 * Panels a galvo cannot use: it has no head to jog or home, and its board
 * takes no typed or macro G-code. They stay in the saved layout, so they come
 * back when a gantry machine is active again.
 */
const GALVO_UNUSED_PANEL_TYPES: ReadonlySet<string> = new Set(['move', 'console', 'macros']);

export function activeMachineIsGalvo(state: MachineState = useMachineStore.getState()): boolean {
  return activeCapabilities(state).galvo;
}

export function supportsFocusTest(state: MachineState = useMachineStore.getState()): boolean {
  const capabilities = activeCapabilities(state);
  return !capabilities.galvo || capabilities.focusStep;
}

export function useActiveMachineIsGalvo(): boolean {
  return useMachineStore(activeMachineIsGalvo);
}

export function panelUnusedByMachine(panelId: string, galvo: boolean): boolean {
  return galvo && GALVO_UNUSED_PANEL_TYPES.has(getPanelTypeId(panelId));
}

/** Panels offered in the add-panel lists for the active machine. */
export function panelsForActiveMachine(galvo: boolean = activeMachineIsGalvo()) {
  return PANEL_REGISTRY.filter((panel) => !panelUnusedByMachine(panel.id, galvo));
}
