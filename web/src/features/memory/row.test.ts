import { describe, expect, it } from 'vitest';
import { summary } from '../../test/memoryServer';
import { rowText, sourceLabel } from './row';

describe('rowText', () => {
  it('puts the title first and mutes the summary', () => {
    expect(rowText(summary({ title: 'Use pnpm', summary: 'Run it' }))).toEqual({
      main: 'Use pnpm',
      muted: 'Run it',
    });
  });

  it('puts the summary first for a title without a space', () => {
    expect(rowText(summary({ title: 'zumble-mute-404', summary: 'Voice mute' }))).toEqual({
      main: 'Voice mute',
      muted: 'zumble-mute-404',
    });
  });

  it('keeps a slug title first when there is no summary', () => {
    expect(rowText(summary({ title: 'zumble-mute-404', summary: '' }))).toEqual({
      main: 'zumble-mute-404',
      muted: '',
    });
  });
});

describe('sourceLabel', () => {
  it('names a person, a file, an import and an agent run', () => {
    expect(sourceLabel({ origin: 'person' })).toBe('Person');
    expect(sourceLabel({ origin: 'import' })).toBe('Import');
    expect(sourceLabel({ origin: 'file', sourcePath: 'docs/RULES.md' })).toBe('File (RULES.md)');
    expect(sourceLabel({ origin: 'file', sourcePath: 'deploy/SKILL.md' })).toBe(
      'File (deploy/SKILL.md)',
    );
    expect(sourceLabel({ origin: 'file', sourcePath: 'SKILL.md' })).toBe('File (SKILL.md)');
    expect(sourceLabel({ origin: 'agent' })).toBe('Agent');
    expect(sourceLabel({ origin: 'agent', proposedBy: 'run:abc' })).toBe('Agent (run:abc)');
  });

  it('names an interactive Claude Code session by its project', () => {
    expect(sourceLabel({ origin: 'agent', proposedBy: 'claude-code:ARC' })).toBe(
      'Claude Code (ARC)',
    );
    expect(sourceLabel({ origin: 'agent', proposedBy: 'claude-code:none' })).toBe('Claude Code');
  });
});
