import { renderHook } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { useLateFailure } from './lateFailure';

describe('useLateFailure', () => {
  it('refuses to run without its provider', () => {
    vi.spyOn(console, 'error').mockImplementation(() => undefined);
    expect(() => renderHook(() => useLateFailure())).toThrow('needs a LateFailureProvider');
  });
});
