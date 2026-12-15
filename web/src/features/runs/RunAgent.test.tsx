import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { dispatchRun } from '../../test/runFixtures';
import type { Run } from './queries';
import { RunHead } from './RunHead';

function withProfile(changes: Partial<NonNullable<Run['dispatch']>['profile']>): Run {
  const run = dispatchRun();
  if (!run.dispatch) throw new Error('the fixture is a dispatched run');
  return {
    ...run,
    dispatch: { ...run.dispatch, profile: { ...run.dispatch.profile, ...changes } },
  };
}

describe('the agent in the head of a run', () => {
  it('shows a Claude run as Claude', () => {
    render(<RunHead run={dispatchRun()} now={0} />);
    expect(screen.getByText('Claude')).toBeInTheDocument();
    expect(screen.queryByText(/^fallback from/)).not.toBeInTheDocument();
  });

  it('shows a Codex run as Codex', () => {
    render(<RunHead run={withProfile({ agent: 'codex' })} now={0} />);
    expect(screen.getByText('Codex')).toBeInTheDocument();
    expect(screen.queryByText('Claude')).not.toBeInTheDocument();
  });

  it('says which profile a fallback run took over from', () => {
    render(<RunHead run={withProfile({ agent: 'codex', fallbackFrom: 'standard' })} now={0} />);
    expect(screen.getByText('Codex')).toBeInTheDocument();
    expect(screen.getByText('fallback from standard')).toBeInTheDocument();
  });

  it('shows no agent for a run without a dispatch', () => {
    render(<RunHead run={dispatchRun({ dispatch: null })} now={0} />);
    expect(screen.queryByText('Claude')).not.toBeInTheDocument();
    expect(screen.queryByText('Codex')).not.toBeInTheDocument();
  });
});
