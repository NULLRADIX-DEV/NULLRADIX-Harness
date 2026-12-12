// Focuses a node that is no tab stop; its tabindex goes again when the focus leaves.
export function focusTransient(node: HTMLElement): void {
  if (node.hasAttribute('tabindex')) {
    node.focus();
    return;
  }
  node.tabIndex = -1;
  node.focus();
  if (document.activeElement === node) {
    node.addEventListener(
      'blur',
      () => {
        node.removeAttribute('tabindex');
      },
      { once: true },
    );
  } else {
    node.removeAttribute('tabindex');
  }
}
