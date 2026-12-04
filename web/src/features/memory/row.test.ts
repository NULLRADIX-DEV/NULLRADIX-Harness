import { describe, expect, it } from 'vitest';
import { summary } from '../../test/memoryServer';
import { rowText } from './row';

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
