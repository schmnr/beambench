import { numericExpression } from '../numericExpression';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { createRoot } from 'react-dom/client';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { NumberInput } from '../NumberInput';

afterEach(cleanup);

describe('NumberInput commit="blur"', () => {
  it('saves once when the field is left, not on every keystroke', () => {
    const change = vi.fn();
    render(<NumberInput label="Interval" value={0.2} min={0.01} step={0.01} onChange={change} commit="blur" />);
    const input = screen.getByRole('spinbutton');
    fireEvent.change(input, { target: { value: '0' } });
    fireEvent.change(input, { target: { value: '0.1' } });
    fireEvent.change(input, { target: { value: '0.15' } });
    expect(change).not.toHaveBeenCalled();
    fireEvent.blur(input);
    expect(change).toHaveBeenCalledTimes(1);
    expect(change).toHaveBeenCalledWith(0.15);
  });

  it('clamps to the allowed range and ignores an empty field', () => {
    const change = vi.fn();
    render(<NumberInput label="Interval" value={0.2} min={0.01} max={10} onChange={change} commit="blur" />);
    const input = screen.getByRole('spinbutton');
    fireEvent.change(input, { target: { value: '0' } });
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(change).toHaveBeenCalledWith(0.01);
    change.mockClear();
    fireEvent.change(input, { target: { value: '' } });
    fireEvent.blur(input);
    expect(change).not.toHaveBeenCalled();
  });

  it('Escape abandons the edit', () => {
    const change = vi.fn();
    render(<NumberInput label="Speed" value={100} onChange={change} commit="blur" />);
    const input = screen.getByRole('spinbutton') as HTMLInputElement;
    fireEvent.change(input, { target: { value: '5' } });
    fireEvent.keyDown(input, { key: 'Escape' });
    fireEvent.blur(input);
    expect(change).not.toHaveBeenCalled();
    expect(input.value).toBe('100');
  });
});

it('discards a draft when the external value changes', () => {
  const change = vi.fn();
  const { rerender } = render(
    <NumberInput label="Speed" value={100} onChange={change} commit="blur" />,
  );
  fireEvent.change(screen.getByRole('spinbutton'), { target: { value: '5' } });
  rerender(
    <NumberInput label="Speed" value={200} onChange={change} commit="blur" />,
  );
  expect((screen.getByRole('spinbutton') as HTMLInputElement).value).toBe(
    '200',
  );
  fireEvent.blur(screen.getByRole('spinbutton'));
  expect(change).not.toHaveBeenCalled();
});

describe('NumberInput testId', () => {
  it('puts an optional test id on the number field and none without it', () => {
    render(<NumberInput label="Interval" value={1} onChange={vi.fn()} testId="interval-input" />);
    expect(screen.getByTestId('interval-input')).toBe(screen.getByRole('spinbutton', { name: 'Interval' }));
    cleanup();
    render(<NumberInput label="Interval" value={1} onChange={vi.fn()} />);
    expect(screen.getByRole('spinbutton').hasAttribute('data-testid')).toBe(false);
  });
});

it('keeps an edit made the moment the field appears', async () => {
  const env = globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean };
  const before = env.IS_REACT_ACT_ENVIRONMENT;
  env.IS_REACT_ACT_ENVIRONMENT = false;
  const host = document.createElement('div');
  document.body.append(host);
  const root = createRoot(host);
  const saved: number[] = [];
  try {
    const shown = new Promise<HTMLInputElement>((resolve) => {
      const observer = new MutationObserver(() => {
        const input = host.querySelector('input');
        if (input) { observer.disconnect(); resolve(input); }
      });
      observer.observe(host, { childList: true, subtree: true });
    });
    root.render(<NumberInput label="Offset" value={0} onChange={(value) => saved.push(value)} commit="blur" />);
    const input = await shown;
    fireEvent.change(input, { target: { value: '1.5' } });
    fireEvent.blur(input);
    expect(saved).toEqual([1.5]);
  } finally {
    root.unmount();
    host.remove();
    env.IS_REACT_ACT_ENVIRONMENT = before;
  }
});

it('evaluates arithmetic on commit and cancels invalid input', () => {
  const change = vi.fn();
  render(<NumberInput label="Width" value={10} onChange={change} max={30} />);
  const input = screen.getByRole('spinbutton');
  fireEvent.keyDown(input, { key: '=' });
  fireEvent.change(input, {target:{value:'=(4+6)*2'}});
  expect(change).not.toHaveBeenCalled();
  fireEvent.keyDown(input,{key:'Enter'});
  expect(change).toHaveBeenCalledWith(20);
  fireEvent.keyDown(input,{key:'='});
  fireEvent.change(input, {target:{value:'=1/0'}});
  fireEvent.blur(input);
  expect(change).toHaveBeenCalledTimes(1);
});

it('handles relative edits and rejects truncated or non-finite calculations', () => {
  for (const [source, expected] of [
    ['+=2*3', 16], ['-=3', 7], ['*=1.5', 15], ['/=2', 5], ['=(3+4)*2', 14],
    ['1e309', null], ['1/0', null], ['2+3mm', null], ['(2', null], ['1'.repeat(129), null],
  ] as const) expect(numericExpression(source, 10)).toBe(expected);
});

it('clamps pasted expressions and cancels a subsequent edit on Escape', () => {
  const change = vi.fn();
  render(<NumberInput label="Width" value={10} onChange={change} max={30} />);
  const input = screen.getByRole('spinbutton');
  fireEvent.paste(input, { clipboardData: { getData: () => '*=4' } });
  fireEvent.blur(input);
  expect(change).toHaveBeenCalledWith(30);
  fireEvent.keyDown(input, { key: '+' });
  fireEvent.keyDown(input, { key: 'Escape' });
  fireEvent.blur(input);
  expect(change).toHaveBeenCalledTimes(1);
});
