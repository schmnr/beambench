import { fireEvent, screen, within } from '@testing-library/react';

/** Open the themed Select named `comboboxName` and click the option named `optionName`. */
export async function chooseOption(
  comboboxName: string | RegExp,
  optionName: string,
): Promise<void> {
  fireEvent.click(await screen.findByRole('combobox', { name: comboboxName }));
  const listbox = await screen.findByRole('listbox');
  fireEvent.click(within(listbox).getByRole('option', { name: optionName }));
}

/** The label a themed Select currently shows (the selected option, or the raw value). */
export function selectedOptionLabel(comboboxName: string | RegExp): string {
  const trigger = screen.getByRole('combobox', { name: comboboxName });
  return trigger.querySelector('span > span')?.textContent ?? '';
}

/** Open the themed Select, read the labels of its options in order, and close it again. */
export function optionLabels(comboboxName: string | RegExp): string[] {
  const trigger = screen.getByRole('combobox', { name: comboboxName });
  fireEvent.click(trigger);
  const labels = within(screen.getByRole('listbox'))
    .getAllByRole('option')
    .map((option) => option.textContent ?? '');
  fireEvent.keyDown(trigger, { key: 'Escape' });
  return labels;
}

/** Like chooseOption, but picks by option value (for tests that loop over many ids or ports). */
export async function chooseOptionByValue(comboboxName: string | RegExp, value: string): Promise<void> {
  fireEvent.click(await screen.findByRole('combobox', { name: comboboxName }));
  const listbox = await screen.findByRole('listbox');
  const option = Array.from(listbox.querySelectorAll('[role="option"]')).find(
    (el) => el.getAttribute('data-value') === value,
  );
  if (!option) throw new Error(`No option with value "${value}" in "${String(comboboxName)}"`);
  fireEvent.click(option);
}

/** The value a themed Select currently holds (read from its selected option). */
export function selectedOptionValue(comboboxName: string | RegExp): string {
  const trigger = screen.getByRole('combobox', { name: comboboxName });
  fireEvent.click(trigger);
  const selected = screen.getByRole('listbox').querySelector('[role="option"][aria-selected="true"]');
  const value = selected?.getAttribute('data-value') ?? '';
  fireEvent.keyDown(trigger, { key: 'Escape' });
  return value;
}

/** Like chooseOptionByValue, without waiting (for synchronous tests). */
export function chooseOptionByValueSync(comboboxName: string | RegExp, value: string): void {
  fireEvent.click(screen.getByRole('combobox', { name: comboboxName }));
  const option = screen.getByRole('listbox').querySelector(`[role="option"][data-value="${value}"]`);
  if (!option) throw new Error(`No option with value "${value}" in "${String(comboboxName)}"`);
  fireEvent.click(option);
}

/** Open the themed Select, read the values of its options in order, and close it again. */
export function optionValues(comboboxName: string | RegExp): string[] {
  const trigger = screen.getByRole('combobox', { name: comboboxName });
  fireEvent.click(trigger);
  const values = Array.from(screen.getByRole('listbox').querySelectorAll('[role="option"]')).map(
    (option) => option.getAttribute('data-value') ?? '',
  );
  fireEvent.keyDown(trigger, { key: 'Escape' });
  return values;
}
