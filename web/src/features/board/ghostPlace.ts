let node: HTMLElement | null = null;
let half = 0;

// The element that follows a finger; its position is written to it, so a move re-renders nothing.
export function attachGhost(element: HTMLElement | null) {
  node = element;
}

// Kept inside the window, so a finger at the edge does not carry it out of sight.
export function placeGhost(x: number, y: number) {
  if (node === null) return;
  const inside = Math.min(Math.max(x, half), Math.max(window.innerWidth - half, half));
  node.style.transform = `translate(${String(inside)}px, ${String(y)}px)`;
}

export function showGhost(x: number, y: number) {
  if (node === null) return;
  node.dataset['active'] = 'true';
  half = node.offsetWidth / 2;
  placeGhost(x, y);
}

export function hideGhost() {
  if (node === null) return;
  delete node.dataset['active'];
  node.style.removeProperty('transform');
}
