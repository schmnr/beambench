import {specification,read,compare,checkPlans,emissionLines,discoveryLines,driverSource} from './labmain';
const el=(id:string)=>document.getElementById(id)!;
const say=(id:string,t:any)=>el(id).textContent=String(t);
let baseline:any,live:any,other:any;
const clear=(id:string)=>el(id).replaceChildren();
function row(id,arr){
  const tr=document.createElement('tr');
  arr.forEach(t=>{const td=document.createElement('td');td.textContent=String(t);tr.append(td)});
  el(id).append(tr);
}
function download(name,value,source=false){
  const a=document.createElement('a');
  a.href=URL.createObjectURL(new Blob([source?value:JSON.stringify(value,null,2)],{type:source?'text/plain':'application/json'}));
  a.download=name;a.click();setTimeout(()=>URL.revokeObjectURL(a.href),5000);
}
function score(id,tests,records){
  clear(id);
  const target=id==='scores'?'drift':'crossDrift';
  clear(target);
  for(const t of tests){
    if(t.duplicate)continue;
    const p=document.createElement('p');
    p.textContent=records[t.capture].action+' · '+t.recovered+' corrected, '+t.introduced+' introduced, '+t.singletons+' overrides based on a single training example.';
    el(target).append(p);
    for(const d of t.differences){
      const item=document.createElement('p');
      item.textContent='Training request '+d.request+' · reply offset '+d.offset+' differs in '+d.count+'/'+d.observations+
        ' exchanges · mask 0x'+d.mask.toString(16).padStart(2,'0')+' · first and last request frames '+d.first+' and '+d.last;
      el(target).append(item);
    }
    if(t.differencesLimited)el(target).append('Only the first 64 changed fields are shown.');
  }
  for(const r of tests)row(id,[records[r.capture].action,...(r.duplicate?['Duplicate','—','—','—','—','—']:
    [r.pairs,r.recognized,r.exact,r.contextExact,r.uncertain,r.unpaired])]);
}
function addParagraph(parent,text){
  const p=document.createElement('p');p.textContent=text;parent.append(p);
}
function plot(parent,layout,frames){
  if(!layout.possibleAxes || layout.limited || layout.total>10000)return;
  const [x,y]=layout.possibleAxes;
  const points=[];
  for(const b of layout.packets){
    const hex=frames[b.frame].hex;
    for(let i=0;i<b.count;i++){
      const start=layout.start+i*layout.width;
      const val=j=>parseInt(hex.slice(2*(start+j),2*(start+j+2)),16);
      points.push([val(x),val(y)]);
    }
  }
  const ns='http://www.w3.org/2000/svg';
  const svg=document.createElementNS(ns,'svg');
  svg.setAttribute('viewBox','0 0 720 360');svg.setAttribute('role','img');
  svg.setAttribute('aria-label','Raw field pairs in record order');
  const [a,b]=layout.fields;
  const scale=Math.min(640/(a.max-a.min),300/(b.max-b.min));
  const px=v=>360+scale*(v-(a.min+a.max)/2);
  const py=v=>180-scale*(v-(b.min+b.max)/2);
  const shape=(name,attrs)=>{
    const el=document.createElementNS(ns,name);
    for(const [k,v] of Object.entries(attrs))el.setAttribute(k,String(v));
    svg.append(el);
  };
  shape('rect',{width:720,height:360,fill:'#eff5f2',rx:10});
  for(const [idx,color] of ['#006657','#b5441a'].entries()){
    const pts=points.slice(idx*points.length/2,(idx+1)*points.length/2);
    shape('polyline',{points:pts.map(([x,y])=>px(x)+','+py(y)).join(' '),stroke:color,'stroke-width':1.6,fill:'none'});
    for(const [xi,yi] of pts)shape('circle',{cx:px(xi),cy:py(yi),r:2.4,fill:color});
  }
  parent.append(svg);
  addParagraph(parent,'Raw unsigned big-endian fields at offsets '+x+' and '+y+'. Green shows the first half, orange the second. Lines join samples in order. Units, orientation, output state and calibration are unknown.');
}
function showRecording(){
  const index=Number(el('recording').value);
  const container=el('stateView');clear('stateView');
  const analysis=live.study.stateStudy[index],frames=live.captures[index].frames;
  if(analysis.duplicateOf>=0){addParagraph(container,'Duplicate of recording '+(analysis.duplicateOf+1)+'.');return;}
  for(const g of analysis.streams){
    addParagraph(container,g.total+' possible self-sized records across '+g.packets+' packets. '+g.rejected+' other outbound packets on this route excluded. Prefix / bytes × count · '+g.types.map(([k,n])=>k+' × '+n).join(', '));
  }
  if(!analysis.streams.length&&!analysis.layouts.length)addParagraph(container,'No repeated record layout detected.');
  for(const layout of analysis.layouts){
    const {width,total,packetCount,start,tail,distinct,sameAs}=layout;
    addParagraph(container,total+' candidate records × '+width+' bytes · '+distinct+' distinct · '+packetCount+' outbound packets. Leading '+start+' bytes, trailing '+tail+' bytes.'+
      (sameAs===undefined?'':' The complete packet sequence also occurs in recording '+(sameAs+1)+'.'));
    plot(container,layout,frames);
  }
  if(!analysis.series.length)addParagraph(container,'No compatible request occurred at least three times.');
  for(const s of analysis.series){
    const h=document.createElement('h3');h.textContent='Request frame '+s.request+' · '+s.samples+' replies of '+s.size+' bytes';container.append(h);
    if(!s.fields.length){addParagraph(container,'No changes within this recording.');continue;}
    for(const c of s.counters)addParagraph(container,'Possible '+c.width+'-byte number at offset '+c.start+' · '+c.min+' to '+c.max+' · '+c.carries+' byte boundaries · '+c.returns+' large returns to the initial value.');
    addParagraph(container,'Varying offsets · '+s.fields.map(f=>f.offset+' ('+f.flips+' changes)').join(', '));
    if(!s.discrete.length)continue;
    addParagraph(container,s.transitions+' transitions · displayed values use offsets '+s.discrete.join(', ')+(s.limited?' · partial list':''));
    const box=document.createElement('div');box.className='scroll';
    const table=document.createElement('table');
    for(const cells of [['Request frames','Start ms','Values','Samples','Prior block'],...s.runs.map(r=>[
      r.first+'–'+r.last,(frames[r.first].us/1000).toFixed(2),r.values.join(' / '),r.samples,r.priorBlock??'—'])]){
      const tr=table.insertRow();
      for(const v of cells)tr.insertCell().textContent=String(v);
    }
    box.append(table);container.append(box);
  }
}
function setupStudy(){
  clear('recording');
  for(const [i,c] of live.captures.entries())el('recording').append(new Option((i+1)+' · '+c.action,String(i)));
  const first=live.study.stateStudy.findIndex(x=>x.layouts.length||x.streams.length);
  el('recording').value=String(Math.max(0,first));el('recording').onchange=showRecording;showRecording();
}
function show(){
  live=read(baseline);
  const d=live.study.discovery;
  clear('cards');clear('nextPlan');clear('structural');
  for(const item of d.cards){
    const box=document.createElement('div'),title=document.createElement('strong'),badge=document.createElement('span');
    title.textContent=item.name;badge.textContent=item.state;badge.className=item.state;
    box.append(title,badge);addParagraph(box,item.value);el('cards').append(box);
  }
  for(const step of d.next){
    const li=document.createElement('li');li.textContent=step.task;el('nextPlan').append(li);
  }
  for(const line of discoveryLines(d))addParagraph(el('structural'),line);
  el('driver').onclick=()=>download('offline-driver.cjs',driverSource(baseline),true);
  el('spec').onclick=async()=>download('driver-spec.md',await specification(live),true);
  el('planExport').onclick=()=>download('discovery.json',d);
  clear('emission');
  for(const line of emissionLines(live.study.emission))addParagraph(el('emission'),line);
  const {study,model,base,captures,request}=live;
  const spans=study.emission.jobs.filter(j=>j.span);
  if(spans.length){
    const button=document.createElement('button');
    button.textContent='Save possible uploads with private transfer data';
    button.onclick=()=>download('private-uploads.json',spans.map(j=>{
      const {start,end}=j.span;
      return {sample:j.index+1,recording:j.capture+1,span:j.span,settings:j.values,
        units:['%','kHz','µs'],frames:live.inputs[j.capture].frames.slice(start,end)};
    }));
    el('emission').append(button);
  }
  setupStudy();
  say('model',baseline.model+' · '+baseline.transport);
  say('pairs',model.pairs);say('distinct',model.fixtures.length);say('variable',model.fixtures.filter(x=>x.replies.length>1).length);
  say('name',captures[study.training]?.action??'no paired recording');
  el('exchanges').hidden=study.training<0;
  el('pairWarning').hidden=study.training>=0;
  el('comparison').disabled=study.training<0;
  say('issues',live.risks.length?'Transfer warnings · '+live.risks.join(', '):'No text patterns flagged in sampled bytes. Raw transfers may still contain private data.');
  say('follow',request.areas.join(' · ')||'No outstanding areas listed in this file.');
  el('request').disabled=!request.areas.length;
  clear('examples');clear('previous');el('previous').append(new Option('No previous request',''));
  for(const [i,f] of model.fixtures.entries()){
    const option=document.createElement('option');
    option.value=String(i);option.textContent='Frame '+f.request+' · '+base[f.request].hex.length/2+' bytes · '+f.replies.length+' reply variants';
    el('examples').append(option);el('previous').append(option.cloneNode(true));
  }
  el('examples').onchange=()=>{
    const f=model.fixtures[Number(el('examples').value)];
    el('requestHex').value=base[f.request].hex;predict();
  };
  function predict(){
    const f=model.fixtures[Number(el('examples').value)];
    const hex=el('requestHex').value.toLowerCase().replace(/\s/g,'');
    const prev=el('previous').value;
    const p=model.predict({...base[f.request],hex},prev===''?undefined:base[model.fixtures[Number(prev)].request]);
    say('reply',p?(p.contextCount?'Based on '+p.contextCount+' sequence examples':p.ambiguous?'Most frequent of '+p.item.replies.length+' variants':'Single observed reply')+' · '+p.reply.hex.length/2+' bytes\n'+p.reply.hex:'Unknown request on this route. No simulated response.');
    say('changing',p?.item.variableOffsets.length?'Variable byte offsets · '+p.item.variableOffsets.join(', '):'');
  }
  el('previous').onchange=predict;el('requestHex').oninput=predict;if(model.fixtures.length)el('examples').onchange();
  score('scores',study.tests??[],captures);
  say('inference',JSON.stringify(study.format??'Insufficient support for a common header.',null,2));
  say('findings',JSON.stringify((study.tests??[]).map(x=>({capture:x.capture,failures:x.failures})),null,2));
  el('content').hidden=false;
}
let loadId=0;
el('exportsInput').onchange=async event=>{
  const files=Array.from(event.target.files??[]) as File[];
  if(!files.length)return;
  const id=++loadId;
  el('content').hidden=true;el('baseline').value='';el('comparison').value='';other=undefined;
  planVersion++;measurements=undefined;clear('planResults');el('plan').value='';
  clear('secondary');clear('crossDrift');say('identity','');say('error','');
  try{
    if(files.length>8||files.some(f=>!f.size)||files.reduce((n,f)=>n+f.size,0)>2097152)throw Error('Choose 1 to 8 nonempty files up to 2 MiB total.');
    const recordings=await Promise.all(files.map(async (file,i)=>{
      const bytes=new Uint8Array(await file.arrayBuffer());
      if(bytes.length!==file.size)throw Error('File size changed.');
      const hex=Array.from(bytes,b=>b.toString(16).padStart(2,'0')).join('');
      return {action:'Export '+(i+1),source:'export',frames:[{us:0,direction:'out',hex}]};
    }));
    if(id!==loadId)return;
    baseline={schema:'beam-bench-transfers-v1',model:'Local exports',transport:'file',recordings};
    show();
  }catch(err){if(id===loadId)say('error',String(err.message).slice(0,120));}
};
for(const mode of ['baseline','comparison']){
  el(mode).onchange=async e=>{
    const file=e.target.files?.[0];if(!file)return;
    say('error','');clear('secondary');clear('crossDrift');say('identity','');other=undefined;
    const id=++loadId;
    if(mode==='baseline'){el('exportsInput').value='';planVersion++;measurements=undefined;clear('planResults');el('plan').value='';el('content').hidden=true;el('comparison').value='';}
    try{
      if(file.size>24*1024*1024)throw Error('Bundle exceeds 24 MiB');
      const b=JSON.parse(await file.text());if(id!==loadId)return;
      if(mode==='baseline'){baseline=b;show();}
      else {
        other=compare(baseline,b);
        score('secondary',other.tests,read(b).captures);
        say('identity','Firmware · '+(other.sameFirmware===null?'unknown':other.sameFirmware?'same reported version':'different reported version')+'. Confirm hardware revision independently.');
      }
    }catch(e){say('error','Could not analyze this bundle. '+(e instanceof SyntaxError?'Invalid JSON.':String(e.message).slice(0,120)));}
  };
}
el('request').onclick=()=>download('follow-up.json',live.request);
el('report').onclick=()=>download('regression.json',{study:live.study,comparison:other,measurements});

let measurements:any,planVersion=0;
el('plan').onchange=async e=>{
  const file=e.target.files?.[0];if(!file)return;
  const version=++planVersion;
  measurements=undefined;clear('planResults');
  try{
    if(file.size>2*1024*1024)throw Error('Plan exceeds 2 MiB');
    const data=await file.text();
    if(version!==planVersion)return;
    measurements=checkPlans(live.captures,JSON.parse(data));
    measurements.forEach(m=>drawComparison(el('planResults'),m));
  }catch(err){if(version===planVersion)say('planResults',err instanceof SyntaxError?'Invalid JSON':String(err.message).slice(0,120));}
};
function drawComparison(parent,m){
  const title=document.createElement('h3');title.textContent=m.label;parent.append(title);
  const fmt=p=>p.map(v=>v.toFixed(4)).join(' × ');
  addParagraph(parent,m.samples+' points · mean error '+m.meanError.toFixed(4)+' mm · maximum '+m.maxError.toFixed(5)+' mm');
  addParagraph(parent,'Plan span '+fmt(m.expectedSpan)+' mm'+' · decoded '+fmt(m.computedSpan)+' mm');
  addParagraph(parent,m.timing.map(t=>t.hits+'/'+t.segments+' planned durations match at byte offset '+t.offset).join(' · ')||'No strong timing match or insufficient speed data.');
  const c=document.createElement('canvas');c.width=900;c.height=420;c.style.cssText='width:100%;max-width:700px;display:block;border-radius:10px';
  const ctx=c.getContext('2d');
  const slider=document.createElement('input');slider.type='range';slider.min='0';slider.max=m.samples-1;slider.value=m.errors.indexOf(m.maxError);slider.style.width='95%';slider.setAttribute('aria-label',m.label+' point');
  const note=document.createElement('p');
  const all=m.expected.concat(m.computed),xs=all.map(p=>p[0]),ys=all.map(p=>p[1]);
  const dx=Math.max(...xs)-Math.min(...xs),dy=Math.max(...ys)-Math.min(...ys);
  const scale=Math.min(380/Math.max(dx,1e-9),360/Math.max(dy,1e-9));
  const X=x=>220+scale*(x-Math.min(...xs)-dx/2),Y=y=>215-scale*(y-Math.min(...ys)-dy/2);
  function paint(){
    const i=Number(slider.value);
    note.textContent='Point '+(i+1)+' of '+m.samples+' · planned ('+fmt(m.expected[i]).replace(' × ',', ')+') · decoded ('+fmt(m.computed[i]).replace(' × ',', ')+') · error '+m.errors[i].toFixed(5)+' mm';
    if(!ctx)return;
    ctx.fillStyle='#112438';ctx.fillRect(0,0,900,420);ctx.lineWidth=2;
    ctx.fillStyle='#dcebf0';ctx.font='18px sans-serif';ctx.fillText('Position · mm',22,26);ctx.fillText('Error by point · peak '+m.maxError.toFixed(5)+' mm',465,26);
    ctx.strokeStyle='#f4bd66';ctx.beginPath();
    m.expected.forEach(([x,y])=>ctx.lineTo(X(x),Y(y)));ctx.stroke();
    m.computed.forEach(([x,y],j)=>{
      ctx.fillStyle=j===i?'#fff':'#42d8bd';ctx.beginPath();ctx.arc(X(x),Y(y),j===i?7:3,0,Math.PI*2);ctx.fill();
      const w=405/m.samples,h=320*m.errors[j]/(m.maxError||1);
      ctx.fillRect(465+w*j,380-h,Math.max(1,w*.8),h+1);
    });
  }
  slider.oninput=paint;paint();parent.append(c);
  addParagraph(parent,'Gold line shows the plan. Teal dots show decoded positions. Move the slider to inspect a point in white.');
  parent.append(slider,note);
}
