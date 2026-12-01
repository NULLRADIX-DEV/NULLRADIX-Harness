import type { Locator } from '@playwright/test';

// Picks an option of a custom select; selectOption works on native selects only.
export async function chooseOption(select: Locator, label: string | RegExp): Promise<void> {
  await select.click();
  const option = select
    .page()
    .getByRole(
      'option',
      typeof label === 'string' ? { name: label, exact: true } : { name: label },
    );
  await option.click();
}
