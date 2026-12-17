import {test} from 'node:test';
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync, existsSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {namedProjects,submit} from '../src/setup.mjs';

// A closed set of controls. Reading the dialog, taking a screenshot or
// requesting a download would call a method this fake does not implement.
function fixture(rows = [['Name','ID'],['Other','demo-other']]) {
  const events = [];
  let url;
  const control = label => ({
    first: () => control(label), last: () => control(label), nth: () => control(label),
    getByRole: (role, options) => control(String(options?.name ?? role)),
    getAttribute: async () => 'false', waitFor: async () => {},
    click: async () => events.push(label), fill: async () => {}, press: async () => {},
    check: async () => events.push(label), count: async () => label.includes('next page') || label.includes('aria-busy') ? 0 : 1,
    locator:control, or:()=>control(label),
    innerText: async () => 'Project ID: demo-project', evaluateAll: async () => rows, isVisible: async () => true,
    allInnerTexts: async () => ['owner@example.com'], filter: () => control(label),
    isChecked: async () => false,
  });
  return {events, page: {...control('page'), goto: async u => {url=u}, url: () => url,
    waitForTimeout: async () => {}, locator: control, getByText:()=>({isVisible:async()=>false})}};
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
test('client creation only dismisses the dialog', async t => {
  const marker = pending(t);
  const {page,events} = fixture();
  assert.deepEqual(await submit(page,{...request,command:'clientCreate',dry:false,marker}),{});
  assert.deepEqual(events.slice(-2),['Create','/^(OK|Close|Done)$/']);
});
test('a redirect to another project refuses the write before touching controls', async t => {
  const marker = pending(t);
  const {page,events} = fixture();
  page.url = () => 'https://console.cloud.google.com/auth/clients/create?project=other-project';
  await assert.rejects(submit(page,{...request,command:'clientCreate',dry:false,marker}),{code:4});
  assert.deepEqual(events,[]);
});
test('duplicate project names stop before the form', async () => {
  const {page,events} = fixture([['Name','ID'],['Demo','demo-project']]);
  await assert.rejects(submit(page,{...request,command:'projectCreate',project:null,dry:false}),{code:2});
  assert.deepEqual(events,[]);
});
test('a missing dialog after Create signals an uncertain write', async t => {
  const marker = pending(t);
  const {page} = fixture();
  const role = page.getByRole;
  page.getByRole = (r,o) => r === 'dialog' ? {} : role(r,o);
  await assert.rejects(submit(page,{...request,command:'clientCreate',dry:false,marker}),{code:5});
});

function pending(t) {
  const dir = mkdtempSync(join(tmpdir(), 'setup-'));
  t.after(() => rmSync(dir, {recursive:true}));
  return join(dir,'pending');
}
test('a pending client cannot be submitted twice', async t => {
  const marker = pending(t);
  const {page,events} = fixture();
  const live = {...request,command:'clientCreate',dry:false,marker};
  await submit(page,live);
  assert.ok(existsSync(marker));
  await assert.rejects(submit(page,live));
  assert.equal(events.filter(e => e === 'Create').length,1);
});
test('project names and IDs are distinct columns', () => {
  const rows = [['Project ID','Name'],['demo-project','demo-project'],['demo-other','Other']];
  assert.deepEqual(namedProjects(rows,'demo-project'),['demo-project']);
  assert.deepEqual(namedProjects(rows,'demo-other'),[]);
});
test('the metrics URL alone does not verify a service', async () => {
  const {page} = fixture();
  page.getByRole = () => ({first:()=>({isVisible:async()=>false})});
  page.locator = () => ({first:()=>({waitFor:async()=>{throw Error()}})});
  await assert.rejects(submit(page,{...request,command:'apiEnable'}),{code:4});
});

test('no account after redirect stops setup', async () => {
  const {page,events}=fixture();
  page.url=()=> 'https://console.cloud.google.com/auth/clients/create?project=demo-project';
  await assert.rejects(submit(page,{...request,command:'clientCreate'}),{code:4});
  assert.deepEqual(events,[]);
});
test('a header or a failed list never permits creation',async()=>{
  for (const rows of [[['Name','ID']], [['Name','ID'],['Error']]]) {
    const {page,events}=fixture(rows);
    await assert.rejects(submit(page,{...request,project:null,command:'projectCreate'}),{code:4});
    assert.deepEqual(events,[]);
  }
});
test('only the pending project ID can reconcile, without clicking',async()=>{
  const {page,events}=fixture([['Name','ID'],['Demo','demo-project']]);
  const pending={...request,project:null,command:'projectCreate',dry:false};
  await assert.rejects(submit(page,{...pending,proposed:'other-project'}),{code:5});
  assert.equal((await submit(page,{...pending,proposed:'demo-project'})).reconciled,true);
  assert.deepEqual(events,[]);
});

test('single-cell empty result allows the first project preview',async()=>{
  const {page}=fixture([['Name','ID'],['No projects found']]);
  const result=await submit(page,{...request,project:null,command:'projectCreate'});
  assert.equal(result.project,'demo-project');
});
test('a reserved project can be found on a new second page',async()=>{
  const rows=[['Name','ID'],['Other','demo-other']];
  const {page}=fixture(rows);
  const role=page.getByRole;
  let more=true;
  page.getByRole=(type,opts)=>String(opts?.name).includes('next page') ? {
    count:async()=>1, first:()=>({isEnabled:async()=>more,click:async()=>{
      more=false;
      rows[1]=['Demo','demo-project'];
    }})
  } : role(type,opts);
  const options={...request,project:null,command:'projectCreate'};
  await assert.rejects(submit(page,options),{code:4});
  const found=await submit(page,{...options,proposed:'demo-project'});
  assert.equal(found.reconciled,true);
  assert.equal(more,false);
});
