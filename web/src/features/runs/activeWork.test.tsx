import { QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook, waitFor } from '@testing-library/react';
import type { ReactNode } from 'react';
import { describe, expect, it } from 'vitest';
import { createQueryClient } from '../../app/queryClient';
import { fakeApi, json } from '../../test/fakeApi';
import { activeSession, dispatchRun } from '../../test/runFixtures';
import { sessionsQuery } from '../sessions/queries';
import {
  activeWorkOf,
  formatElapsed,
  newestPerTicket,
  useActiveWork,
  workLabel,
} from './activeWork';

const ACTIVE = dispatchRun({ status: 'running', startedAt: 10_000, finishedAt: null });

describe('formatElapsed', () => {
  it('shows seconds, minutes with seconds and hours with minutes', () => {
    expect(formatElapsed(-5)).toBe('0s');
    expect(formatElapsed(9_999)).toBe('9s');
    expect(formatElapsed(252_000)).toBe('4m 12s');
    expect(formatElapsed(65_000)).toBe('1m 05s');
    expect(formatElapsed(3_780_000)).toBe('1h 03m');
    expect(formatElapsed(3_599_000)).toBe('59m 59s');
  });
});

describe('activeWorkOf', () => {
  it('maps an active run to its ticket with kind, start and label', () => {
    const [work] = activeWorkOf([ACTIVE], []);
    expect(work).toMatchObject({
      source: 'run',
      ticketKey: 'ARC-0001',
      kind: 'work',
      startedAt: 10_000,
      label: 'ARC-0001 work',
      model: 'claude-sonnet-5',
    });
  });

  it('names the work of a team member by its role, else by its kind', () => {
    const seat = { role: 'builder', slot: 0, part: 1, round: 1, step: 'fix' } as const;
    const [member] = activeWorkOf([{ ...ACTIVE, team: seat }], []);
    const [plain] = activeWorkOf([ACTIVE], []);
    if (!member || !plain) throw new Error('two works expected');
    expect(workLabel(member)).toBe('Fixing 2');
    expect(workLabel(plain)).toBe('Working');
  });

  it('uses the creation time while a run has not started', () => {
    const [work] = activeWorkOf([dispatchRun({ status: 'starting', startedAt: null })], []);
    expect(work?.startedAt).toBe(1_000);
  });

  it('ignores finished runs and runs without a ticket', () => {
    const noTicket = dispatchRun({ status: 'running' });
    if (noTicket.dispatch) noTicket.dispatch.subjectKey = null;
    const plain = dispatchRun({ status: 'running', dispatch: null });
    expect(activeWorkOf([dispatchRun(), noTicket, plain], [])).toEqual([]);
  });

  it('maps running and waiting sessions to every linked ticket and skips the rest', () => {
    const two = activeSession({
      displayState: 'waiting',
      tickets: [
        { key: 'ARC-0002', title: 'Two', status: 'in-progress' },
        { key: 'ARC-0003', title: 'Three', status: 'in-progress' },
      ],
    });
    const items = activeWorkOf(
      [],
      [
        two,
        activeSession({ id: 'idle', displayState: 'idle' }),
        activeSession({ id: 'old', displayState: 'ended' }),
      ],
    );
    expect(items.map((item) => [item.ticketKey, item.kind, item.title])).toEqual([
      ['ARC-0002', 'waiting', 'Two'],
      ['ARC-0003', 'waiting', 'Three'],
    ]);
  });

  it('lets the newest start win per ticket', () => {
    const newer = activeSession({ startedAt: 20_000, displayState: 'waiting' });
    const items = activeWorkOf([ACTIVE], [newer]);
    expect(items.map((item) => item.source)).toEqual(['session', 'run']);
    expect(newestPerTicket(items).get('ARC-0001')?.kind).toBe('waiting');
    const older = activeWorkOf([ACTIVE], [activeSession({ startedAt: 5_000 })]);
    expect(newestPerTicket(older).get('ARC-0001')?.source).toBe('run');
  });
});

describe('useActiveWork', () => {
  it('shows the newest run of a ticket, not the first listed, and a run before a newer session', async () => {
    const older = dispatchRun({
      id: 'old',
      status: 'running',
      startedAt: 10_000,
      finishedAt: null,
    });
    const newer = dispatchRun({
      id: 'new',
      status: 'running',
      startedAt: 20_000,
      finishedAt: null,
    });
    fakeApi({
      'GET /api/v1/runs': () => json(200, { items: [older, newer] }),
      'GET /api/v1/sessions': () => json(200, { items: [activeSession({ startedAt: 30_000 })] }),
    });
    const client = createQueryClient({ retry: false });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    const { result } = renderHook(() => useActiveWork(), { wrapper });
    await waitFor(() => {
      expect(result.current.pending).toBe(false);
    });
    expect(result.current.byTicket.get('ARC-0001')?.source).toBe('session');
    expect(result.current.shown.get('ARC-0001')).toMatchObject({ source: 'run', id: 'new' });
  });

  it('reads runs and sessions once and maps them by ticket', async () => {
    const api = fakeApi({
      'GET /api/v1/runs': () => json(200, { items: [ACTIVE] }),
      'GET /api/v1/sessions': () => json(200, { items: [activeSession({ startedAt: 1 })] }),
    });
    const client = createQueryClient({ retry: false });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    const { result } = renderHook(() => useActiveWork(), { wrapper });
    expect(result.current.pending).toBe(true);
    await waitFor(() => {
      expect(result.current.pending).toBe(false);
    });
    expect(result.current.items).toHaveLength(2);
    expect(result.current.byTicket.get('ARC-0001')?.source).toBe('run');
    expect(api.requests('GET /api/v1/runs')).toHaveLength(1);
    expect(api.requests('GET /api/v1/sessions')).toHaveLength(1);
  });

  it('does not render again when a session changes nothing about the work', async () => {
    const session = activeSession({ startedAt: 1, lastEventAt: 10 });
    fakeApi({
      'GET /api/v1/runs': () => json(200, { items: [ACTIVE] }),
      'GET /api/v1/sessions': () => json(200, { items: [session] }),
    });
    const client = createQueryClient({ retry: false });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    let renders = 0;
    const { result } = renderHook(
      () => {
        renders += 1;
        return useActiveWork();
      },
      { wrapper },
    );
    await waitFor(() => {
      expect(result.current.pending).toBe(false);
    });
    const before = { renders, byTicket: result.current.byTicket };
    await act(async () => {
      client.setQueryData(sessionsQuery().queryKey, [{ ...session, lastEventAt: 20 }]);
      // the query cache tells its observers on a later tick
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(renders).toBe(before.renders);
    expect(result.current.byTicket).toBe(before.byTicket);
  });
});
