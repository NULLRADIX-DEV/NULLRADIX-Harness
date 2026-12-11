import { describe, expect, it, vi } from 'vitest';
import {
  BODY_MAX,
  PATH_MAX,
  TAG_MAX,
  TITLE_MAX,
  isAppPath,
  onNotice,
  parseNotice,
  publishNotice,
} from './notices';

const notice = {
  kind: 'review',
  tag: 't-ARC-0042',
  title: 'Ready for review',
  body: 'Please look',
  path: '/open/ticket/ARC-0042',
  urgent: false,
} as const;

describe('isAppPath', () => {
  it('takes a path of this app and nothing that leaves it', () => {
    for (const path of ['/', '/board', '/open/ticket/ARC-0042', '/a?b=c#d']) {
      expect(isAppPath(path)).toBe(true);
    }
    for (const path of ['', 'board', '//evil.example', '/\\evil.example', 'https://x', '/a\nb']) {
      expect(isAppPath(path)).toBe(false);
    }
    expect(isAppPath(`/${'a'.repeat(PATH_MAX - 1)}`)).toBe(true);
    expect(isAppPath(`/${'a'.repeat(PATH_MAX)}`)).toBe(false);
  });
});

describe('parseNotice', () => {
  it('reads a notice and refuses one above a cap', () => {
    expect(parseNotice(JSON.stringify(notice))).toEqual(notice);
    const caps = { title: TITLE_MAX, body: BODY_MAX, tag: TAG_MAX, path: PATH_MAX };
    for (const [field, max] of Object.entries(caps)) {
      const exact = { ...notice, [field]: 'x'.repeat(max) };
      const above = { ...notice, [field]: 'x'.repeat(max + 1) };
      expect(parseNotice(JSON.stringify(exact))).not.toBeNull();
      expect(parseNotice(JSON.stringify(above))).toBeNull();
    }
  });

  it('refuses what is not a notice', () => {
    for (const data of [42, 'nope', 'null', '[]', JSON.stringify({ ...notice, kind: 'x' })]) {
      expect(parseNotice(data)).toBeNull();
    }
  });
});

describe('onNotice', () => {
  it('hands notices to listeners until they leave', () => {
    const listener = vi.fn();
    const off = onNotice(listener);
    publishNotice(notice);
    off();
    publishNotice(notice);
    expect(listener).toHaveBeenCalledOnce();
  });
});
