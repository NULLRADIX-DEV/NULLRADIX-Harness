import { render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { SectionContext, useFlaggedSubs, useSectionLabel } from './sectionContext';

function Panel() {
  return <section {...useSectionLabel('Fallback')}>content</section>;
}

function Flags({ ids }: { ids: readonly string[] }) {
  useFlaggedSubs(ids);
  return null;
}

const base = { sub: undefined, slot: null, openSub: () => undefined };

describe('useSectionLabel', () => {
  it('names the panel after the heading of its section', () => {
    render(
      <SectionContext value={{ ...base, headingId: 'h', flagSubs: () => undefined }}>
        <h2 id="h">Projects</h2>
        <Panel />
      </SectionContext>,
    );
    expect(screen.getByRole('region', { name: 'Projects' })).toBeInTheDocument();
  });

  it('falls back to its own name outside of the settings page', () => {
    render(<Panel />);
    expect(screen.getByRole('region', { name: 'Fallback' })).toBeInTheDocument();
  });
});

describe('useFlaggedSubs', () => {
  it('reports the flagged sub-pages and clears them when the form goes away', () => {
    const flagSubs = vi.fn();
    const value = { ...base, headingId: undefined, flagSubs };
    const { rerender, unmount } = render(
      <SectionContext value={value}>
        <Flags ids={['claude', 'profiles']} />
      </SectionContext>,
    );
    expect(flagSubs).toHaveBeenLastCalledWith(['claude', 'profiles']);

    rerender(
      <SectionContext value={value}>
        <Flags ids={[]} />
      </SectionContext>,
    );
    expect(flagSubs).toHaveBeenLastCalledWith([]);

    rerender(
      <SectionContext value={value}>
        <Flags ids={['accounts']} />
      </SectionContext>,
    );
    unmount();
    expect(flagSubs).toHaveBeenLastCalledWith([]);
  });

  it('does not report again for the same ids in a new array', () => {
    const flagSubs = vi.fn();
    const value = { ...base, headingId: undefined, flagSubs };
    const { rerender } = render(
      <SectionContext value={value}>
        <Flags ids={['claude']} />
      </SectionContext>,
    );
    const calls = flagSubs.mock.calls.length;
    rerender(
      <SectionContext value={value}>
        <Flags ids={['claude']} />
      </SectionContext>,
    );
    expect(flagSubs.mock.calls).toHaveLength(calls);
  });
});
