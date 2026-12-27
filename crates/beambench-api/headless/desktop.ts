// Rendering in an isolated page has no application bridge.
export const useNotificationStore = { getState: () => ({ push: () => {} }) };
export default { t: (key: string) => key };
export function invoke() {
  throw new Error('Desktop bridge unavailable');
}
export const useAppStore = {
  settings: null as any,
  getState: () => ({ settings: useAppStore.settings }),
};
