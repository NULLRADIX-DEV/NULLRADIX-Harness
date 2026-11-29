import createDOMPurify, { type Config } from 'dompurify';

// Pasted images live on this origin; data images stay possible as the CSP allows them.
const IMAGE_SRC =
  /^(\/api\/v1\/images\/[0-9a-f]{64}\.(png|jpg|webp)|data:image\/(png|jpeg|gif|webp);base64,[a-z0-9+/=\s]+)$/i;
const SAFE_HREF = /^(https?:|mailto:|#|\/(?!\/))/i;
const EXTERNAL = /^(https?:|mailto:)/i;

const html = createDOMPurify(window);

html.addHook('afterSanitizeAttributes', (node) => {
  if (node instanceof HTMLAnchorElement) {
    const href = node.getAttribute('href');
    if (href !== null && !SAFE_HREF.test(href.trim())) node.removeAttribute('href');
    if (href !== null && EXTERNAL.test(href.trim())) {
      node.setAttribute('target', '_blank');
      node.setAttribute('rel', 'noopener noreferrer');
    }
  } else if (node instanceof HTMLImageElement) {
    const src = node.getAttribute('src');
    if (src !== null && !IMAGE_SRC.test(src.trim())) node.removeAttribute('src');
  } else if (node instanceof HTMLInputElement) {
    // only task boxes stay; any other input becomes a locked box
    if (node.type !== 'checkbox') node.setAttribute('type', 'checkbox');
    node.setAttribute('disabled', '');
  }
});

const HTML_CONFIG: Config = {
  USE_PROFILES: { html: true },
  FORBID_TAGS: ['style', 'form', 'button', 'select', 'textarea', 'option', 'dialog', 'template'],
  FORBID_ATTR: ['style', 'srcset', 'action', 'formaction', 'ping', 'target'],
  ALLOW_DATA_ATTR: false,
  ADD_ATTR: ['data-task', 'data-ticket'],
};

// HTML from Markdown with scripts, handlers, foreign links and styles removed.
export function sanitizeHtml(dirty: string): string {
  return html.sanitize(dirty, HTML_CONFIG);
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
  const root = fragment.firstElementChild;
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
