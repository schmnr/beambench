import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { IconToggleButton } from '../IconToggleButton';

afterEach(cleanup);

const icon = <svg aria-hidden="true" data-testid="on" />;
const off = <svg aria-hidden="true" data-testid="off" />;

describe('IconToggleButton', () => {
  it('keeps the default 28 px filled look when no size is given', () => {
    render(<IconToggleButton active={false} label="Plain" icon={icon} inactiveIcon={off} onClick={vi.fn()} />);
    const btn = screen.getByRole('button', { name: 'Plain' });
    expect(btn).toHaveClass('h-7', 'w-7', 'bg-bb-surface-2');
  });

  it('passes the click event so a row can stop it bubbling', () => {
    const outer = vi.fn();
    render(
      <div onClick={outer}>
        <IconToggleButton active={false} label="Eye" icon={icon} onClick={(event) => event.stopPropagation()} />
      </div>,
    );
    fireEvent.click(screen.getByRole('button', { name: 'Eye' }));
    expect(outer).not.toHaveBeenCalled();
  });

  it('the row size is a 22 px quiet toggle, tinted with the soft accent when pressed', () => {
    const { rerender } = render(<IconToggleButton size="row" active={false} label="Eye" icon={icon} inactiveIcon={off} onClick={vi.fn()} />);
    const btn = screen.getByRole('button', { name: 'Eye' });
    expect(btn).toHaveClass('h-[22px]', 'w-[22px]', 'rounded-[6px]', 'bg-transparent', 'text-bb-text-muted');
    expect(btn).not.toHaveClass('bg-bb-surface-2');
    expect(btn).toHaveAttribute('aria-pressed', 'false');
    expect(screen.getByTestId('off')).toBeInTheDocument();
    rerender(<IconToggleButton size="row" active label="Eye" icon={icon} inactiveIcon={off} onClick={vi.fn()} />);
    expect(btn).toHaveAttribute('aria-pressed', 'true');
    expect(btn).toHaveClass('bg-bb-accent/[0.14]', 'text-bb-accent');
    expect(screen.getByTestId('on')).toBeInTheDocument();
  });

  it('can leave out aria-pressed for a toggle whose name already flips, keeping the active look', () => {
    render(<IconToggleButton size="row" active announcePressed={false} label="Show Eye" icon={icon} onClick={vi.fn()} />);
    const btn = screen.getByRole('button', { name: 'Show Eye' });
    expect(btn).not.toHaveAttribute('aria-pressed');
    expect(btn).toHaveClass('text-bb-accent');
  });

  it('still reports aria-pressed by default', () => {
    render(<IconToggleButton active label="Default" icon={icon} onClick={vi.fn()} />);
    expect(screen.getByRole('button', { name: 'Default' })).toHaveAttribute('aria-pressed', 'true');
  });
});
