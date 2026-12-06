/** How long a finger rests on a card before the drag starts. */
export const TOUCH_HOLD_MS = 350;
/** How far a finger may drift while it waits; beyond that the person is scrolling. */
export const TOUCH_SLOP_PX = 8;

export type GesturePhase = 'idle' | 'pressed' | 'active' | 'abandoned';

/** What lifting the finger means: a tap, the end of a drag, or nothing. */
export type GestureEnd = 'tap' | 'drop' | 'none';

// One finger on a card as a state machine; it reads no clock and no DOM.
export class TouchGesture {
  private current: GesturePhase = 'idle';
  private pointerId = -1;
  private startX = 0;
  private startY = 0;

  get phase(): GesturePhase {
    return this.current;
  }

  owns(pointerId: number): boolean {
    return this.current !== 'idle' && pointerId === this.pointerId;
  }

  // A new primary finger always starts over, so a lost lift cannot jam the board.
  down(pointerId: number, x: number, y: number) {
    this.current = 'pressed';
    this.pointerId = pointerId;
    this.startX = x;
    this.startY = y;
  }

  // Returns whether the finger drifted so far while waiting that the wait is over.
  move(pointerId: number, x: number, y: number): boolean {
    if (pointerId !== this.pointerId || this.current !== 'pressed') return false;
    if (Math.hypot(x - this.startX, y - this.startY) <= TOUCH_SLOP_PX) return false;
    this.current = 'abandoned';
    return true;
  }

  // The timer fired; returns whether the drag starts now.
  hold(): boolean {
    if (this.current !== 'pressed') return false;
    this.current = 'active';
    return true;
  }

  up(pointerId: number): GestureEnd {
    if (pointerId !== this.pointerId) return 'none';
    const was = this.current;
    this.current = 'idle';
    if (was === 'pressed') return 'tap';
    return was === 'active' ? 'drop' : 'none';
  }

  // The system took the finger; returns whether a drag was under way.
  cancel(pointerId: number): boolean {
    if (pointerId !== this.pointerId) return false;
    const was = this.current;
    this.current = 'idle';
    return was === 'active';
  }

  // Ends the gesture whatever finger it is, for Escape and for a board that goes away.
  reset(): boolean {
    const was = this.current;
    this.current = 'idle';
    return was === 'active';
  }
}
