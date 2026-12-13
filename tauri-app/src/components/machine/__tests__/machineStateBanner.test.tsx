import { describe, it, expect, afterEach } from 'vitest';
import { render, screen, cleanup } from '@testing-library/react';
import { MachineStateBanner } from '../MachineStateBanner';

afterEach(cleanup);

describe('MachineStateBanner', () => {
  it('announces an alarm as an alert with its title and hint', () => {
    render(
      <MachineStateBanner tone="alarm" icon={<svg />} title="Alarm.">
        Unlock to continue.
      </MachineStateBanner>,
    );
    const alert = screen.getByRole('alert');
    expect(alert.textContent).toContain('Alarm.');
    expect(alert.textContent).toContain('Unlock to continue.');
  });

  it('renders neutral and paused notices as status', () => {
    const { rerender } = render(<MachineStateBanner tone="neutral" icon={<svg />} title="No laser connected." />);
    expect(screen.getByRole('status').textContent).toContain('No laser connected.');
    rerender(<MachineStateBanner tone="paused" icon={<svg />} title="Paused." testId="b" />);
    expect(screen.getByTestId('b').getAttribute('role')).toBe('status');
  });

  it('uses theme tokens only', () => {
    for (const tone of ['alarm', 'neutral', 'paused'] as const) {
      const { container, unmount } = render(<MachineStateBanner tone={tone} icon={<svg />} title="x" />);
      expect((container.firstElementChild as HTMLElement).className).not.toMatch(/-(red|green|amber|yellow)-\d/);
      unmount();
    }
  });
});
