// Parse arithmetic only. No names, function calls, or JavaScript evaluation.
export function numericExpression(text: string, current: number): number | null {
  if (text.length > 128) return null;
  let rest = text.trim().replace(/^=/, '').trim();
  const take = (s: string) => {
    if (!rest.startsWith(s)) return false;
    rest = rest.slice(s.length).trimStart();
    return true;
  };
  const relative = /^([+\-*/])=/.exec(rest);
  if (relative) take(relative[0]);
  function atom(): number {
    if (take('-')) return -atom();
    if (take('+')) return atom();
    if (take('(')) {
      const value = sum();
      return take(')') ? value : NaN;
    }
    const token = /^(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?/.exec(rest)?.[0];
    if (!token) return NaN;
    take(token);
    const value = Number(token);
    return Number.isFinite(value) ? value : NaN;
  }
  function product() {
    let value = atom();
    while (Number.isFinite(value)) {
      if (take('*')) value *= atom();
      else if (take('/')) value /= atom();
      else break;
    }
    return Number.isFinite(value) ? value : NaN;
  }
  function sum() {
    let value = product();
    while (Number.isFinite(value)) {
      if (take('+')) value += product();
      else if (take('-')) value -= product();
      else break;
    }
    return value;
  }
  let result = sum();
  switch (relative?.[1]) {
    case '+': result = current + result; break;
    case '-': result = current - result; break;
    case '*': result = current * result; break;
    case '/': result = current / result; break;
  }
  return !rest && Number.isFinite(result) ? result : null;
}
