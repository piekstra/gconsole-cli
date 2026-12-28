// Form controls observed by oauth-app.mjs. Rust owns the profile and the
// independent API reads. Never forward browser diagnostics or dialog text.
import { createRequire } from 'node:module';
import { join, isAbsolute } from 'node:path';
import { readFileSync, writeFileSync } from 'node:fs';

const CONSOLE = 'https://console.cloud.google.com';
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

export function namedProjects([headers, ...rows], name) {
  const labels = headers.map(h => h.toLowerCase().trim());
  const col = re => labels.findIndex(label => re.test(label));
  const n = col(/^(project )?name$/), id = col(/^(project )?id$/);
  if (n < 0 || id < 0 || rows.some(row => !row[n] || !row[id])) throw {code:4};
  return rows.filter(row => row[n] === name).map(row => row[id]);
}

export async function submit(page, {command, project: P, account, dry, opts, rest, marker, proposed}) {
  let submitted = false;
  function fail(code, message) {
    throw {code, message};
  }
  async function go(page, path) {
    const url = new URL(path, CONSOLE);
    url.searchParams.set('authuser', account);
    if (P) url.searchParams.set('project', P);
    await page.goto(url.href, {waitUntil: 'domcontentloaded', timeout: 60000});
    await page.waitForTimeout(6000);
    const here = new URL(page.url());
    if (here.origin !== CONSOLE) fail(3, 'sign in again');
    if (here.searchParams.get('authuser') !== account)
      fail(4, 'wrong account');
    if (P && here.searchParams.get('project') !== P) fail(4, 'wrong project');
    if (here.pathname !== path && path !== '/auth/overview/create'
        && !(path.startsWith('/apis/api/') && here.pathname.endsWith('/' + path.split('/')[3])))
      fail(4, 'unexpected page');
  }
  async function need(locator, what, timeout = 20000) {
    try {
      await locator.first().waitFor({ state: 'visible', timeout });
    } catch {
      fail(4, `the console shows no ${what}; it may have changed: look at the window and update this script`);
    }
    return locator.first();
  }

  // Offers that cover the page (the free trial's "Start free"). Only a
  // "Dismiss" or "No thanks" is pressed; never one that starts or buys anything.
  async function dismissOffers(page) {
    const dialog = page.locator('[role=dialog]:visible, [role=alertdialog]:visible').first();
    if (!(await dialog.count())) return false;
    const no = dialog.getByRole('button', { name: /^(Dismiss|No thanks)$/ });
    if (!(await no.count())) return false;

    await no.first().click();
    await page.waitForTimeout(1500);
    return true;
  }

  // --- project create --------------------------------------------------------------
  // The ids of the projects named `name` in the console's project list. Project
  // names are not unique, so a second Create would make a second project.
  async function projectsNamed(page, name, expected) {
    await go(page, '/cloud-resource-manager');
    const table = page.locator('table:visible');
    const empty = /^No projects (found|to display)$/i;
    const ids = [];
    for (let index = 0; index < 20; index++) {
      await need(table, 'project list');
      if (await table.count() !== 1) fail(4, 'ambiguous project list');
      await need(table.locator('tr td:visible').or(page.getByText(empty)), 'loaded project list');
      if (await page.locator('[aria-busy=true]:visible, [role=progressbar]:visible, [role=alert]:visible').count())
        fail(4, 'project list incomplete');
      const next = page.getByRole('button', { name: /next page/i });
      const more = await next.count() && await next.first().isEnabled();
      if (more && !expected) fail(4, 'cannot check for duplicates across pages');
      const rows = await page.locator('table:visible tr').evaluateAll(trs =>
        trs.map(tr => [...tr.querySelectorAll('td,th')].map(c => c.innerText.trim())));
      const emptyRow = rows.length === 2 && rows[1].length === 1 && empty.test(rows[1][0]);
      if (!more && (emptyRow || (rows.length <= 1 && await page.getByText(empty).isVisible()))) return ids;
      if (rows.length < 2) fail(4, 'project list did not load');
      ids.push(...namedProjects(rows, name));
      if (!more || ids.includes(expected)) return ids;
      await next.first().click();
      await page.waitForTimeout(1200);
    }
    fail(5, 'project not found within twenty pages');
  }

  async function projectCreate(page) {
    const taken = await projectsNamed(page, opts.name, proposed);
    if (proposed) {
      if (!taken.includes(proposed)) fail(5, 'pending project is not visible');
      return {project:proposed, reconciled:true};
    }
    if (taken.length) fail(2, `a project named ${opts.name} already exists: ${taken.join(', ')}. Use it with --project, or pick another name`);
    await go(page, '/projectcreate');
    const name = await need(page.getByRole('textbox', { name: 'Project name' }), 'Project name field');
    await name.fill(opts.name);
    await page.waitForTimeout(2500);
    const form = await page.locator('form:visible').first().innerText();
    const id = /Project ID: ([a-z][a-z0-9-]{4,28}[a-z0-9])/.exec(form)?.[1];
    if (!id) fail(4, 'the form shows no proposed project id');
    if (dry) return ({ command, dry_run: true, project: id, name: opts.name });
    const create = await need(page.getByRole('button', { name: 'Create', exact: true }), 'Create button');
    writeFileSync(marker, id, {flag:'wx', mode:0o600, flush:true});
    submitted = true;
    await create.click();
    for (let i = 0; i < 12; i++) {
      await sleep(5000);

      if ((await projectsNamed(page, opts.name, id)).includes(id)) return ({ command, project: id, name: opts.name, created: true });
    }
    fail(5, `project ${id} is not in the project list after a minute. Do not run this again: it may still be on its way. Run it with --dry-run in a few minutes, which refuses the name once the project shows`);
  }

  // --- api enable --------------------------------------------------------------------
  async function apiEnable(page) {
    const out = [];
    for (const svc of rest) {
      await go(page, `/apis/api/${svc}/metrics`);
      const enabled = async () => {
        const url = new URL(page.url());
        return url.origin === CONSOLE && url.pathname === `/apis/api/${svc}/metrics`
          && url.searchParams.get('project') === P
          && await page.getByRole('button', {name:/^Disable( this)? API$/i}).first().isVisible();
      };
      if (await enabled()) {
        out.push({ service: svc, enabled: true, already: true });
        continue;
      }
      const enable = await need(page.locator('button[aria-label="enable this API"]:visible'), `Enable button for ${svc}`);
      if (dry) {
        out.push({ service: svc, enabled: false, would_enable: true });
        continue;
      }
      submitted = true;
      await enable.click();
      let on = false;
      for (let i = 0; i < 30 && !on; i++) {
        await sleep(3000);
        await dismissOffers(page);
        on = await enabled();
      }
      if (!on) fail(5, `${svc} did not turn on within 90 seconds`);
      out.push({ service: svc, enabled: true });
    }
    return ({ command, project: P, dry_run: dry, apis: out });
  }

  // --- consent create ------------------------------------------------------------------
  async function consentCreate(page) {
    await go(page, '/auth/overview/create');
    if (!/\/auth\/overview\/create/.test(page.url())) return {existing:true};
    const form = page.locator('form:visible').first();
    await (await need(form.getByRole('textbox', { name: 'App name' }), 'App name field')).fill(opts.app_name);
    const combo = await need(form.getByRole('combobox'), 'User support email list');
    if ((await combo.getAttribute('aria-expanded')) !== 'true') await combo.click();
    await page.waitForTimeout(1200);
    const options = page.locator('[role=option]:visible');
    const texts = (await options.allInnerTexts()).map((t) => t.trim().toLowerCase());
    const at = texts.indexOf(opts.support_email.toLowerCase());
    if (at < 0) fail(2, 'the support email list does not offer that address: the signed-in account or a group it manages must be it');
    await options.nth(at).click();
    await page.waitForTimeout(800);
    await form.getByRole('button', { name: 'Next' }).first().click();
    await page.waitForTimeout(2000);
    const audience = opts.internal ? 'Internal' : 'External';
    await (await need(form.getByRole('radio', { name: audience }), `${audience} audience`)).check();
    await page.waitForTimeout(600);
    await form.getByRole('button', { name: 'Next' }).last().click();
    await page.waitForTimeout(2000);
    const contact = await need(form.getByRole('textbox', { name: 'Text field for emails' }), 'contact email field');
    await contact.fill(opts.support_email);
    await contact.press('Enter');
    await page.waitForTimeout(800);
    await form.getByRole('button', { name: 'Next' }).last().click();
    await page.waitForTimeout(2000);
    await need(form.getByRole('checkbox', { name: /User Data Policy/ }), 'User Data Policy agreement');
    if (dry) return ({ command, project: P, dry_run: true, audience: audience.toLowerCase(), waiting_on: 'the owner\'s agreement' });
    // The agreement is the owner's: they tick it and press Create.
    // The window stays where it is; `gconsole browser front` is their way to it.
    submitted = true;
    const minutes = 15;
    for (let i = 0; i < minutes * 12; i++) {
      await sleep(5000);
      if (!/\/auth\/overview\/create/.test(page.url())) {
        return {};
      }
    }
    fail(5, `the form was not submitted within ${minutes} minutes`);
  }

  async function scopesAdd(page) {
    await go(page, '/auth/scopes');
    await (await need(page.getByRole('button', { name: /Add or remove scopes/i }), 'Add or remove scopes button')).click();
    await page.waitForTimeout(3000);
    for (const scope of rest) {
      const box = await need(page.locator('textarea:visible'), 'Manually add scopes box');
      await box.fill(scope);
      await (await need(page.getByRole('button', { name: /Add to table/i }), 'Add to table button')).click();
      await page.waitForTimeout(2000);
      const tail = scope.includes('/auth/') ? scope.slice(scope.indexOf('/auth/')) : scope;
      // A short scope can also prefix a broader scope.
      const literal = tail.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
      const row = page.getByRole('row').filter({ hasText: new RegExp(literal + '(?=\\s|$)') });
      if ((await row.count()) !== 1) fail(4, `${scope} did not appear in the scope table`);
      const box2 = row.first().getByRole('checkbox');
      if ((await box2.count()) && !(await box2.isChecked())) await box2.check();
    }
    if (dry) return ({ command, project: P, dry_run: true, scopes: rest });
    submitted = true;
    await (await need(page.getByRole('button', { name: /^Update$/ }), 'Update button')).click();
    await page.waitForTimeout(3000);
    await (await need(page.getByRole('button', { name: /^Save$/ }).last(), 'Save button')).click();
    await page.waitForTimeout(6000);
    return {};
  }

  async function clientCreate(page) {
    const type = { desktop: 'Desktop app', web: 'Web application' }[opts.type];
    await go(page, '/auth/clients/create');
    const form = page.locator('form:visible').first();
    const combo = await need(form.getByRole('combobox'), 'Application type list');
    if ((await combo.getAttribute('aria-expanded')) !== 'true') await combo.click();
    await page.waitForTimeout(1200);
    await (await need(page.getByRole('option', { name: type, exact: true }), `${type} option`)).click();
    await page.waitForTimeout(1500);
    await (await need(form.getByRole('textbox', { name: 'Name' }), 'Name field')).fill(opts.name);
    if (opts.type === 'web') {
      // Two "Add URI" buttons: the first under JavaScript origins, the second
      // under redirect URIs. Their fields are named "URIs 1", "URIs 2"… in each
      // section, origins first in the page.
      const add = form.getByRole('button', { name: /Add URI/i });
      if ((await add.count()) < 2) fail(4, 'the form shows fewer than two Add URI buttons');
      const uris = () => form.getByRole('textbox', { name: /^URIs \d+/ });
      for (const [i, o] of opts.origin.entries()) {
        await add.nth(0).click();
        await page.waitForTimeout(600);
        await uris().nth(i).fill(o);
      }
      for (const r of opts.redirect) {
        await add.nth(1).click();
        await page.waitForTimeout(600);
        await uris().last().fill(r);
      }
      const values = await uris().evaluateAll((es) => es.map((e) => e.value));
      const want = [...opts.origin, ...opts.redirect];
      if (values.join('\n') !== want.join('\n')) fail(4, `the URI fields read ${JSON.stringify(values)}, not ${JSON.stringify(want)}`);
    }
    if (dry) return ({ command, project: P, dry_run: true, type: opts.type, name: opts.name, origins: opts.origin, redirect_uris: opts.redirect });
    const create = await need(form.getByRole('button', { name: 'Create', exact: true }), 'Create button');
    // Reserve before the click, even if the browser disconnects during it.
    writeFileSync(marker, '', {flag:'wx', mode:0o600});
    submitted = true;
    await create.click();
    // Never inspect the creation response, text or downloads.
    const close = await need(page.getByRole('dialog').getByRole('button', { name: /^(OK|Close|Done)$/ }), 'the dialog\'s close button', 30000);
    await close.click();
    await page.waitForTimeout(2000);
    return {};
  }
  try {
    return await ({projectCreate, apiEnable, scopesAdd, consentCreate, clientCreate})[command](page);
  } catch (e) {
    throw {code: submitted ? 5 : e.code};
  }
}

export async function main() {
  const request = JSON.parse(readFileSync(0, 'utf8'));
  let page;
  try {
    const base = process.env.PLAYWRIGHT_DIR;
    if (Number(process.versions.node.split(".")[0]) < 22 || !base || !isAbsolute(base)) throw {code: 8};
    const require = createRequire(join(base, 'package.json'));
    const {chromium} = require(join(base, 'node_modules', 'playwright-core'));
    if (!chromium) throw {code: 8};
    const browser = await chromium.connectOverCDP('http://localhost:' + request.port, {timeout: 20000});
    // Rust owns this target and closes it even if Node dies.
    const context = browser.contexts()[0];
    for (const candidate of context.pages()) {
      if (candidate.url() !== 'about:blank') continue;
      const session = await context.newCDPSession(candidate);
      const {targetInfo} = await session.send('Target.getTargetInfo');
      await session.detach();
      if (targetInfo.targetId === request.target) { page = candidate; break; }
    }
    if (!page) throw {code:4};
    const result = await submit(page, request);
    // Keep the pipe bounded. Rust already holds every user-supplied option.
    const output = request.command === 'projectCreate'
      ? {project:result.project, created:result.created, reconciled:result.reconciled}
      : request.command === 'apiEnable' ? {apis:result.apis} : {existing:result.existing};
    await new Promise(resolve => process.stdout.write(JSON.stringify(output), resolve));
  } catch (e) {
    process.exitCode = [2,3,5,8].includes(e.code) ? e.code : 4;
  } finally {
    if (page) await page.close().catch(() => {});
  }
  process.exit(process.exitCode || 0);
}
