// Lifetime-bound controls. No arbitrary DOM access or synthesized keyboard events.
class Control<T> {
  current?: (request?: T) => unknown;
  register(handler: (request?: T) => unknown) {
    this.current = handler;
    return () => { if (this.current === handler) this.current = undefined; };
  }
  run(request: T) {
    if (!this.current) throw new Error('Open this panel with an available device or document first.');
    return this.current(request);
  }
}

export const cameraControl = new Control<boolean>();
export const canvasControl = new Control<{
  command: string; tool: string; points: [number, number][]; shift: boolean; ctrl: boolean; alt: boolean;
}>();

export const laserDialogs = new Control<'laser.preflight' | 'laser.optimization'>();
export const productionPanel = new Control<void>();
