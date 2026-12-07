import { QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook, waitFor } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { createQueryClient } from '../../app/queryClient';
import { fakeApi, interfaceServer } from '../../test/fakeApi';
import { useFoldedColumns } from './foldedColumns';

afterEach(() => {
  vi.restoreAllMocks();
});

function wrapperOf(queryClient = createQueryClient({ retry: false })) {
  return function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
  };
}

describe('useFoldedColumns', () => {
  it('starts with done and not-needed folded', () => {
    fakeApi();
    const { result } = renderHook(() => useFoldedColumns('b1'), { wrapper: wrapperOf() });
    expect([...result.current[0]].sort()).toEqual(['done', 'not-needed']);
  });

  it('remembers the choice per board on the daemon', async () => {
    const server = interfaceServer();
    fakeApi(server.routes);
    const queryClient = createQueryClient({ retry: false });
    const first = renderHook(() => useFoldedColumns('b1'), { wrapper: wrapperOf(queryClient) });
    await waitFor(() => {
      expect(first.result.current[0].size).toBe(2);
    });
    act(() => {
      first.result.current[1]('done');
      first.result.current[1]('blocked');
    });
    await waitFor(() => {
      expect(server.state().foldedColumns['b1']).toEqual(['not-needed', 'blocked']);
    });
    first.unmount();
    const again = renderHook(() => useFoldedColumns('b1'), { wrapper: wrapperOf() });
    await waitFor(() => {
      expect([...again.result.current[0]].sort()).toEqual(['blocked', 'not-needed']);
    });
    const other = renderHook(() => useFoldedColumns('b2'), { wrapper: wrapperOf() });
    await waitFor(() => {
      expect([...other.result.current[0]].sort()).toEqual(['done', 'not-needed']);
    });
  });

  it('keeps what a board saved as an empty list instead of the default', async () => {
    fakeApi(interfaceServer({ foldedColumns: { b1: [] }, saved: true }).routes);
    const { result } = renderHook(() => useFoldedColumns('b1'), { wrapper: wrapperOf() });
    await waitFor(() => {
      expect(result.current[0].size).toBe(0);
    });
  });

  it('works when the storage throws', async () => {
    fakeApi();
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    const { result } = renderHook(() => useFoldedColumns('b1'), { wrapper: wrapperOf() });
    expect(result.current[0].has('done')).toBe(true);
    act(() => {
      result.current[1]('done');
    });
    await waitFor(() => {
      expect(result.current[0].has('done')).toBe(false);
    });
  });
});
