/**
 * Passkeys end to end against the real server, through Chromium's virtual
 * authenticator: one is made in the account settings (`/?settings=security`) after
 * the session steps up with the password, renamed, signs in on the sign-in page naming
 * no account (a step-up of its own), and is removed from a session the password signed
 * in, which steps up with it in one tap. And a browser that
 * makes no passkeys (Chromium's engine or Safari's, `PublicKeyCredential` taken away):
 * the sign-in page and the settings offer the password alone, and say why.
 */
import { expect, test, type Locator, type Page } from '@playwright/test';

import { person, register, signInOnPage, watchErrors, type Schemas } from './support.ts';

test.use({ locale: 'en-US' });

/** Signs out from the settings; the page starts again at the sign-in form. */
async function signOut(page: Page): Promise<void> {
  await page.getByTestId('open-settings').click();
  await page.getByTestId('settings-dialog').getByRole('button', { name: 'Sign out' }).click();
  await page.waitForURL((url) => url.pathname === '/');
  await expect(page.getByTestId('sign-in-form')).toBeVisible();
}

/** The account settings, opened at their security part by the address that asks for it. */
async function securitySettings(page: Page): Promise<Locator> {
  await page.goto('/?settings=security');
  const section = page.getByTestId('settings-dialog').getByTestId('passkeys');
  await expect(section).toBeVisible();
  // Told once: the address no longer asks.
  await expect(page).toHaveURL((url) => !url.searchParams.has('settings'));
  return section;
}

async function closeSettings(page: Page): Promise<void> {
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('settings-dialog')).toBeHidden();
}

test('a passkey is made after a step-up, signs in naming no account, and steps up in one tap to be removed', async ({
  page,
  baseURL,
  browserName,
}) => {
  test.skip(browserName !== 'chromium', 'the virtual authenticator is reached through CDP');
  const errors = watchErrors(page);
  const who = person('passkey');
  await register(baseURL ?? '', who);
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('WebAuthn.enable');
  await cdp.send('WebAuthn.addVirtualAuthenticator', {
    options: {
      protocol: 'ctap2',
      transport: 'internal',
      hasResidentKey: true,
      hasUserVerification: true,
      isUserVerified: true,
      automaticPresenceSimulation: true,
    },
  });

  await page.goto('/');
  await signInOnPage(page, who);
  let section = await securitySettings(page);
  await expect(section.getByTestId('passkeys-none')).toBeVisible();
  await section.getByTestId('passkey-name').fill('Laptop');
  await section.getByTestId('passkey-add').click();
  // Making one asks the session to step up, and there is no passkey yet to do it with.
  const stepUp = page.getByTestId('step-up-dialog');
  await expect(stepUp).toBeVisible();
  await expect(stepUp.getByTestId('step-up-passkey')).toHaveCount(0);
  await stepUp.getByTestId('step-up-password').fill(who.password);
  await stepUp.getByTestId('step-up-submit').click();
  await expect(stepUp).toBeHidden();
  await expect(section.getByTestId('passkey-label')).toHaveText('Laptop');

  await section.getByRole('button', { name: 'Rename: Laptop' }).click();
  await section.getByTestId('passkey-rename-field').fill('Work laptop');
  await section.getByRole('button', { name: 'Save' }).click();
  await expect(section.getByTestId('passkey-label')).toHaveText('Work laptop');
  await closeSettings(page);

  // Signed out, the passkey signs in: the page names no account for it.
  await signOut(page);
  await page.getByTestId('passkey-sign-in').click();
  await expect(page.getByTestId('app-shell')).toBeVisible();
  section = await securitySettings(page);
  await expect(section.getByTestId('passkey')).toContainText('last used');

  // A passkey's sign-in is a step-up of its own: making another asks nothing first, and
  // the browser, which holds the account's passkey already, makes no second.
  const steppedUp = async (): Promise<Schemas['StepUpState']> =>
    (await (await page.request.get('/api/v1/users/me/step-up')).json()) as Schemas['StepUpState'];
  expect((await steppedUp()).method).toBe('passkey');
  await section.getByTestId('passkey-name').fill('Second');
  await section.getByTestId('passkey-add').click();
  await expect(section.getByTestId('passkeys-problem')).toHaveText(
    'This device already holds a passkey for your account.',
  );
  await expect(stepUp).toHaveCount(0);
  await expect(section.getByTestId('passkey')).toHaveCount(1);
  await closeSettings(page);

  // Removed in a session the password signed in (one the passkey signed in ends with it),
  // which has not stepped up: the passkey does it in one tap.
  await signOut(page);
  await signInOnPage(page, who);
  expect((await steppedUp()).method).toBeUndefined();
  section = await securitySettings(page);
  await section.getByTestId('passkey-remove').click();
  await page.getByRole('alertdialog').getByRole('button', { name: 'Remove', exact: true }).click();
  await expect(stepUp).toBeVisible();
  await stepUp.getByTestId('step-up-passkey').click();
  await expect(stepUp).toBeHidden();
  await expect(section.getByTestId('passkeys-none')).toBeVisible();
  expect((await steppedUp()).method).toBeUndefined();
  await expect(page.getByTestId('app-shell')).toBeVisible();
  expect(errors).toEqual([]);
});

test('a browser that makes no passkeys is offered the password alone', async ({
  page,
  baseURL,
}) => {
  const errors = watchErrors(page);
  const who = person('no-passkeys');
  await register(baseURL ?? '', who);
  await page.addInitScript(() => {
    Reflect.deleteProperty(window, 'PublicKeyCredential');
  });

  const options = page.waitForResponse((answer) =>
    new URL(answer.url()).pathname.endsWith('/api/v1/login-options'),
  );
  await page.goto('/');
  // The server takes passkeys; this browser makes none.
  expect(((await (await options).json()) as Schemas['LoginOptions']).passkeys).toBe(true);
  await expect(page.getByTestId('sign-in-form')).toBeVisible();
  await expect(page.getByTestId('passkey-sign-in')).toHaveCount(0);

  await signInOnPage(page, who);
  const section = await securitySettings(page);
  await expect(section.getByTestId('passkeys-unsupported')).toBeVisible();
  await expect(section.getByTestId('passkey-add')).toHaveCount(0);
  await expect(section.getByTestId('passkeys-none')).toBeVisible();
  expect(errors).toEqual([]);
});
