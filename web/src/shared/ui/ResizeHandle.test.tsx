import { fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ResizeHandle } from './ResizeHandle';

const BOUNDS = { min: 100, max: 500 };

function setup(props: { value?: number | null; grow?: 1 | -1 } = {}) {
  const onLive = vi.fn();
  const onCommit = vi.fn();
  const onParentKey = vi.fn();
  render(
    <div onKeyDown={onParentKey}>
      <ResizeHandle
        label="Resize it"
        grow={props.grow ?? 1}
        bounds={() => BOUNDS}
        value={props.value === undefined ? 300 : props.value}
        measure={() => 250}
        onLive={onLive}
        onCommit={onCommit}
      />
    </div>,
  );
  return {
    handle: screen.getByRole('separator', { name: 'Resize it' }),
    onLive,
    onCommit,
    onParentKey,
  };
}

const capture = vi.fn();

beforeEach(() => {
  capture.mockClear();
  // jsdom has no pointer capture
  Element.prototype.setPointerCapture = capture;
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('ResizeHandle keys', () => {
  it('steps by 16 px in the direction of the key', () => {
    const { handle, onCommit } = setup();
    fireEvent.keyDown(handle, { key: 'ArrowRight' });
    expect(onCommit).toHaveBeenLastCalledWith(316);
    fireEvent.keyDown(handle, { key: 'ArrowLeft' });
    expect(onCommit).toHaveBeenLastCalledWith(284);
  });

  it('turns the steps around when the element grows to the left', () => {
    const { handle, onCommit } = setup({ grow: -1 });
    fireEvent.keyDown(handle, { key: 'ArrowLeft' });
    expect(onCommit).toHaveBeenLastCalledWith(316);
  });

  it('steps by 64 px with Shift', () => {
    const { handle, onCommit } = setup();
    fireEvent.keyDown(handle, { key: 'ArrowRight', shiftKey: true });
    expect(onCommit).toHaveBeenLastCalledWith(364);
  });

  it('stays inside the bounds', () => {
    const high = setup({ value: 495 });
    fireEvent.keyDown(high.handle, { key: 'ArrowRight' });
    expect(high.onCommit).toHaveBeenLastCalledWith(500);
  });

  it('clamps at the lower bound', () => {
    const { handle, onCommit } = setup({ value: 110 });
    fireEvent.keyDown(handle, { key: 'ArrowLeft' });
    expect(onCommit).toHaveBeenLastCalledWith(100);
  });

  it('starts from the measured width while the width is automatic', () => {
    const { handle, onCommit } = setup({ value: null });
    fireEvent.keyDown(handle, { key: 'ArrowRight' });
    expect(onCommit).toHaveBeenLastCalledWith(266);
  });

  it('steps from the bound when the stored width is wider than the bounds allow', () => {
    const { handle, onCommit } = setup({ value: 2000, grow: -1 });
    fireEvent.keyDown(handle, { key: 'ArrowRight' });
    expect(onCommit).toHaveBeenLastCalledWith(484);
  });

  it('steps from the bound when the stored width is narrower than the bounds allow', () => {
    const { handle, onCommit } = setup({ value: 40 });
    fireEvent.keyDown(handle, { key: 'ArrowRight' });
    expect(onCommit).toHaveBeenLastCalledWith(116);
  });

  it('jumps to the bounds with Home and End', () => {
    const { handle, onCommit } = setup();
    fireEvent.keyDown(handle, { key: 'Home' });
    expect(onCommit).toHaveBeenLastCalledWith(100);
    fireEvent.keyDown(handle, { key: 'End' });
    expect(onCommit).toHaveBeenLastCalledWith(500);
  });

  it('resets to automatic with Enter and a double click', () => {
    const { handle, onCommit } = setup();
    fireEvent.keyDown(handle, { key: 'Enter' });
    expect(onCommit).toHaveBeenLastCalledWith(null);
    fireEvent.doubleClick(handle);
    expect(onCommit).toHaveBeenCalledTimes(2);
    expect(onCommit).toHaveBeenLastCalledWith(null);
  });

  it('does nothing to reset an automatic width', () => {
    const { handle, onCommit } = setup({ value: null });
    fireEvent.keyDown(handle, { key: 'Enter' });
    fireEvent.doubleClick(handle);
    expect(onCommit).not.toHaveBeenCalled();
  });

  it('keeps the handled keys from the parents and leaves the others alone', () => {
    const { handle, onParentKey } = setup();
    fireEvent.keyDown(handle, { key: 'ArrowLeft' });
    expect(onParentKey).not.toHaveBeenCalled();
    fireEvent.keyDown(handle, { key: 'a' });
    expect(onParentKey).toHaveBeenCalledTimes(1);
  });

  it('describes its state to assistive technology', () => {
    const { handle } = setup();
    expect(handle).toHaveAttribute('aria-orientation', 'vertical');
    expect(handle).toHaveAttribute('aria-valuemin', '100');
    expect(handle).toHaveAttribute('aria-valuemax', '500');
    expect(handle).toHaveAttribute('aria-valuenow', '300');
    expect(handle).not.toHaveAttribute('aria-valuetext');
  });

  it('keeps the reported width inside the reported range', () => {
    const { handle } = setup({ value: 2000 });
    expect(handle).toHaveAttribute('aria-valuemax', '500');
    expect(handle).toHaveAttribute('aria-valuenow', '500');
  });

  it('names the automatic width', () => {
    const { handle } = setup({ value: null });
    expect(handle).not.toHaveAttribute('aria-valuenow');
    expect(handle).toHaveAttribute('aria-valuetext', 'Automatic width');
  });
});

describe('ResizeHandle pointer', () => {
  it('follows the pointer live and commits once on release', () => {
    const { handle, onLive, onCommit } = setup();
    fireEvent.pointerDown(handle, { pointerId: 1, button: 0, isPrimary: true, clientX: 400 });
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 420 });
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 450.4 });
    expect(onLive).toHaveBeenNthCalledWith(1, 320);
    expect(onLive).toHaveBeenNthCalledWith(2, 350);
    expect(onCommit).not.toHaveBeenCalled();
    fireEvent.pointerUp(handle, { pointerId: 1, clientX: 450 });
    expect(onCommit).toHaveBeenCalledTimes(1);
    expect(onCommit).toHaveBeenCalledWith(350);
  });

  it('grows to the left when told so, and stays inside the bounds', () => {
    const { handle, onLive } = setup({ grow: -1 });
    fireEvent.pointerDown(handle, { pointerId: 1, button: 0, isPrimary: true, clientX: 400 });
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 300 });
    expect(onLive).toHaveBeenLastCalledWith(400);
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 0 });
    expect(onLive).toHaveBeenLastCalledWith(500);
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 2000 });
    expect(onLive).toHaveBeenLastCalledWith(100);
  });

  it('ignores a press that is not the primary button', () => {
    const { handle, onLive, onCommit } = setup();
    fireEvent.pointerDown(handle, { pointerId: 1, button: 2, isPrimary: true, clientX: 400 });
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 450 });
    fireEvent.pointerUp(handle, { pointerId: 1, clientX: 450 });
    expect(onLive).not.toHaveBeenCalled();
    expect(onCommit).not.toHaveBeenCalled();
  });

  it('captures the pointer and keeps the press from selecting text', () => {
    const { handle } = setup();
    const notPrevented = fireEvent.pointerDown(handle, {
      pointerId: 1,
      button: 0,
      isPrimary: true,
      clientX: 400,
    });
    expect(notPrevented).toBe(false);
    expect(capture).toHaveBeenCalledWith(1);
  });

  it('starts from the measured width while the width is automatic', () => {
    const { handle, onLive } = setup({ value: null });
    fireEvent.pointerDown(handle, { pointerId: 1, button: 0, isPrimary: true, clientX: 400 });
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 410 });
    expect(onLive).toHaveBeenLastCalledWith(260);
  });

  it('drags from the bound when the stored width is wider than the bounds allow', () => {
    const { handle, onLive, onCommit } = setup({ value: 2000, grow: -1 });
    fireEvent.pointerDown(handle, { pointerId: 1, button: 0, isPrimary: true, clientX: 400 });
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 430 });
    expect(onLive).toHaveBeenLastCalledWith(470);
    fireEvent.pointerUp(handle, { pointerId: 1, clientX: 430 });
    expect(onCommit).toHaveBeenCalledWith(470);
  });

  it('puts the stored width back when a drag from a too wide width ends where it began', () => {
    const { handle, onLive, onCommit } = setup({ value: 2000, grow: -1 });
    fireEvent.pointerDown(handle, { pointerId: 1, button: 0, isPrimary: true, clientX: 400 });
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 430 });
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 400 });
    fireEvent.pointerUp(handle, { pointerId: 1, clientX: 400 });
    expect(onCommit).not.toHaveBeenCalled();
    expect(onLive).toHaveBeenLastCalledWith(2000);
  });

  it('puts the stored width back when the drag ends where it began', () => {
    const { handle, onLive, onCommit } = setup({ value: null });
    fireEvent.pointerDown(handle, { pointerId: 1, button: 0, isPrimary: true, clientX: 400 });
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 410 });
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 400 });
    fireEvent.pointerUp(handle, { pointerId: 1, clientX: 400 });
    expect(onCommit).not.toHaveBeenCalled();
    expect(onLive).toHaveBeenLastCalledWith(null);
  });

  it('reverts on cancel and does not commit', () => {
    const { handle, onLive, onCommit } = setup();
    fireEvent.pointerDown(handle, { pointerId: 1, button: 0, isPrimary: true, clientX: 400 });
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 450 });
    fireEvent.pointerCancel(handle, { pointerId: 1 });
    expect(onLive).toHaveBeenLastCalledWith(300);
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 500 });
    fireEvent.pointerUp(handle, { pointerId: 1, clientX: 500 });
    expect(onLive).toHaveBeenCalledTimes(2);
    expect(onCommit).not.toHaveBeenCalled();
  });

  it('reverts on Escape without letting it reach the parents', () => {
    const { handle, onLive, onCommit, onParentKey } = setup();
    fireEvent.pointerDown(handle, { pointerId: 1, button: 0, isPrimary: true, clientX: 400 });
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 450 });
    fireEvent.keyDown(handle, { key: 'Escape' });
    expect(onLive).toHaveBeenLastCalledWith(300);
    expect(onParentKey).not.toHaveBeenCalled();
    fireEvent.pointerUp(handle, { pointerId: 1, clientX: 450 });
    expect(onCommit).not.toHaveBeenCalled();
  });

  it('lets Escape pass when no drag is active', () => {
    const { handle, onParentKey } = setup();
    fireEvent.keyDown(handle, { key: 'Escape' });
    expect(onParentKey).toHaveBeenCalledTimes(1);
  });

  it('lets Escape pass again after a drag ended', () => {
    const { handle, onParentKey } = setup();
    fireEvent.pointerDown(handle, { pointerId: 1, button: 0, isPrimary: true, clientX: 400 });
    fireEvent.pointerUp(handle, { pointerId: 1, clientX: 400 });
    fireEvent.keyDown(handle, { key: 'Escape' });
    expect(onParentKey).toHaveBeenCalledTimes(1);
  });
});
