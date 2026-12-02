import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { act, render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { ticketKeys } from '../../features/tickets/queries';
import { cardOf, ticket } from '../../test/boardServer';
import { ChangeAnnouncer, announcements } from './ChangeAnnouncer';

type Column = 'in-progress' | 'planned' | 'done';

const card = (key: string, column: Column) => cardOf(ticket({ key, status: column, column }));

describe('announcements', () => {
  it('names moved tickets and ignores unchanged and new ones', () => {
    const before = new Map<string, Column>([
      ['ARC-0012', 'in-progress'],
      ['ARC-0013', 'planned'],
    ]);
    const lines = announcements(before, [
      card('ARC-0012', 'done'),
      card('ARC-0013', 'planned'),
      card('ARC-0014', 'planned'),
    ]);
    expect(lines).toEqual(['ARC-0012 moved to Done']);
  });
});

describe('ChangeAnnouncer', () => {
  function setup() {
    const queryClient = new QueryClient();
    render(
      <QueryClientProvider client={queryClient}>
        <ChangeAnnouncer />
      </QueryClientProvider>,
    );
    const key = ticketKeys.list('board-1');
    const put = (cards: ReturnType<typeof card>[]) => {
      act(() => {
        queryClient.setQueryData(key, cards);
      });
    };
    return { put, region: () => screen.getByTestId('change-announcer') };
  }

  it('stays silent on the first load and speaks a move', () => {
    const { put, region } = setup();
    put([card('ARC-0012', 'in-progress')]);
    expect(region()).toBeEmptyDOMElement();
    put([card('ARC-0012', 'done')]);
    expect(region()).toHaveTextContent('ARC-0012 moved to Done');
    expect(region()).toHaveAttribute('aria-live', 'polite');
  });

  it('does not speak the same move twice in a row', () => {
    const { put, region } = setup();
    put([card('ARC-0012', 'in-progress')]);
    put([card('ARC-0012', 'done')]);
    put([card('ARC-0012', 'in-progress')]);
    expect(region()).toHaveTextContent('ARC-0012 moved to In progress');
    put([card('ARC-0012', 'done')]);
    // the flip back to Done within the dedupe window stays quiet
    expect(region()).toHaveTextContent('ARC-0012 moved to In progress');
  });
});
