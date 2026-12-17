import {test} from 'node:test';
import assert from 'node:assert/strict';
import {submit} from '../src/setup.mjs';

// A closed set of controls. Reading the dialog, taking a screenshot or
// requesting a download would call a method this fake does not implement.
function fixture() {
  const events = [];
  let url;
  const control = label => ({
    first: () => control(label), last: () => control(label), nth: () => control(label),
    getByRole: (role, options) => control(String(options?.name ?? role)),
    getAttribute: async () => 'false', waitFor: async () => {},
    click: async () => events.push(label), fill: async () => {}, press: async () => {},
    check: async () => events.push(label), count: async () => label.includes('next page') ? 0 : 1,
    innerText: async () => 'Project ID: demo-project', evaluateAll: async () => [],
    allInnerTexts: async () => ['owner@example.com'], filter: () => control(label),
    isChecked: async () => false,
  });
  return {events, page: {...control('page'), goto: async u => {url=u}, url: () => url,
    waitForTimeout: async () => {}, locator: control}};
}
const request = {account:'owner@example.com', project:'demo-project', dry:true,
  opts:{name:'Demo', app_name:'Demo', support_email:'owner@example.com', type:'desktop', origin:[], redirect:[]},
  rest:['openid']};
for (const command of ['projectCreate','clientCreate','consentCreate','scopesAdd','apiEnable']) {
  test(command + ' preview never submits', async () => {
    const {page,events} = fixture();
    const plan = await submit(page,{...request,command});
    assert.equal(plan.dry_run,true);
    assert.ok(!events.some(e => /Create|Save|Update|User Data Policy|enable this API/.test(e)));
  });
}
test('client creation only dismisses the dialog', async () => {
  const {page,events} = fixture();
  assert.deepEqual(await submit(page,{...request,command:'clientCreate',dry:false}),{});
  assert.deepEqual(events.slice(-2),['Create','/^(OK|Close|Done)$/']);
});
test('a redirect to another project refuses the write before touching controls', async () => {
  const {page,events} = fixture();
  page.url = () => 'https://console.cloud.google.com/auth/clients/create?project=other-project';
  await assert.rejects(submit(page,{...request,command:'clientCreate',dry:false}),{code:4});
  assert.deepEqual(events,[]);
});
test('duplicate project names stop before the form', async () => {
  const {page,events} = fixture();
  page.locator = () => ({first: () => ({waitFor: async () => {}}),
    evaluateAll: async () => [['Demo','demo-project']]});
  await assert.rejects(submit(page,{...request,command:'projectCreate',project:null,dry:false}),{code:2});
  assert.deepEqual(events,[]);
});
test('a missing dialog after Create signals an uncertain write', async () => {
  const {page} = fixture();
  const role = page.getByRole;
  page.getByRole = (r,o) => r === 'dialog' ? {} : role(r,o);
  await assert.rejects(submit(page,{...request,command:'clientCreate',dry:false}),{code:5});
});
