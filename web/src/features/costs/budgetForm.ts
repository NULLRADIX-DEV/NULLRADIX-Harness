// What a person typed into a limit field: empty, a value, or a refusal with its message.
export type Typed =
  { kind: 'empty' } | { kind: 'value'; value: number } | { kind: 'bad'; message: string };

export function typedUsd(text: string): Typed {
  const trimmed = text.trim();
  if (trimmed === '') return { kind: 'empty' };
  if (!/^\d+(\.\d+)?$/.test(trimmed)) {
    return { kind: 'bad', message: 'Enter an amount in dollars, such as 12.50.' };
  }
  return { kind: 'value', value: Number(trimmed) };
}

export function typedTokens(text: string): Typed {
  const trimmed = text.replace(/[\s,]/g, '');
  if (trimmed === '') return { kind: 'empty' };
  const value = Number(trimmed);
  if (!/^\d+$/.test(trimmed) || !Number.isSafeInteger(value)) {
    return { kind: 'bad', message: 'Enter a whole number of tokens.' };
  }
  return { kind: 'value', value };
}

// A set limit as the daemon sends it, as text for its field.
export function usdText(limit: number | null | undefined): string {
  return limit == null ? '' : limit.toFixed(2);
}

export function tokensText(limit: number | null | undefined): string {
  return limit == null ? '' : String(limit);
}

// The limit a field asks for; an empty or refused field asks for none.
export function valueOf(typed: Typed): number | null {
  return typed.kind === 'value' ? typed.value : null;
}
