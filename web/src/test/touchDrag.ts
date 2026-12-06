import { act, fireEvent, screen } from '@testing-library/react';
import { expect, vi } from 'vitest';
import { TOUCH_HOLD_MS } from '../features/board/touchGesture';
import { opener } from './boardView';

export const FINGER = { pointerType: 'touch', pointerId: 1, isPrimary: true };

type Under = (x: number, y: number) => Element | null;

let under: Under = () => null;

// What the page has under the finger: one element, or an answer per point.
export function hitTest(found: Element | Under | null) {
  under = typeof found === 'function' ? found : () => found;
}

// jsdom has no hit testing of its own; call removeHitTest when the test is over.
export function installHitTest() {
  under = () => null;
  Object.defineProperty(document, 'elementFromPoint', {
    configurable: true,
    writable: true,
    value: (x: number, y: number) => under(x, y),
  });
}

export function removeHitTest() {
  Reflect.deleteProperty(document, 'elementFromPoint');
}

export function pressOn(target: Element, x = 20, y = 20) {
  fireEvent.pointerDown(target, { ...FINGER, clientX: x, clientY: y });
}

// Lets the long press elapse, so the drag begins.
export function wait() {
  act(() => {
    vi.advanceTimersByTime(TOUCH_HOLD_MS);
  });
}

export function moveTo(x = 300, y = 40) {
  fireEvent.pointerMove(document.body, { ...FINGER, clientX: x, clientY: y });
}

export function moveOver(target: Element | null, x = 300, y = 40) {
  hitTest(target);
  moveTo(x, y);
}

export function lift(x = 300, y = 40) {
  fireEvent.pointerUp(document.body, { ...FINGER, clientX: x, clientY: y });
}

// A long press on the card of this title, which picks it up.
export function pickUp(title: string, x = 20, y = 20) {
  pressOn(opener(title), x, y);
  wait();
}

export function boardNode() {
  const node = document.querySelector<HTMLElement>('.db-columns');
  if (node === null) throw new Error('no board');
  return node;
}

export function ghost() {
  return document.querySelector<HTMLElement>('.db-drag-ghost');
}

// Waits for a toast with this text.
export async function toasted(text: string | RegExp) {
  expect((await screen.findAllByText(text)).length).toBeGreaterThan(0);
}
