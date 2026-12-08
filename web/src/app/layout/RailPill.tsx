import { useEffect, useRef, type RefObject } from 'react';
import './railPill.css';

// The entries of the collapsed sidebar that flow out of it under the pointer or the keyboard.
export const RAIL_PILL_SOURCES = '.nav a, .shell-actions .btn, .shell-foot .btn';
// The copy is styled by the kind of its entry.
const KINDS: readonly (readonly [string, string])[] = [
  ['.nav a', 'nav'],
  ['.btn', 'action'],
];
// Themes may color parts of the sidebar; the pill takes the colors of its entry.
const COLORS = ['--sidebar-bg', '--nav-active-bg', '--text', '--muted', '--line'];

interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}
interface Point {
  x: number;
  y: number;
}

const KEYS = ['x', 'y', 'w', 'h'] as const;
// The body overshoots a little, the drop runs ahead on the way out and lags on the way back.
const BODY = { stiffness: 220, damping: 19 };
const DROP_OUT = { stiffness: 520, damping: 31 };
const DROP_BACK = { stiffness: 150, damping: 16 };
// Rate at which the tail follows the body, in 1/s; it stretches the pill between neighbours.
const TAIL_RATE = 12;
const DROP_SIZE = 0.58;
const NECK = 0.36;
const PAD = 24;
const CLOSE_DELAY = 90;
// Air above and below the row, and the reach of the pill past the end of its text.
const ROW_PAD = 6;
const REACH = 12;
// The strip on the sidebar edge the pill melts into.
const STRIP = 40;
const STRIP_REACH = 48;
const BLUR = 7;
// A row shows from this share of coverage and fully from FADE_FROM + FADE_SPAN.
const FADE_FROM = 0.1;
const FADE_SPAN = 0.5;
// The text stays this far from the window edge.
const WINDOW_GAP = 12;

const zero = (): Box => ({ x: 0, y: 0, w: 0, h: 0 });
const boxOf = (rect: DOMRect): Box => ({
  x: rect.left,
  y: rect.top,
  w: rect.width,
  h: rect.height,
});
const centerOf = (box: Box): Point => ({ x: box.x + box.w / 2, y: box.y + box.h / 2 });
const px = (value: string) => parseFloat(value) || 0;
// The row of an entry with air above and below, lying in the sidebar.
const inside = (rect: Box): Box => ({
  x: rect.x,
  y: rect.y - ROW_PAD,
  w: rect.w,
  h: rect.h + 2 * ROW_PAD,
});

// Without matchMedia (and so without a way to ask) nothing moves.
function reducedMotion(): boolean {
  return (
    typeof window.matchMedia !== 'function' ||
    window.matchMedia('(prefers-reduced-motion: reduce)').matches
  );
}

// Focus that came from the keyboard; a click on an entry must not open the pill.
function focusVisible(target: EventTarget | null): boolean {
  try {
    return target instanceof Element && target.matches(':focus-visible');
  } catch {
    return false;
  }
}

// The node of the entry that matches a node of the copy: same path of child indexes.
function counterpart(
  target: EventTarget | null,
  copy: Element,
  source: HTMLElement,
): HTMLElement | null {
  const path: number[] = [];
  let node = target instanceof Node ? target : null;
  while (node && node !== copy) {
    const parent: ParentNode | null = node.parentNode;
    if (!parent) return null;
    path.unshift(Array.prototype.indexOf.call(parent.childNodes, node));
    node = parent;
  }
  let match: Node | null = source;
  for (const index of path) match = match?.childNodes[index] ?? null;
  const element = match instanceof Element ? match : (match?.parentElement ?? null);
  const control = element?.closest<HTMLElement>('a, button');
  if (control && source.contains(control)) return control;
  return source;
}

// The pill of the collapsed sidebar: a hidden copy of the entry flows out, the entry keeps its name
export function RailPill({ rail }: { rail: RefObject<HTMLElement | null> }) {
  const root = useRef<HTMLDivElement>(null);
  const layer = useRef<HTMLSpanElement>(null);
  const strip = useRef<HTMLSpanElement>(null);
  const tail = useRef<HTMLSpanElement>(null);
  const bridge = useRef<HTMLSpanElement>(null);
  const neck = useRef<HTMLSpanElement>(null);
  const body = useRef<HTMLSpanElement>(null);
  const drop = useRef<HTMLSpanElement>(null);
  const content = useRef<HTMLAnchorElement>(null);
  const outgoing = useRef<HTMLSpanElement>(null);

  useEffect(() => {
    const aside = rail.current;
    const pill = root.current;
    const label = content.current;
    const ghost = outgoing.current;
    if (!aside || !pill || !label || !ghost) return;

    const m = {
      body: zero(),
      velocity: zero(),
      tail: zero(),
      drop: { x: 0, y: 0 },
      dropVelocity: { x: 0, y: 0 },
      frame: 0,
      last: 0,
    };
    let goal = zero();
    let dropGoal: Point = { x: 0, y: 0 };
    let labelBox = zero();
    let radius = 10;
    // The inner side of the sidebar's right border; what lies left of it the sidebar draws itself.
    let edge = 0;
    // The entry left behind stays as a copy until the tail has left its row.
    let ghostBox: Box | null = null;
    // The entry the pill belongs to (none while it draws back) and the one its copy shows.
    let source: HTMLElement | null = null;
    let filled: HTMLElement | null = null;
    let open = false;
    // After a click on a button the pill stays shut until the pointer leaves the entry.
    let suppressed: HTMLElement | null = null;
    let closeTimer = 0;
    let hovering = false;
    let watcher: MutationObserver | null = null;
    // While the sidebar changes its width the positions are wrong; the entry waits for the end.
    let waiting: HTMLElement | null = null;
    const resizing = () =>
      typeof aside.getAnimations === 'function' &&
      aside.getAnimations().some((animation) => {
        const { transitionProperty } = animation as Animation & { transitionProperty?: string };
        return transitionProperty === 'width' && animation.playState === 'running';
      });

    const place = (el: HTMLElement | null, box: Box | null, origin: Point) => {
      if (!el) return;
      el.style.width = `${String(box ? Math.max(0, box.w) : 0)}px`;
      el.style.height = `${String(box ? Math.max(0, box.h) : 0)}px`;
      el.style.transform = box
        ? `translate(${String(box.x - origin.x)}px, ${String(box.y - origin.y)}px)`
        : '';
    };

    // The part of a row that a shape covers, as a clip (without the air above and below).
    const reveal = (p: Box, f: Box) => {
      const top = f.y + ROW_PAD;
      const bottom = f.y + f.h - ROW_PAD;
      const inset = [top - p.y, p.x + p.w - (f.x + f.w), p.y + p.h - bottom, f.x - p.x].map(
        (value) => `${String(Math.max(0, value))}px`,
      );
      return `inset(${inset.join(' ')} round ${String(radius)}px)`;
    };
    // The share of the row's height that the shape covers.
    const covered = (p: Box, f: Box) => {
      const top = Math.max(p.y, f.y + ROW_PAD);
      const bottom = Math.min(p.y + p.h, f.y + f.h - ROW_PAD);
      return p.h > 0 ? Math.max(0, bottom - top) / p.h : 1;
    };
    const fade = (share: number) =>
      String(Math.min(1, Math.max(0, (share - FADE_FROM) / FADE_SPAN)));

    const dropGhost = () => {
      ghostBox = null;
      ghost.hidden = true;
      ghost.replaceChildren();
    };

    const draw = () => {
      const a = m.body;
      const t = m.tail;
      const size = DROP_SIZE * a.h;
      const dropBox = { x: m.drop.x - size / 2, y: m.drop.y - size / 2, w: size, h: size };
      // A bridge between body and tail, narrower across the movement.
      const top = Math.min(a.y, t.y);
      const bottom = Math.max(a.y + a.h, t.y + t.h);
      const side = 0.3 * a.w;
      const end = 0.5 * Math.min(a.h, t.h);
      const bridgeBox = {
        x: a.x + side,
        y: top + end,
        w: a.w - 2 * side,
        h: Math.max(0, bottom - top - 2 * end),
      };
      // A neck from the end of the body to the drop while the drop is outside.
      const front = a.x + a.w;
      const neckH = NECK * a.h;
      const neckBox =
        m.drop.x > front - 6
          ? {
              x: front - 12,
              y: (a.y + a.h / 2 + m.drop.y) / 2 - neckH / 2,
              w: m.drop.x - front + 12,
              h: neckH,
            }
          : null;
      // The strip on the sidebar edge: the bulge melts into it and grows soft throats there.
      const high = Math.min(a.y, t.y, dropBox.y);
      const low = Math.max(a.y + a.h, t.y + t.h, dropBox.y + dropBox.h);
      const stripBox = {
        x: edge - STRIP,
        y: high - STRIP_REACH,
        w: STRIP - 0.5,
        h: low - high + 2 * STRIP_REACH,
      };
      const shapes = [a, t, dropBox, stripBox, ...(neckBox ? [neckBox] : [])];
      const left = Math.min(...shapes.map((s) => s.x)) - PAD;
      const upper = Math.min(...shapes.map((s) => s.y)) - PAD;
      const right = Math.max(...shapes.map((s) => s.x + s.w)) + PAD;
      const lower = Math.max(...shapes.map((s) => s.y + s.h)) + PAD;
      if (layer.current) {
        const style = layer.current.style;
        style.left = `${String(left)}px`;
        style.top = `${String(upper)}px`;
        style.width = `${String(right - left)}px`;
        style.height = `${String(lower - upper)}px`;
        // Only what lies beyond the edge shows; in the sidebar the copy of the entry shows the row.
        style.clipPath = `inset(0 0 0 ${String(edge - left)}px)`;
      }
      const origin = { x: left, y: upper };
      place(strip.current, stripBox, origin);
      place(body.current, a, origin);
      place(tail.current, t, origin);
      place(bridge.current, bridgeBox, origin);
      place(neck.current, neckBox, origin);
      place(drop.current, dropBox, origin);
      // The text stands only where there is surface; thin rests of a row fade out.
      label.style.clipPath = reveal(labelBox, a);
      label.style.opacity = fade(covered(labelBox, a));
      if (ghostBox) {
        const g = ghostBox;
        const share = covered(g, t);
        if (share <= FADE_FROM || t.x + t.w <= g.x) dropGhost();
        else {
          ghost.style.clipPath = reveal(g, t);
          ghost.style.opacity = fade(share);
        }
      }
    };

    const settle = () => {
      if (source || !open) return;
      open = false;
      pill.classList.remove('is-open');
      dropGhost();
    };

    const snap = () => {
      m.body = { ...goal };
      m.tail = { ...goal };
      m.velocity = zero();
      m.drop = { ...dropGoal };
      m.dropVelocity = { x: 0, y: 0 };
    };

    const step = (now: number) => {
      const dt = Math.min(0.032, (now - m.last) / 1000);
      m.last = now;
      let moving = false;
      for (const key of KEYS) {
        const accel = BODY.stiffness * (goal[key] - m.body[key]) - BODY.damping * m.velocity[key];
        m.velocity[key] += accel * dt;
        m.body[key] += m.velocity[key] * dt;
        if (Math.abs(goal[key] - m.body[key]) > 0.3 || Math.abs(m.velocity[key]) > 2) moving = true;
      }
      const follow = 1 - Math.exp(-TAIL_RATE * dt);
      for (const key of ['x', 'y', 'h'] as const) {
        m.tail[key] += (m.body[key] - m.tail[key]) * follow;
        if (Math.abs(m.body[key] - m.tail[key]) > 0.3) moving = true;
      }
      m.tail.w = m.body.w;
      const spring = source ? DROP_OUT : DROP_BACK;
      for (const key of ['x', 'y'] as const) {
        const accel =
          spring.stiffness * (dropGoal[key] - m.drop[key]) - spring.damping * m.dropVelocity[key];
        m.dropVelocity[key] += accel * dt;
        m.drop[key] += m.dropVelocity[key] * dt;
        if (Math.abs(dropGoal[key] - m.drop[key]) > 0.3 || Math.abs(m.dropVelocity[key]) > 2)
          moving = true;
      }
      if (!moving) snap();
      draw();
      m.frame = moving ? requestAnimationFrame(step) : 0;
      // Drawing back ends once body and drop are in the sidebar again; the last wobble is skipped.
      const home = m.body.x + m.body.w <= edge + 2 && m.drop.x + (DROP_SIZE * m.body.h) / 2 <= edge;
      if (!moving || home) settle();
    };

    const run = () => {
      if (reducedMotion()) {
        snap();
        draw();
        settle();
        return;
      }
      if (m.frame === 0) {
        m.last = performance.now();
        m.frame = requestAnimationFrame(step);
      }
    };

    // The copy of the entry: same spacing and font, so its icon lies under the real one.
    const fill = (el: HTMLElement) => {
      const rect = el.getBoundingClientRect();
      const style = getComputedStyle(el);
      const frame = aside.getBoundingClientRect();
      edge = frame.right - px(getComputedStyle(aside).borderRightWidth);
      label.dataset['kind'] = KINDS.find(([selector]) => el.matches(selector))?.[1] ?? '';
      for (const name of COLORS) {
        const value = style.getPropertyValue(name).trim();
        if (value) pill.style.setProperty(name, value);
        else pill.style.removeProperty(name);
      }
      if (style.colorScheme) pill.style.colorScheme = style.colorScheme;
      label.replaceChildren(...Array.from(el.childNodes, (node) => node.cloneNode(true)));
      for (const node of label.querySelectorAll('[id], [title], a, button, input')) {
        node.removeAttribute('id');
        node.removeAttribute('title');
        if (node.matches('a, button, input')) node.setAttribute('tabindex', '-1');
      }
      const first = el.firstElementChild;
      const lead = first
        ? first.getBoundingClientRect().left - rect.left - px(getComputedStyle(first).marginLeft)
        : px(style.paddingLeft) + px(style.borderLeftWidth);
      const href = el instanceof HTMLAnchorElement ? el.getAttribute('href') : null;
      if (href) label.setAttribute('href', href);
      else label.removeAttribute('href');
      label.classList.toggle('is-active', el.classList.contains('active'));
      Object.assign(label.style, {
        left: `${String(rect.left)}px`,
        top: `${String(rect.top)}px`,
        height: `${String(rect.height)}px`,
        width: 'max-content',
        paddingLeft: `${String(Math.max(0, lead))}px`,
        paddingRight: `${String(Math.max(14, px(style.paddingRight)) + px(style.borderRightWidth))}px`,
        columnGap: style.columnGap,
        alignItems: style.alignItems,
        fontFamily: style.fontFamily,
        fontSize: style.fontSize,
        fontWeight: style.fontWeight,
        letterSpacing: style.letterSpacing,
      });
      radius = px(style.borderTopLeftRadius) || radius;
      pill.style.setProperty('--rail-item-radius', `${String(radius)}px`);
      pill.style.setProperty('--rail-pill-radius', `${String(radius + ROW_PAD)}px`);
      const width = Math.max(
        rect.width,
        Math.min(
          label.getBoundingClientRect().width,
          window.innerWidth - rect.left - WINDOW_GAP - REACH,
        ),
      );
      label.style.width = `${String(width)}px`;
      labelBox = { x: rect.left, y: rect.top, w: width, h: rect.height };
      filled = el;
      goal = {
        x: rect.left,
        y: rect.top - ROW_PAD,
        w: width + REACH,
        h: rect.height + 2 * ROW_PAD,
      };
      dropGoal = { x: goal.x + goal.w - goal.h / 2, y: goal.y + goal.h / 2 };
      return boxOf(rect);
    };

    // When the entry changes while the pill is open (a count, the active page) the copy follows.
    const watch = (el: HTMLElement | null) => {
      watcher?.disconnect();
      watcher = null;
      if (!el || typeof MutationObserver !== 'function') return;
      watcher = new MutationObserver(() => {
        if (source !== el) return;
        fill(el);
        run();
      });
      watcher.observe(el, {
        subtree: true,
        childList: true,
        characterData: true,
        attributes: true,
        attributeFilter: ['class'],
      });
    };

    const show = (el: HTMLElement) => {
      clearTimeout(closeTimer);
      if (el === source) return;
      if (resizing()) {
        waiting = el;
        return;
      }
      waiting = null;
      source?.removeAttribute('data-rail-pill');
      source = el;
      el.setAttribute('data-rail-pill', '');
      if (open && filled && filled !== el && !reducedMotion()) {
        // The entry left behind flows off with the tail instead of vanishing.
        ghost.replaceChildren(...Array.from(label.childNodes));
        ghost.style.cssText = label.style.cssText;
        ghost.classList.toggle('is-active', label.classList.contains('is-active'));
        ghost.dataset['kind'] = label.dataset['kind'] ?? '';
        ghost.hidden = false;
        ghostBox = { ...labelBox };
      }
      const rect = fill(el);
      watch(el);
      if (!open) {
        // Out of the sidebar: the body starts under the entry, the drop in its middle.
        m.body = inside(rect);
        m.tail = inside(rect);
        m.velocity = zero();
        m.drop = centerOf(rect);
        m.dropVelocity = { x: 0, y: 0 };
        open = true;
        pill.classList.add('is-open');
        draw();
      }
      run();
    };

    const hide = () => {
      clearTimeout(closeTimer);
      waiting = null;
      if (!source) return;
      const el = source;
      el.removeAttribute('data-rail-pill');
      source = null;
      watch(null);
      const rect = boxOf(el.getBoundingClientRect());
      goal = inside(rect);
      dropGoal = centerOf(rect);
      run();
    };

    const hideLater = () => {
      clearTimeout(closeTimer);
      closeTimer = window.setTimeout(hide, CLOSE_DELAY);
    };

    // At once and without drawing back: the list scrolled or the window changed.
    const reset = () => {
      clearTimeout(closeTimer);
      waiting = null;
      source?.removeAttribute('data-rail-pill');
      source = null;
      watch(null);
      if (m.frame !== 0) cancelAnimationFrame(m.frame);
      m.frame = 0;
      open = false;
      pill.classList.remove('is-open');
      dropGhost();
    };

    const sourceOf = (target: EventTarget | null) => {
      const el = target instanceof Element ? target.closest<HTMLElement>(RAIL_PILL_SOURCES) : null;
      return el && aside.contains(el) && !pill.contains(el) ? el : null;
    };
    const onPill = (target: EventTarget | null) => target instanceof Node && pill.contains(target);

    const onOver = (event: PointerEvent) => {
      // a touch has no pointer to follow
      if (event.pointerType === 'touch') return;
      hovering = true;
      if (onPill(event.target)) {
        clearTimeout(closeTimer);
        return;
      }
      const el = sourceOf(event.target);
      if (!el) {
        hideLater();
        return;
      }
      if (el === suppressed) return;
      suppressed = null;
      show(el);
    };
    const onLeave = () => {
      hovering = false;
      suppressed = null;
      hideLater();
    };
    const onFocusIn = (event: FocusEvent) => {
      const el = sourceOf(event.target);
      if (el && focusVisible(event.target)) show(el);
    };
    const onFocusOut = () => {
      if (!hovering) hideLater();
    };
    // A button opens something (the palette, a dialog): the pill draws back.
    const onClick = (event: MouseEvent) => {
      if (onPill(event.target)) return;
      const el = sourceOf(event.target);
      if (el && el === source && !(el instanceof HTMLAnchorElement)) {
        suppressed = el;
        hide();
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || !source) return;
      suppressed = source;
      hide();
    };
    // A press on the copy leaves the focus alone: the entry gets it, as the opener of a dialog.
    const onLabelDown = (event: MouseEvent) => {
      event.preventDefault();
    };
    // A click on the copy goes to the matching node of the entry; a modified click keeps its link.
    const onLabelClick = (event: MouseEvent) => {
      const el = source ?? filled;
      if (event.button !== 0 || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey)
        return;
      event.preventDefault();
      if (!el) return;
      const target = counterpart(event.target, label, el);
      if (!(el instanceof HTMLAnchorElement)) {
        suppressed = el;
        hide();
      }
      target?.focus({ preventScroll: true });
      target?.click();
    };

    // A scroll does not bubble and the list scrolls: listen on the way down; a focused entry stays.
    const onScroll = () => {
      const active = document.activeElement;
      const el = sourceOf(active);
      if (el && el === source && focusVisible(active)) {
        fill(el);
        run();
        return;
      }
      reset();
    };

    // The sidebar has its width: the entry that waited under the pointer gets its pill now.
    const onResized = (event: TransitionEvent) => {
      if (event.target !== aside || event.propertyName !== 'width' || !waiting) return;
      const el = waiting;
      waiting = null;
      if (el.isConnected && (hovering || el.contains(document.activeElement))) show(el);
    };

    aside.addEventListener('transitionend', onResized);
    aside.addEventListener('transitioncancel', onResized);
    aside.addEventListener('pointerover', onOver);
    aside.addEventListener('pointerleave', onLeave);
    aside.addEventListener('focusin', onFocusIn);
    aside.addEventListener('focusout', onFocusOut);
    aside.addEventListener('click', onClick);
    aside.addEventListener('keydown', onKeyDown);
    aside.addEventListener('scroll', onScroll, { capture: true, passive: true });
    label.addEventListener('mousedown', onLabelDown);
    label.addEventListener('click', onLabelClick);
    window.addEventListener('resize', reset);
    return () => {
      reset();
      clearTimeout(closeTimer);
      aside.removeEventListener('transitionend', onResized);
      aside.removeEventListener('transitioncancel', onResized);
      aside.removeEventListener('pointerover', onOver);
      aside.removeEventListener('pointerleave', onLeave);
      aside.removeEventListener('focusin', onFocusIn);
      aside.removeEventListener('focusout', onFocusOut);
      aside.removeEventListener('click', onClick);
      aside.removeEventListener('keydown', onKeyDown);
      aside.removeEventListener('scroll', onScroll, { capture: true });
      label.removeEventListener('mousedown', onLabelDown);
      label.removeEventListener('click', onLabelClick);
      window.removeEventListener('resize', reset);
    };
  }, [rail]);

  return (
    <div ref={root} className="rail-pill" aria-hidden="true">
      <span ref={layer} className="rail-pill-goo">
        <svg className="goo-defs" width="0" height="0" focusable="false">
          <defs>
            <filter id="goo-rail" colorInterpolationFilters="sRGB">
              <feGaussianBlur in="SourceGraphic" stdDeviation={BLUR} result="blur" />
              <feColorMatrix
                in="blur"
                type="matrix"
                values="1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  0 0 0 22 -10"
                result="goo"
              />
              <feMorphology in="goo" operator="dilate" radius="1" result="grown" />
              <feFlood className="rail-pill-ink" result="ink" />
              <feComposite in="ink" in2="grown" operator="in" result="outline" />
              <feMerge>
                <feMergeNode in="outline" />
                <feMergeNode in="goo" />
              </feMerge>
            </filter>
          </defs>
        </svg>
        <span ref={strip} className="rail-pill-blob is-strip" />
        <span ref={tail} className="rail-pill-blob" />
        <span ref={bridge} className="rail-pill-blob" />
        <span ref={neck} className="rail-pill-blob" />
        <span ref={body} className="rail-pill-blob is-body" />
        <span ref={drop} className="rail-pill-blob is-drop" />
      </span>
      <span ref={outgoing} className="rail-pill-content is-ghost" hidden />
      <a ref={content} className="rail-pill-content" tabIndex={-1} />
    </div>
  );
}
