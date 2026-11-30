import { QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { useState } from 'react';
import { MemoryRouter } from 'react-router';
import { describe, expect, it, vi } from 'vitest';
import { createQueryClient } from '../../app/queryClient';
import { fakeApi, json, problem } from '../../test/fakeApi';
import { ThemeProvider } from '../../shared/ui/ThemeProvider';
import { MarkdownEditor } from './MarkdownEditor';
import { IMAGE_MAX_BYTES } from './images';

// the diagram preview draws through Mermaid; jsdom cannot lay out a real one
vi.mock('mermaid', () => ({
  default: {
    initialize: vi.fn(),
    render: vi.fn(() =>
      Promise.resolve({
        svg: '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect/></svg>',
      }),
    ),
  },
}));

const TICKETS = [
  { key: 'ARC-0012', title: 'Login page' },
  { key: 'ARC-0013', title: 'Logout button' },
  { key: 'OPS-0001', title: 'Deploy' },
];

const URL_OF_IMAGE = `/api/v1/images/${'b'.repeat(64)}.png`;

function Harness({
  start = '',
  onKey,
  kind = 'markdown',
}: {
  start?: string;
  onKey?: ((key: string) => void) | undefined;
  kind?: 'markdown' | 'diagram';
}) {
  const [value, setValue] = useState(start);
  const [uploads, setUploads] = useState(0);
  return (
    <>
      <MarkdownEditor
        label="Description"
        value={value}
        onChange={setValue}
        tickets={TICKETS}
        kind={kind}
        onKeyDown={(event) => onKey?.(event.key)}
        onUploadsChange={setUploads}
      />
      <output aria-label="Saved text">{value}</output>
      <output aria-label="Uploads">{uploads}</output>
    </>
  );
}

function setup(
  start = '',
  onKey?: (key: string) => void,
  kind: 'markdown' | 'diagram' = 'markdown',
) {
  const api = fakeApi({
    'POST /api/v1/images': () => json(201, { name: `${'b'.repeat(64)}.png`, url: URL_OF_IMAGE }),
  });
  render(
    <QueryClientProvider client={createQueryClient({ retry: false })}>
      <ThemeProvider>
        <MemoryRouter>
          <Harness start={start} onKey={onKey} kind={kind} />
        </MemoryRouter>
      </ThemeProvider>
    </QueryClientProvider>,
  );
  return { api, box: screen.getByRole('textbox', { name: 'Description' }) };
}

const text = () => screen.getByLabelText('Saved text').textContent;
const uploads = () => screen.getByLabelText('Uploads').textContent;

function png(name: string, byte: number): File {
  return new File([new Uint8Array([byte])], name, { type: 'image/png' });
}

function paste(box: HTMLElement, files: File[], text = '') {
  fireEvent.paste(box, {
    clipboardData: {
      files,
      items: [],
      types: ['Files'],
      getData: (kind: string) => (kind === 'text/plain' ? text : ''),
    },
  });
}

describe('MarkdownEditor', () => {
  it('shows the text rendered next to the box', async () => {
    const { box } = setup();
    await userEvent.type(box, '## Plan');
    const preview = screen.getByRole('region', { name: 'Preview' });
    expect(await within(preview).findByRole('heading', { name: 'Plan' })).toBeInTheDocument();
  });

  it('suggests tickets after a hash and inserts the chosen key with Enter', async () => {
    const onKey = vi.fn();
    const { box } = setup('', onKey);
    await userEvent.type(box, 'Needs #log');
    const list = screen.getByRole('listbox', { name: 'Tickets' });
    const options = within(list).getAllByRole('option');
    expect(options.map((option) => option.textContent)).toEqual([
      'ARC-0012 Login page',
      'ARC-0013 Logout button',
    ]);
    expect(options[0]).toHaveAttribute('aria-selected', 'true');
    expect(box).toHaveAttribute('aria-activedescendant', options[0]?.id);

    await userEvent.keyboard('{ArrowDown}{Enter}');
    expect(text()).toBe('Needs #ARC-0013 ');
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    expect(onKey).not.toHaveBeenCalledWith('Enter');
    await userEvent.type(box, 'next');
    expect(text()).toBe('Needs #ARC-0013 next');
  });

  it('takes a suggestion by click and closes the list with Escape only', async () => {
    const onKey = vi.fn();
    const { box } = setup('', onKey);
    await userEvent.type(box, '#arc-1');
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    expect(onKey).not.toHaveBeenCalledWith('Escape');

    await userEvent.type(box, '2');
    await userEvent.click(
      within(screen.getByRole('listbox')).getByRole('option', { name: /ARC-0012/ }),
    );
    expect(text()).toBe('#ARC-0012 ');
    expect(box).toHaveFocus();
  });

  it('stores a pasted image and links it where the caret was', async () => {
    const { api, box } = setup('Before after');
    await userEvent.click(box);
    (box as HTMLTextAreaElement).setSelectionRange(7, 7);
    paste(box, [
      new File([new Uint8Array([0x89, 0x50, 0x4e, 0x47])], 'shot.png', { type: 'image/png' }),
    ]);

    await waitFor(() => {
      expect(text()).toBe(`Before ![shot.png](${URL_OF_IMAGE})after`);
    });
    const [upload] = api.requests('POST /api/v1/images');
    expect(upload?.headers.get('content-type')).toBe('application/octet-stream');
    expect(new Uint8Array((await upload?.arrayBuffer()) ?? new ArrayBuffer(0))).toEqual(
      new Uint8Array([0x89, 0x50, 0x4e, 0x47]),
    );
  });

  it('refuses large or unknown images before sending and removes a failed upload', async () => {
    const { api, box } = setup('x');
    paste(box, [new File([new Uint8Array(IMAGE_MAX_BYTES + 1)], 'big.png', { type: 'image/png' })]);
    expect(await screen.findByRole('alert')).toHaveTextContent('big.png is larger than 5 MiB.');
    paste(box, [new File(['<svg/>'], 'vector.svg', { type: 'image/svg+xml' })]);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'vector.svg is no PNG, JPEG or WebP image.',
    );
    expect(api.requests('POST /api/v1/images')).toHaveLength(0);

    api.set('POST /api/v1/images', () =>
      problem(503, 'image-store-full', 'the image store is full'),
    );
    paste(box, [new File([new Uint8Array([1])], 'shot.png', { type: 'image/png' })]);
    expect(await screen.findByRole('alert')).toHaveTextContent('the image store is full');
    expect(text()).toBe('x');
  });

  it('keeps several images apart while they upload, fail or the user types', async () => {
    const { api, box } = setup('Start ');
    const answers = new Map<number, (response: Response) => void>();
    api.set('POST /api/v1/images', async (request) => {
      const [byte = 0] = new Uint8Array(await request.arrayBuffer());
      return new Promise<Response>((resolve) => answers.set(byte, resolve));
    });
    await userEvent.click(box);
    paste(box, [png('a.png', 1), png('b.png', 2), png('c.png', 3)]);
    expect(uploads()).toBe('3');
    expect(text()).toMatch(
      /^Start !\[Uploading a\.png\.\.\.\]\(upload:[\w-]+\)!\[Uploading b\.png\.\.\.\]\(upload:[\w-]+\)!\[Uploading c\.png\.\.\.\]\(upload:[\w-]+\)$/,
    );
    await userEvent.type(box, ' typed');
    await waitFor(() => {
      expect(answers.size).toBe(3);
    });
    const url = (byte: number) => `/api/v1/images/${String(byte).repeat(64)}.png`;
    answers.get(3)?.(json(201, { name: '', url: url(3) }));
    answers.get(1)?.(problem(503, 'image-store-full', 'the image store is full'));
    answers.get(2)?.(json(201, { name: '', url: url(2) }));
    await waitFor(() => {
      expect(uploads()).toBe('0');
    });
    expect(text()).toBe(`Start ![b.png](${url(2)})![c.png](${url(3)}) typed`);
    expect(screen.getByRole('alert')).toHaveTextContent('the image store is full');
  });

  it('keeps dollar patterns of a file name as text and drops its brackets', async () => {
    const { box } = setup('Start ');
    await userEvent.click(box);
    paste(box, [png("a$&b$'c$`d]e[.png", 1)]);
    await waitFor(() => {
      expect(text()).toBe(`Start ![a$&b$'c$\`de.png](${URL_OF_IMAGE})`);
    });
  });

  it('shows every refusal when several pasted files are refused', async () => {
    const { box } = setup();
    paste(box, [
      new File([new Uint8Array(IMAGE_MAX_BYTES + 1)], 'big.png', { type: 'image/png' }),
      new File(['<svg/>'], 'vector.svg', { type: 'image/svg+xml' }),
    ]);
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('big.png is larger than 5 MiB.');
    expect(alert).toHaveTextContent('vector.svg is no PNG, JPEG or WebP image.');
  });

  it('labels a preview box with its own item, not its sub-items', async () => {
    setup('- [ ] parent\n  - child');
    const preview = screen.getByRole('region', { name: 'Preview' });
    expect(await within(preview).findByRole('checkbox', { name: 'parent' })).toBeInTheDocument();
  });

  it('keeps text pasted together with an image', async () => {
    const { box } = setup();
    await userEvent.click(box);
    paste(box, [png('shot.png', 1)], 'Caption ');
    await waitFor(() => {
      expect(text()).toBe(`Caption ![shot.png](${URL_OF_IMAGE})`);
    });
  });

  it('takes no images into a diagram', async () => {
    const { api, box } = setup('graph TD', undefined, 'diagram');
    paste(box, [png('shot.png', 1)]);
    await userEvent.type(box, ';');
    expect(text()).toBe('graph TD;');
    expect(api.requests('POST /api/v1/images')).toHaveLength(0);
  });

  it('renders the preview only after a pause in typing', async () => {
    const { box } = setup();
    await userEvent.type(box, '## Plan');
    const preview = screen.getByRole('region', { name: 'Preview' });
    expect(within(preview).queryByRole('heading')).not.toBeInTheDocument();
    expect(await within(preview).findByRole('heading', { name: 'Plan' })).toBeInTheDocument();
  });
});
