import createDOMPurify, { type Config } from 'dompurify';

// Pasted images live on this origin; data images stay possible as the CSP allows them.
const IMAGE_SRC =
  /^(\/api\/v1\/images\/[0-9a-f]{64}\.(png|jpg|webp)|data:image\/(png|jpeg|gif|webp);base64,[a-z0-9+/=\s]+)$/i;
const LINK_PROTOCOLS: readonly string[] = ['http:', 'https:', 'mailto:'];
const CODE_LANGUAGE = /^language-[\w+#.-]{1,40}$/;

// Elements the renderer made carry the nonce of the render in this attribute.
export const OWN_ATTRIBUTE = 'data-md';
const OWN_ONLY = ['data-task', 'data-ticket'];

// Where a link really goes, as the browser resolves it; null for anything but web and mail.
function linkTarget(href: string): URL | null {
  try {
    const url = new URL(href, window.location.origin);
    return LINK_PROTOCOLS.includes(url.protocol) ? url : null;
  } catch {
    return null;
  }
}

function checkHref(node: Element) {
  const href = node.getAttribute('href');
  if (href === null) return;
  const url = linkTarget(href);
  if (url === null) {
    node.removeAttribute('href');
    return;
  }
  // a same-origin address keeps its own form, such as `#plan`
  if (url.origin !== window.location.origin) {
    node.setAttribute('href', url.href);
    node.setAttribute('target', '_blank');
    node.setAttribute('rel', 'noopener noreferrer');
  }
}

const HTML_CONFIG: Config = {
  USE_PROFILES: { html: true },
  // media would load addresses the image rule never sees
  FORBID_TAGS: [
    'style',
    'form',
    'button',
    'select',
    'textarea',
    'option',
    'dialog',
    'template',
    'video',
    'audio',
    'source',
    'track',
  ],
  // `for`, roles, tab stops and popovers let a text reach or imitate controls of the app
  FORBID_ATTR: [
    'style',
    'srcset',
    'action',
    'formaction',
    'ping',
    'target',
    'poster',
    'background',
    'for',
    'role',
    'tabindex',
    'autofocus',
    'popover',
    'popovertarget',
    'popovertargetaction',
  ],
  ALLOW_ARIA_ATTR: false,
  ALLOW_DATA_ATTR: false,
  ADD_ATTR: [...OWN_ONLY, OWN_ATTRIBUTE],
};

// HTML from Markdown with scripts, handlers, foreign links, styles and fake app parts removed.
export function sanitizeHtml(dirty: string, nonce: string): string {
  const purify = createDOMPurify(window);
  purify.addHook('afterSanitizeAttributes', (node) => {
    const own = node.getAttribute(OWN_ATTRIBUTE) === nonce;
    node.removeAttribute(OWN_ATTRIBUTE);
    node.removeAttribute('id');
    const kind = node.getAttribute('class');
    const language = node.localName === 'code' && kind !== null && CODE_LANGUAGE.test(kind);
    if (!own) {
      for (const name of OWN_ONLY) node.removeAttribute(name);
      if (!language) node.removeAttribute('class');
    }
    checkHref(node);
    if (node instanceof HTMLImageElement) {
      const src = node.getAttribute('src');
      if (src !== null && !IMAGE_SRC.test(src.trim())) node.removeAttribute('src');
    } else if (node instanceof HTMLInputElement) {
      // only task boxes stay; any other input becomes a locked box
      if (node.type !== 'checkbox') node.setAttribute('type', 'checkbox');
      node.setAttribute('disabled', '');
    }
  });
  return purify.sanitize(dirty, HTML_CONFIG);
}

const svg = createDOMPurify(window);

const SVG_CONFIG: Config & { RETURN_DOM_FRAGMENT: true } = {
  USE_PROFILES: { svg: true, svgFilters: true },
  FORBID_TAGS: ['style', 'foreignObject', 'a', 'image', 'use', 'script', 'animate', 'set'],
  FORBID_ATTR: ['href', 'xlink:href'],
  RETURN_DOM_FRAGMENT: true,
};

export interface CleanSvg {
  // XML of the diagram, ready for an image address
  xml: string;
  width: number;
  height: number;
}

function size(root: SVGSVGElement): { width: number; height: number } {
  const box = (root.getAttribute('viewBox') ?? '')
    .trim()
    .split(/[\s,]+/)
    .map(Number);
  const width = box[2];
  const height = box[3];
  if (box.length === 4 && width !== undefined && height !== undefined && width > 0 && height > 0) {
    return { width, height };
  }
  const fallback = (name: string, standard: number) => {
    const value = Number.parseFloat(root.getAttribute(name) ?? '');
    return Number.isFinite(value) && value > 0 ? value : standard;
  };
  return { width: fallback('width', 800), height: fallback('height', 600) };
}

// Mermaid output as an image of fixed size; the image shows it without running anything.
export function sanitizeSvg(dirty: string, styles: readonly string[] = []): CleanSvg | null {
  const fragment = svg.sanitize(dirty, SVG_CONFIG);
  const root = fragment?.firstElementChild;
  if (!(root instanceof SVGSVGElement)) return null;
  const { width, height } = size(root);
  root.setAttribute('width', String(width));
  root.setAttribute('height', String(height));
  root.removeAttribute('style');
  // inside an image the CSS cannot load or run anything
  for (const css of [...styles].reverse()) {
    const style = root.ownerDocument.createElementNS('http://www.w3.org/2000/svg', 'style');
    style.textContent = css;
    root.insertBefore(style, root.firstChild);
  }
  return { xml: new XMLSerializer().serializeToString(root), width, height };
}
