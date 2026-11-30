import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import type { MermaidLook } from '@nullradix/theme-sdk';
import { describe, expect, it, vi } from 'vitest';
import { LOCKED_SETTINGS, drawDiagram, systemFonts } from './mermaid';

const mermaid = vi.hoisted(() => ({
  initialize: vi.fn(),
  render: vi.fn(),
}));

vi.mock('mermaid', () => ({ default: mermaid }));

const SVG = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect/></svg>';

describe('drawDiagram', () => {
  it('keeps the security settings whatever the theme look says', async () => {
    mermaid.render.mockResolvedValue({ svg: SVG });
    const look = { theme: 'forest', securityLevel: 'loose', htmlLabels: true } as MermaidLook;
    await drawDiagram('graph TD', { dark: true, look });
    expect(mermaid.initialize).toHaveBeenLastCalledWith(
      expect.objectContaining({
        theme: 'forest',
        securityLevel: 'strict',
        htmlLabels: false,
        layout: 'dagre',
        secure: LOCKED_SETTINGS,
      }),
    );
    // Mermaid drops these keys from %%{init}%% lines of a diagram
    expect(LOCKED_SETTINGS).toEqual(
      expect.arrayContaining(['securityLevel', 'htmlLabels', 'flowchart', 'layout', 'secure']),
    );
  });

  it('draws one diagram at a time', async () => {
    let finish: (value: { svg: string }) => void = () => undefined;
    mermaid.render.mockReset();
    mermaid.render
      .mockImplementationOnce(() => new Promise((resolve) => (finish = resolve)))
      .mockResolvedValueOnce({ svg: SVG });
    const first = drawDiagram('graph A', { dark: false, look: undefined });
    const second = drawDiagram('graph B', { dark: false, look: undefined });
    await vi.waitFor(() => {
      expect(mermaid.render).toHaveBeenCalledTimes(1);
    });
    await Promise.resolve();
    expect(mermaid.render).toHaveBeenCalledTimes(1);
    finish({ svg: SVG });
    await Promise.all([first, second]);
    expect(mermaid.render.mock.calls.map((call: unknown[]) => call[1])).toEqual([
      'graph A',
      'graph B',
    ]);
  });
});

describe('systemFonts', () => {
  it('drops web fonts the image cannot load and ends with the built-in stack', () => {
    vi.stubGlobal(
      'document',
      Object.assign(Object.create(document) as Document, {
        fonts: [{ family: '"Geist Sans"' }],
      }),
    );
    expect(systemFonts('"Geist Sans", Georgia')).toBe(
      'Georgia, "trebuchet ms", verdana, arial, sans-serif',
    );
    vi.unstubAllGlobals();
    expect(systemFonts(undefined)).toBe('"trebuchet ms", verdana, arial, sans-serif');
  });
});

describe('the Mermaid build', () => {
  it('inserts exactly one style block, the one the draw holds back', () => {
    // the CSP-safe draw depends on this; a new way of inserting styles must fail here first
    const require = createRequire(import.meta.url);
    const core = readFileSync(require.resolve('mermaid/dist/mermaid.core.mjs'), 'utf8');
    expect(core.match(/createElement\("style"\)/g)).toHaveLength(1);
    expect(core).toContain('svg.insertBefore(style1, firstChild)');
  });
});
