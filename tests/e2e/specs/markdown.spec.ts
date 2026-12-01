import type { Locator, Page } from '@playwright/test';
import { expect, test } from '../support/fixtures';
import { record, text } from '../support/json';
import { seedProject } from '../support/seed';

// A red pixel; the browser decodes it only when the stored bytes are whole.
const PIXEL =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==';

const DESCRIPTION = [
  '## Goal',
  '',
  'Depends on #ARC-2 and **ships today**.',
  '',
  '- [ ] tests pass',
  '- [x] reviewed',
  '',
  '```mermaid',
  'graph TD; Start-->Done',
  '```',
  '',
  // handler attributes are a unit test: the browser reports them while DOMPurify still parses
  '<script>window.hacked = 1</script>',
  '',
  '[bad](javascript:window.hacked=2)',
].join('\n');

async function loaded(image: Locator): Promise<number> {
  return image.evaluate((node) => (node as unknown as { naturalWidth: number }).naturalWidth);
}

// the spec has no DOM types; the page runs this paste of one PNG file
const PASTE = `(() => {
  const node = document.querySelector('textarea[aria-label="Plan"]');
  const pixel = '${PIXEL}';
  const bytes = Uint8Array.from(atob(pixel), (letter) => letter.charCodeAt(0));
  const data = new DataTransfer();
  data.items.add(new File([bytes], 'pixel.png', { type: 'image/png' }));
  node.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }));
})()`;

async function openTicket(page: Page, title: string): Promise<Locator> {
  await page.goto('/board');
  await page
    .getByRole('region', { name: 'Backlog' })
    .getByRole('button', { name: new RegExp(title) })
    .click();
  return page.getByRole('dialog', { name: 'Ticket ARC-0001' });
}

test('ticket texts render Markdown, Mermaid, checklists, links and pasted images under the CSP', async ({
  page,
  daemon,
}) => {
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  await daemon.api('POST', tickets, { title: 'Write the docs', needsPlanning: false });
  await daemon.api('POST', tickets, { title: 'Second ticket', needsPlanning: false });
  const first = record(await daemon.api('GET', '/api/v1/tickets/ARC-0001'), 'the ticket');
  await daemon.api('PATCH', '/api/v1/tickets/ARC-0001', {
    version: record(first['ticket'], 'ticket')['version'],
    description: DESCRIPTION,
    diagram: 'graph LR; Plan-->Build-->Ship',
  });

  const panel = await openTicket(page, 'Write the docs');
  const description = panel.getByRole('tabpanel');
  await expect(description.getByRole('heading', { name: 'Goal' })).toBeVisible();
  await expect(description.getByText('ships today')).toHaveJSProperty('tagName', 'STRONG');
  // the diagram is drawn as an image of the page origin and actually decodes
  const inline = description.getByRole('img', { name: 'ARC-0001 Description' });
  await expect(inline).toBeVisible();
  expect(await loaded(inline)).toBeGreaterThan(0);
  expect(await page.evaluate('window.hacked')).toBeUndefined();
  await expect(description.getByText('bad', { exact: true })).not.toHaveAttribute('href');

  // ticking a box saves the text
  await description.getByRole('checkbox').first().click();
  await expect
    .poll(async () => {
      const detail = record(await daemon.api('GET', '/api/v1/tickets/ARC-0001'), 'the ticket');
      return text(record(detail['ticket'], 'ticket'), 'description');
    })
    .toContain('- [x] tests pass');
  await expect(description.getByRole('checkbox').first()).toBeChecked();

  // the diagram tab with pan and zoom
  await panel.getByRole('tab', { name: /Diagram/ }).click();
  const diagram = panel.getByRole('tabpanel').getByRole('img', { name: 'ARC-0001 Diagram' });
  await expect(diagram).toBeVisible();
  expect(await loaded(diagram)).toBeGreaterThan(0);
  await panel.getByRole('button', { name: 'Open ARC-0001 Diagram full size' }).click();
  const viewer = page.getByRole('dialog', { name: 'ARC-0001 Diagram' });
  const scale = viewer.getByText(/ %$/);
  const fitted = await scale.textContent();
  await viewer.getByRole('group', { name: /Diagram, \+ and - zoom/ }).focus();
  await page.keyboard.press('+');
  await expect(scale).not.toHaveText(fitted ?? '');
  await page.keyboard.press('0');
  await expect(scale).toHaveText(fitted ?? '');
  await page.keyboard.press('Escape');
  await expect(viewer).toBeHidden();

  // a ticket link autocompletes and a pasted image is stored and shown
  await panel.getByRole('tab', { name: /Plan/ }).click();
  await panel.getByRole('tabpanel').getByRole('button', { name: 'Edit' }).click();
  const box = panel.getByRole('textbox', { name: 'Plan' });
  await box.pressSequentially('After #sec');
  await panel.getByRole('option', { name: /ARC-0002 Second ticket/ }).click();
  await expect(box).toHaveValue('After #ARC-0002 ');
  await page.evaluate(PASTE);
  await expect(box).toHaveValue(
    /After #ARC-0002 !\[pixel\.png\]\(\/api\/v1\/images\/[0-9a-f]{64}\.png\)/,
  );
  const preview = panel.getByRole('region', { name: 'Preview' });
  const pasted = preview.getByRole('img', { name: 'pixel.png' });
  await expect(pasted).toBeVisible();
  await expect.poll(() => loaded(pasted)).toBe(1);
  await panel.getByRole('button', { name: 'Save (Ctrl+Enter)' }).click();
  // the preview shows the same link until the save lands and the editor closes
  await expect(box).toBeHidden();
  await expect(panel.getByRole('tabpanel').getByRole('link', { name: '#ARC-0002' })).toBeVisible();

  // the link opens the other ticket in place
  await panel.getByRole('tabpanel').getByRole('link', { name: '#ARC-0002' }).click();
  await expect(page.getByRole('dialog', { name: 'Ticket ARC-0002' })).toBeVisible();
});
