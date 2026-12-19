export interface SelectionDashAnimationState {
  selectedObjectCount: number;
  reduceMotion: boolean;
  hasHeavySelection: boolean;
  interactionActive: boolean;
  interactionKind: 'none' | 'pan' | 'zoom' | 'object-drag';
  /** False when the desktop window is hidden or unfocused. Defaults to true. */
  windowActive?: boolean;
}

/** Cap decorative selection-dash redraws at ~20 fps instead of uncapped 60-144 Hz. */
export const SELECTION_DASH_FRAME_INTERVAL_MS = 50;
/** Match the original 0.3 px per 60 Hz frame speed independent of monitor refresh rate. */
export const SELECTION_DASH_PX_PER_MS = 0.3 / (1000 / 60);

/**
 * Keep decorative selection animation out of the object-drag render loop and
 * pause it while the window is hidden or unfocused so idle selections do not
 * keep WebView2 repainting at full display refresh rate.
 */
export function shouldAnimateSelectionDashes(state: SelectionDashAnimationState): boolean {
  return state.selectedObjectCount > 0
    && !state.reduceMotion
    && !state.hasHeavySelection
    && state.windowActive !== false
    && !(state.interactionActive && state.interactionKind === 'object-drag');
}
