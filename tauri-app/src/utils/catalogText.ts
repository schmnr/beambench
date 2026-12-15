/** Laser catalog text in this language, else its base language, else English. */
export function catalogText(text: Record<string, string>, language: string): string {
  return text[language] ?? text[language.split('-')[0]] ?? text.en ?? '';
}
