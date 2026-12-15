import { describe, expect, it } from 'vitest';
import { DISPATCHER_PAGES, pageOfField, pageOfGroup, shownPage } from './pages';

describe('the sub-pages of the dispatcher', () => {
  it('holds every group on one page only', () => {
    const groups = DISPATCHER_PAGES.flatMap((page) => page.groups);
    expect(new Set(groups).size).toBe(groups.length);
    for (const page of DISPATCHER_PAGES) {
      for (const group of page.groups) expect(pageOfGroup(group)).toBe(page.id);
    }
    expect(pageOfGroup('No such group')).toBeUndefined();
  });

  it.each([
    ['wip', 'operation'],
    ['window', 'operation'],
    ['autopilot.maxMergeSessions', 'operation'],
    ['worktreeSetup', 'merging'],
    ['worktreeSetupTimeoutMinutes', 'merging'],
    ['checks[1].timeoutMinutes', 'merging'],
    ['mergeStrategy', 'merging'],
    ['profiles[1].maxTurns', 'profiles'],
    ['ladder[0]', 'profiles'],
    ['rules[2].when', 'profiles'],
    ['defaultProfile', 'profiles'],
    ['accountLimitPercent', 'accounts'],
    ['accountReserveWeek', 'accounts'],
    ['research.maxPerDay', 'research'],
    ['planning.profile', 'research'],
    ['estimator.wip', 'research'],
    ['levels.light', 'profiles'],
    ['claude.command', 'claude'],
    ['codex.command', 'claude'],
    ['promptExtra', 'claude'],
    ['prompts.work', 'prompts'],
  ])('puts the field %s on %s', (field, page) => {
    expect(pageOfField(field)).toBe(page);
  });

  it('shows the page an address names and the first one for any other', () => {
    expect(shownPage('profiles').id).toBe('profiles');
    expect(shownPage('nothing')).toBe(DISPATCHER_PAGES[0]);
    expect(shownPage(undefined)).toBe(DISPATCHER_PAGES[0]);
  });

  it('shows a field it does not know on the first page', () => {
    expect(pageOfField('somethingNew')).toBe(DISPATCHER_PAGES[0].id);
  });
});
