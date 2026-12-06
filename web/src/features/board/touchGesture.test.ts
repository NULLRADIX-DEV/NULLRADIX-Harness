import { describe, expect, it } from 'vitest';
import { TOUCH_SLOP_PX, TouchGesture } from './touchGesture';

function pressed() {
  const gesture = new TouchGesture();
  gesture.down(1, 100, 100);
  return gesture;
}

describe('TouchGesture', () => {
  it('becomes active when the hold ends with the finger still', () => {
    const gesture = pressed();
    expect(gesture.phase).toBe('pressed');
    expect(gesture.move(1, 100 + TOUCH_SLOP_PX, 100)).toBe(false);
    expect(gesture.hold()).toBe(true);
    expect(gesture.phase).toBe('active');
  });

  it('is abandoned when the finger moves beyond the slop before the hold', () => {
    const gesture = pressed();
    expect(gesture.move(1, 100, 100 + TOUCH_SLOP_PX + 1)).toBe(true);
    expect(gesture.phase).toBe('abandoned');
    expect(gesture.hold()).toBe(false);
    expect(gesture.up(1)).toBe('none');
    expect(gesture.phase).toBe('idle');
  });

  it('counts the slop as a distance, not per axis', () => {
    const gesture = pressed();
    const side = TOUCH_SLOP_PX * 0.8;
    expect(gesture.move(1, 100 + side, 100 + side)).toBe(true);
  });

  it('takes a lift before the hold for a tap', () => {
    const gesture = pressed();
    expect(gesture.up(1)).toBe('tap');
    expect(gesture.phase).toBe('idle');
    expect(gesture.hold()).toBe(false);
  });

  it('takes a lift after the hold for a drop', () => {
    const gesture = pressed();
    gesture.hold();
    expect(gesture.up(1)).toBe('drop');
    expect(gesture.phase).toBe('idle');
  });

  it('does not leave the active phase when the finger moves', () => {
    const gesture = pressed();
    gesture.hold();
    expect(gesture.move(1, 500, 500)).toBe(false);
    expect(gesture.phase).toBe('active');
  });

  it('ignores another finger', () => {
    const gesture = pressed();
    expect(gesture.owns(2)).toBe(false);
    expect(gesture.move(2, 500, 500)).toBe(false);
    expect(gesture.up(2)).toBe('none');
    expect(gesture.cancel(2)).toBe(false);
    expect(gesture.phase).toBe('pressed');
    gesture.hold();
    expect(gesture.up(2)).toBe('none');
    expect(gesture.phase).toBe('active');
  });

  it('goes idle on cancel and says whether a drag was under way', () => {
    const waiting = pressed();
    expect(waiting.cancel(1)).toBe(false);
    expect(waiting.phase).toBe('idle');
    const dragging = pressed();
    dragging.hold();
    expect(dragging.cancel(1)).toBe(true);
    expect(dragging.phase).toBe('idle');
  });

  it('starts over with a new finger', () => {
    const gesture = pressed();
    gesture.hold();
    gesture.down(7, 0, 0);
    expect(gesture.phase).toBe('pressed');
    expect(gesture.owns(7)).toBe(true);
    expect(gesture.owns(1)).toBe(false);
  });

  it('resets whatever finger it follows', () => {
    const gesture = pressed();
    gesture.hold();
    expect(gesture.reset()).toBe(true);
    expect(gesture.phase).toBe('idle');
    expect(gesture.reset()).toBe(false);
  });
});
