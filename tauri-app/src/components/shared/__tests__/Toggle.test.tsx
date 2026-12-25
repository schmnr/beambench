import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { Toggle } from '../Toggle';

describe('Toggle', () => {
  it('provides a larger wrapper hit target and supports a full-width leading label', () => {
    const onChange = vi.fn();

    render(
      <Toggle
        label="Enable Dot Width Correction"
        labelFirst
        className="w-full"
        checked={false}
        onChange={onChange}
      />,
    );

    const checkbox = screen.getByRole('checkbox', { name: 'Enable Dot Width Correction' });
    const hitTarget = checkbox.closest('label');

    expect(hitTarget).not.toBeNull();
    expect(hitTarget?.classList.contains('min-h-8')).toBe(true);
    expect(hitTarget?.classList.contains('w-full')).toBe(true);
    expect(hitTarget?.firstElementChild?.textContent).toBe('Enable Dot Width Correction');

    fireEvent.click(hitTarget!);

    expect(onChange).toHaveBeenCalledWith(true);
  });

  it('puts an optional test id on the checkbox input', () => {
    render(<Toggle label="Laser" checked onChange={vi.fn()} testId="laser-toggle" />);
    const input = screen.getByTestId('laser-toggle');
    expect(input).toBe(screen.getByRole('checkbox', { name: 'Laser' }));
    expect((input as HTMLInputElement).checked).toBe(true);
  });

  it('can be drawn as a switch, still toggled from its label', () => {
    const onChange = vi.fn();
    render(<Toggle asSwitch label="Laser on" checked={false} onChange={onChange} />);
    const input = screen.getByRole('switch', { name: 'Laser on' });
    fireEvent.click(input.closest('label')!);
    expect(onChange).toHaveBeenCalledExactlyOnceWith(true);
  });

  it('uses the label type size and passes a description to the checkbox', () => {
    render(
      <>
        <Toggle label="Armed" checked={false} onChange={vi.fn()} describedBy="armed-help" />
        <span id="armed-help">Fires the laser</span>
      </>,
    );
    const input = screen.getByRole('checkbox', { name: 'Armed' });
    expect(input.getAttribute('aria-describedby')).toBe('armed-help');
    const label = input.closest('label')!;
    expect(label.className).toContain('text-label');
    expect(label.className).not.toContain('text-xs');
  });

  it('indeterminate shows the mixed state on the checkbox and follows the prop', () => {
    const { rerender } = render(<Toggle label="Visible" checked={false} indeterminate onChange={() => {}} />);
    const checkbox = screen.getByRole('checkbox', { name: 'Visible' }) as HTMLInputElement;
    expect(checkbox.indeterminate).toBe(true);
    rerender(<Toggle label="Visible" checked onChange={() => {}} />);
    expect(checkbox.indeterminate).toBe(false);
  });

  it('without indeterminate the checkbox is never mixed', () => {
    render(<Toggle label="Visible" checked={false} onChange={() => {}} />);
    expect((screen.getByRole('checkbox', { name: 'Visible' }) as HTMLInputElement).indeterminate).toBe(false);
  });
});
