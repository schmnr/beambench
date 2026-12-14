import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { ToggleSwitch } from '../ToggleSwitch';

afterEach(cleanup);

describe('ToggleSwitch', () => {
  it('reports its state through aria-pressed by default, unchanged', () => {
    render(<ToggleSwitch active aria-label="Plain" onClick={vi.fn()} />);
    const sw = screen.getByRole('button', { name: 'Plain' });
    expect(sw).toHaveAttribute('aria-pressed', 'true');
    expect(sw).not.toHaveAttribute('aria-checked');
  });

  it('role="switch" reports aria-checked instead, and links its description', () => {
    const onClick = vi.fn();
    const { rerender } = render(
      <>
        <ToggleSwitch role="switch" active={false} aria-label="Output" describedBy="help" onClick={onClick} />
        <p id="help">Output includes this layer.</p>
      </>,
    );
    const sw = screen.getByRole('switch', { name: 'Output' });
    expect(sw).toHaveAttribute('aria-checked', 'false');
    expect(sw).not.toHaveAttribute('aria-pressed');
    expect(sw).toHaveAccessibleDescription('Output includes this layer.');
    fireEvent.click(sw);
    expect(onClick).toHaveBeenCalledTimes(1);
    rerender(<ToggleSwitch role="switch" active aria-label="Output" onClick={onClick} />);
    expect(screen.getByRole('switch', { name: 'Output' })).toHaveAttribute('aria-checked', 'true');
  });
});
