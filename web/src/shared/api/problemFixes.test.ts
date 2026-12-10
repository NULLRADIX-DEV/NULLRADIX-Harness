import { describe, expect, it } from 'vitest';
import { ApiProblemError } from './errors';
import { problemFix } from './problemFixes';

function problem(code: string) {
  return new ApiProblemError({
    type: 'about:blank',
    title: 'x',
    status: 409,
    code,
    detail: 'detail',
  });
}

describe('problemFix', () => {
  it.each([
    ['claude-not-found', 'Set the Claude command', '/settings#dispatcher/claude'],
    ['dispatch-no-account', 'Open accounts', '/settings#accounts'],
    ['account-unavailable', 'Open accounts', '/settings#accounts'],
    ['dispatch-profile-unknown', 'Open profiles', '/settings#dispatcher/profiles'],
  ])('leads %s to its settings page', (code, label, to) => {
    expect(problemFix(problem(code))).toEqual({ label, to });
  });

  it.each(['board-repo-missing', 'plan-no-repo'])(
    'links the repository of the known board for %s',
    (code) => {
      expect(problemFix(problem(code), { boardId: 'b-1' })).toEqual({
        label: 'Link a repository',
        to: '/board?board=b-1&repository=1',
      });
    },
  );

  it.each(['board-repo-missing', 'plan-no-repo'])('falls back to the guide for %s', (code) => {
    expect(problemFix(problem(code))).toEqual({ label: 'Link a repository', to: '/setup' });
    expect(problemFix(problem(code), {})).toEqual({ label: 'Link a repository', to: '/setup' });
  });

  it('escapes the board id in the address', () => {
    expect(problemFix(problem('plan-no-repo'), { boardId: 'a&b=1' })?.to).toBe(
      '/board?board=a%26b%3D1&repository=1',
    );
  });

  it('knows no fix for other codes', () => {
    expect(problemFix(problem('dispatch-paused'))).toBeNull();
    expect(problemFix(problem('version-conflict'), { boardId: 'b-1' })).toBeNull();
  });

  it('knows no fix for errors that are no problem', () => {
    expect(problemFix(new TypeError('offline'))).toBeNull();
    expect(problemFix(null)).toBeNull();
    expect(problemFix(undefined)).toBeNull();
    expect(problemFix('claude-not-found')).toBeNull();
  });
});
