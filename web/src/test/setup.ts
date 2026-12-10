import '@testing-library/jest-dom/vitest';
import { cleanup } from '@testing-library/react';
import { afterEach, beforeEach, vi } from 'vitest';
import { forgetUnsavedBoardChoice } from '../features/board/useBoardChoice';
import { forgetUnsavedSeen } from '../features/docs/docsSeen';
import { forgetPendingDeletes } from '../features/tickets/pendingStore';
import { FakeEventSource } from './eventSource';
import { mockMatchMedia } from './matchMedia';
import { FakeResizeObserver } from './resizeObserver';

beforeEach(() => {
  mockMatchMedia(false);
  // jsdom does not scroll
  if (typeof Element !== 'undefined') Element.prototype.scrollIntoView = () => undefined;
  FakeEventSource.instances = [];
  vi.stubGlobal('EventSource', FakeEventSource);
  FakeResizeObserver.instances.clear();
  vi.stubGlobal('ResizeObserver', FakeResizeObserver);
});

afterEach(() => {
  cleanup();
  forgetUnsavedBoardChoice();
  forgetUnsavedSeen();
  forgetPendingDeletes();
  // a test in the node environment has no window
  if (typeof window !== 'undefined') {
    window.localStorage.clear();
    window.sessionStorage.clear();
  }
});
