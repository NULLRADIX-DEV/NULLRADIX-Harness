import { describe, expect, it } from 'vitest';
import { tokensText, typedTokens, typedUsd, usdText, valueOf } from './budgetForm';

describe('typedUsd', () => {
  it.each([
    ['', { kind: 'empty' }],
    ['  ', { kind: 'empty' }],
    ['12.5', { kind: 'value', value: 12.5 }],
    [' 40 ', { kind: 'value', value: 40 }],
    ['0.01', { kind: 'value', value: 0.01 }],
  ])('reads %j', (text, typed) => {
    expect(typedUsd(text)).toEqual(typed);
  });

  it.each(['abc', '1e3', '-5', '1,5', '12.', '.5', '$4'])('refuses %j', (text) => {
    expect(typedUsd(text).kind).toBe('bad');
  });
});

describe('typedTokens', () => {
  it.each([
    ['', { kind: 'empty' }],
    ['900', { kind: 'value', value: 900 }],
    ['2,000,000', { kind: 'value', value: 2_000_000 }],
    ['1 000', { kind: 'value', value: 1000 }],
  ])('reads %j', (text, typed) => {
    expect(typedTokens(text)).toEqual(typed);
  });

  it.each(['1.5', 'abc', '-1', '1e6', '99999999999999999999'])('refuses %j', (text) => {
    expect(typedTokens(text).kind).toBe('bad');
  });
});

describe('the text of a limit', () => {
  it('shows dollars with two decimals and tokens whole, and a missing limit as empty', () => {
    expect(usdText(40)).toBe('40.00');
    expect(usdText(0.5)).toBe('0.50');
    expect(usdText(null)).toBe('');
    expect(tokensText(2_000_000)).toBe('2000000');
    expect(tokensText(undefined)).toBe('');
  });

  it('asks for no limit from an empty or refused field', () => {
    expect(valueOf({ kind: 'value', value: 3 })).toBe(3);
    expect(valueOf({ kind: 'empty' })).toBeNull();
    expect(valueOf({ kind: 'bad', message: 'no' })).toBeNull();
  });
});
