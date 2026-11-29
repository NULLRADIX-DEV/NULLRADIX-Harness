import type { MermaidLook } from '@nullradix/theme-sdk';
import { randomId } from '../../shared/lib/randomId';
import { sanitizeSvg, type CleanSvg } from './sanitize';

// The font Mermaid measures with and the image shows; a theme may name its own.
const DIAGRAM_FONT = '"trebuchet ms", verdana, arial, sans-serif';
// Longest diagram source drawn; legacy had the same Mermaid default.
const DIAGRAM_MAX_CHARS = 50_000;

// An %%{init}%% line in a diagram may not change these; Mermaid's own list comes first.
export const LOCKED_SETTINGS = [
  'secure',
  'securityLevel',
  'startOnLoad',
  'maxTextSize',
  'suppressErrorRendering',
  'maxEdges',
  'htmlLabels',
  'flowchart',
  'layout',
  'fontFamily',
  'themeCSS',
];

function family(name: string): string {
  return name.trim().replace(/["']/g, '').toLowerCase();
}

// An image cannot load web fonts: a theme font counts only when the system has it.
export function systemFonts(families: string | undefined): string {
  const fonts = (document as { fonts?: Iterable<FontFace> }).fonts ?? [];
  const loaded = new Set(Array.from(fonts, (face) => family(face.family)));
  const own = (families ?? '')
    .split(',')
    .map((name) => name.trim())
    .filter((name) => name !== '' && !loaded.has(family(name)));
  return [...own, DIAGRAM_FONT].join(', ');
}

interface DrawOptions {
  dark: boolean;
  look: MermaidLook | undefined;
}

type SetAttribute = (this: Element, name: string, value: string) => void;
type InsertBefore = (this: Node, node: Node, child: Node | null) => Node;
type AppendChild = (this: Node, node: Node) => Node;

const elements = Element.prototype as unknown as { setAttribute: SetAttribute };
const nodes = Node.prototype as unknown as { insertBefore: InsertBefore; appendChild: AppendChild };

const isStyle = (node: Node) => node instanceof Element && node.localName === 'style';

interface Drawn<T> {
  result: T;
  // CSS of the style blocks Mermaid tried to put into the page
  styles: string[];
}

// Mermaid styles inline while it draws; the CSP refuses that, CSSOM it allows, style blocks wait.
async function cspSafe<T>(work: () => Promise<T>): Promise<Drawn<T>> {
  const { setAttribute } = elements;
  const { insertBefore, appendChild } = nodes;
  const held: Node[] = [];
  elements.setAttribute = function (name, value) {
    if (
      name.toLowerCase() === 'style' &&
      (this instanceof HTMLElement || this instanceof SVGElement)
    ) {
      this.style.cssText = value;
      return;
    }
    setAttribute.call(this, name, value);
  };
  nodes.insertBefore = function (node, child) {
    if (!isStyle(node)) return insertBefore.call(this, node, child);
    held.push(node);
    return node;
  };
  nodes.appendChild = function (node) {
    if (!isStyle(node)) return appendChild.call(this, node);
    held.push(node);
    return node;
  };
  try {
    const result = await work();
    return { result, styles: held.map((node) => node.textContent ?? '') };
  } finally {
    elements.setAttribute = setAttribute;
    nodes.insertBefore = insertBefore;
    nodes.appendChild = appendChild;
  }
}

let queue: Promise<unknown> = Promise.resolve();

async function drawNow(source: string, options: DrawOptions): Promise<CleanSvg> {
  const { default: mermaid } = await import('mermaid');
  const font = systemFonts(options.look?.fontFamily);
  mermaid.initialize({
    theme: options.dark ? 'dark' : 'default',
    ...options.look,
    startOnLoad: false,
    securityLevel: 'strict',
    secure: LOCKED_SETTINGS,
    maxTextSize: DIAGRAM_MAX_CHARS,
    htmlLabels: false,
    layout: 'dagre',
    fontFamily: font,
  });
  const box = document.createElement('div');
  box.className = 'md-measure';
  box.setAttribute('aria-hidden', 'true');
  box.style.fontFamily = font;
  document.body.append(box);
  try {
    const { result, styles } = await cspSafe(() =>
      mermaid.render(`diagram-${randomId()}`, source, box),
    );
    const clean = sanitizeSvg(result.svg, styles);
    if (!clean) throw new Error('Mermaid returned no SVG');
    return clean;
  } finally {
    box.remove();
  }
}

// One drawing at a time: Mermaid keeps its settings globally.
export function drawDiagram(source: string, options: DrawOptions): Promise<CleanSvg> {
  const next = queue.then(() => drawNow(source, options));
  queue = next.catch(() => undefined);
  return next;
}

export function svgAddress(xml: string): string {
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(xml)}`;
}
