import type { VariableTextConfig } from '../types/variableText';
import { templateHasVariableText } from './variableText';

/**
 * The variable-text setup to save after the text was typed over, on the
 * canvas or in Text Properties. While the typed text still holds a field such
 * as `{Serial}` the setup is kept and the typed text becomes its template
 * (the outline is built from the template). Otherwise the text is plain
 * again and the setup goes.
 */
export function variableTextAfterEdit(
  content: string,
  previous: VariableTextConfig | null | undefined,
): VariableTextConfig | undefined {
  if (!previous || previous.mode === 'normal' || !templateHasVariableText(content)) return undefined;
  return { ...previous, template: content };
}
