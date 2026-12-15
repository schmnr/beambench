const fs=require('fs'),assert=require('node:assert/strict'),{JSDOM}=require('jsdom');
const html=fs.readFileSync('dist/BeamBench-Offline-Lab.html','utf8');
const page=new JSDOM(html,{runScripts:'dangerously'});const {document}=page.window;
page.window.TextDecoder=TextDecoder;
const el=id=>document.getElementById(id);
const bundle=JSON.parse(fs.readFileSync(process.argv[2]));
async function load(id,b){
 const text=JSON.stringify(b);await el(id).onchange({target:{files:[{size:text.length,text:async()=>text}]}});
}
(async()=>{
await load('baseline',bundle);
assert.equal(el('error').textContent,'');
assert.equal(el('distinct').textContent,'22');
assert.equal(el('scores').rows.length,3);
assert.equal(el('scores').rows[0].cells[3].textContent,'143');
assert.equal(el('scores').rows[0].cells[4].textContent,'144');
assert.match(el('drift').textContent,/offset 25 differs in 118\/118/);
el('examples').value=[...el('examples').options].find(o=>o.textContent.startsWith('Frame 34 ')).value;
el('examples').onchange();
const original=el('reply').textContent;
el('previous').value=[...el('previous').options].find(o=>o.textContent.startsWith('Frame 38 ')).value;
el('previous').onchange();
assert.notEqual(el('reply').textContent,original);
assert.match(el('reply').textContent,/Based on 1 sequence/);
if(process.argv[3]){
  await load('comparison',JSON.parse(fs.readFileSync(process.argv[3])));
  assert.equal(el('secondary').rows[0].cells[4].textContent,'143');
  assert.equal(el('secondary').rows[0].cells[6].textContent,'1');
}
el('requestHex').value='000000';el('requestHex').oninput();
assert.match(el('reply').textContent,/Unknown request/);
await load('comparison',bundle);assert.match(el('secondary').textContent,/Duplicate/);
await load('comparison',{...bundle,model:'another'});assert.match(el('error').textContent,/do not match/);
await load('comparison',{...bundle,recordings:[{action:'connect',frames:[{us:0,direction:'out',hex:'01'},{us:200,direction:'in',hex:'02'}]}],sessions:[]});
assert.equal(el('secondary').rows[0].cells[2].textContent,'0');
if(process.argv[4]){
 const jobs=JSON.parse(fs.readFileSync(process.argv[4]));
 await load('baseline',jobs);
 assert.equal(el('error').textContent,'');
 assert.equal(el('stateView').querySelectorAll('circle').length,84);
 assert.equal(el('stateView').querySelectorAll('polyline').length,2);
 assert.match(el('stateView').textContent,/11 transitions/);
 el('recording').value='1';el('recording').onchange();
 assert.match(el('stateView').textContent,/also occurs in recording 1/);
 el('recording').value='5';el('recording').onchange();
 assert.match(el('stateView').textContent,/24576 candidate records/);
 assert.match(el('stateView').textContent,/2-byte number at offset 20/);
 el('recording').value='6';el('recording').onchange();
 assert.match(el('stateView').textContent,/4-byte number at offset 22/);
 await load('baseline',{...jobs,sessions:jobs.sessions.slice(0,1).map(s=>({...s,frames:s.frames.filter(f=>f.direction==='out')}))});
 assert.equal(el('error').textContent,'');
 assert.equal(el('pairWarning').hidden,false);
 assert.equal(el('stateView').querySelectorAll('circle').length,84);
}
if(process.argv[6]){
 page.window.HTMLCanvasElement.prototype.getContext=()=>null;
 await load('baseline',JSON.parse(fs.readFileSync(process.argv[5])));
 const plan=JSON.parse(fs.readFileSync(process.argv[6]));
 await load('plan',plan);
 assert.match(el('planResults').textContent,/66\/66 planned/);
 assert.match(el('planResults').textContent,/34\/34 planned/);
 assert.equal(el('planResults').querySelectorAll('input').length,2);
 plan.comparisons[0].reference=1;
 await load('plan',plan);
 assert.match(el('planResults').textContent,/separate recordings/);
 await load('baseline',bundle);
 assert.equal(el('planResults').textContent,'');
}
const exportFile=Buffer.from('<job><frequency unit="kHz">40</frequency><maxPower Value="30"/></job>');
await el('exportsInput').onchange({target:{files:[{size:exportFile.length,arrayBuffer:async()=>Uint8Array.from(exportFile).buffer}]}});
assert.match(el('emission').textContent,/frequency 40 kHz/);
assert.match(el('emission').textContent,/maxpower · 30/);
assert.doesNotMatch(el('emission').textContent,/linear level/);
assert.equal(el('cards').children.length,9);
assert.match(el('cards').textContent,/18 models/);
assert.equal(typeof el('spec').onclick,'function');
assert(el('nextPlan').children.length>0);
assert.equal(typeof el('driver').onclick,'function');

const zlib=require('node:zlib');
const lab=require('./dist/simulator.cjs');
for(const kind of [zlib.deflateSync,zlib.gzipSync]){
  for(const str of ['power_percent=30','a'.repeat(280000)]){
    const sample=lab.read({schema:'beam-bench-transfers-v1',model:'fixture',transport:'file',
      recordings:[{action:'test',frames:[{direction:'out',us:0,hex:kind(str).toString('hex')}]}]});
    const spec=await lab.specification(sample);
    assert.match(spec,str.length>100?/limit exceeded/:/power 30 %/);
  }
}
console.log('Offline page checked with real data, mutated request, duplicate, wrong model and independent synthetic comparison');
})().catch(e=>{console.error(e);process.exitCode=1});