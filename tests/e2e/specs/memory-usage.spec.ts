import { expect, test } from '../support/fixtures';
import { text } from '../support/json';
import type { Daemon } from '../support/daemon';

let calls = 0;

// An agent's call to a memory tool: the MCP endpoint counts every call as an agent's.
async function tool(daemon: Daemon, name: string, args: Record<string, string>) {
  calls += 1;
  await daemon.api('POST', '/api/v1/memory/rpc', {
    jsonrpc: '2.0',
    id: calls,
    method: 'tools/call',
    params: { name, arguments: args },
  });
}

async function note(daemon: Daemon, title: string): Promise<string> {
  return text(
    await daemon.api('POST', '/api/v1/memory', {
      kind: 'knowledge',
      title,
      body: `${title} is described here.`,
      scope: 'global',
    }),
    'id',
  );
}

test('the page sorts by use and lists the searches without a hit, also on a narrow screen', async ({
  page,
  daemon,
}) => {
  const read = await note(daemon, 'Often read note');
  await note(daemon, 'Never read note');
  await tool(daemon, 'memory_get', { id: read });
  await tool(daemon, 'memory_get', { id: read });
  await tool(daemon, 'memory_search', { query: 'Kubernetes ingress' });
  await tool(daemon, 'memory_search', { query: 'ingress kubernetes' });

  await page.goto('/memory');
  const used = page.getByRole('button', { name: /Often read note/ });
  await expect(used.getByText(/^2\u00d7 \u00b7 /)).toBeVisible();
  await expect(
    page.getByRole('button', { name: /Never read note/ }).getByText('Unused'),
  ).toBeVisible();

  await page.getByRole('combobox', { name: 'Sort' }).click();
  await page.getByRole('option', { name: 'Unused first' }).click();
  await expect(page).toHaveURL(/sort=unused/);
  const rows = page.locator('[data-memory-id]');
  await expect(rows.first()).toContainText('Never read note');
  await expect(rows.last()).toContainText('Often read note');

  await page.getByRole('radio', { name: 'Gaps' }).click();
  const gaps = page.getByRole('list', { name: 'Searches without a hit' });
  await expect(gaps.getByRole('listitem')).toHaveCount(1);
  await expect(gaps).toContainText('ingress kubernetes');
  await expect(gaps).toContainText('2 times');

  await page.setViewportSize({ width: 390, height: 844 });
  const overflow = await page.evaluate<number>(
    'document.documentElement.scrollWidth - document.documentElement.clientWidth',
  );
  expect(overflow).toBeLessThanOrEqual(0);

  await gaps.getByRole('button', { name: /Dismiss the search/ }).click();
  await expect(page.getByText('No search without a hit.')).toBeVisible();
});
