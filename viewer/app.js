'use strict';
(() => {
const $=id=>document.getElementById(id);
const main=document.querySelector('main');
const palette=['#49ccff','#ffad3b','#97e77d','#ef94fe','#68e3c7','#c2adff','#f28584'];
const clamp=(v,lo,hi)=>Math.max(lo,Math.min(hi,v));
const seconds=us=>(us/1e6).toFixed(3)+' s';
const fmt=v=>v==null?'—':String(Number(v.toPrecision(7)));
let channels=[], log=null, fileName='', focus=null, judge=false, request=0;
let start=0,stop=1,from=0,span=1,cursor=0,left=60,frame=0;
const total=()=>stop-start;
const selected=()=>channels.filter(c=>c.check.checked);
const shown=()=>focus?[focus]:selected();
const redraw=()=>{if(!frame)frame=requestAnimationFrame(draw)};

function lower(a,time) {
  let i=0,j=a.length;
  while(i<j){const m=(i+j)>>>1;if(a[m].us<time)i=m+1;else j=m}
  return i;
}
function bounds(c,whole=false){
  return whole?[0,c.samples.length]:[lower(c.samples,from),lower(c.samples,from+span)];
}
function candidates(a){
  const marks=new Uint8Array(a.length);
  let ref,prev;
  a.forEach(({value:v,status,seq},i)=>{
    if(i&&((seq-a[i-1].seq)>>>0)!==1)ref=undefined;
    if(v==null||status!==0||v<50||v>=20000){
      marks[i]=v==null?0:1;ref=prev=undefined;
    }else{
      const jump=ref!==undefined&&Math.abs(v-ref)>500;
      if(jump)marks[i]=2;
      if(!jump||Math.abs(v-prev)<100)ref=v;
      prev=v;
    }
  });
  return marks;
}
function add(c,index){
  const a=c.samples;
  c.color=palette[index%palette.length];
  c.step=a.length>1?(a[a.length-1].us-a[0].us)/(a.length-1):1;
  if(c.id==='tsd20')c.marks=candidates(a);
  const label=document.createElement('label');
  label.className='channel';
  label.innerHTML='<input type="checkbox"><span></span><output></output>';
  label.title=c.name+' ('+c.unit+')';
  label.style.setProperty('--ink',c.color);
  label.querySelector('span').textContent=c.name;
  c.check=label.querySelector('input');
  c.reading=label.querySelector('output');
  c.check.checked=liveSession ? !liveSolo || index===0 : index<3||!!c.marks;
  c.check.onchange=()=>{if(!selected().length)c.check.checked=true;layout()};
  $('channels').append(label);
  c.row=$('tile').content.firstElementChild.cloneNode(true);
  c.row.style.setProperty('--ink',c.color);
  c.row.querySelector('b').textContent=label.title;
  c.output=c.row.querySelector('output');
  c.mode=c.row.querySelector('select');
  if(c.marks)c.mode.value=log.isDemo?'auto':'full';
  c.limits=c.row.querySelector('.bounds');
  c.inputs=[...c.limits.querySelectorAll('input')];
  c.mode.onchange=()=>{
    c.limits.hidden=c.mode.value!=='fixed';
    if(!c.limits.hidden&&!c.inputs[0].value){
      c.inputs[0].value=fmt(c.lo??0);c.inputs[1].value=fmt(c.hi??1);
    }
    redraw();
  };
  for(const input of c.inputs)input.oninput=redraw;
  c.max=c.row.querySelector('button');
  c.max.onclick=()=>{focus=focus?null:c;layout()};
  c.canvas=c.row.querySelector('.plot canvas');
  c.extra=c.row.querySelector('.candidates');
  c.line=c.row.querySelector('i');
  interact(c.canvas);
  $('rows').append(c.row);
}
function show(data,name){
  const list=data.channels.filter(c=>c.samples.length);
  if(!list.length)throw Error('表示できる信号がない。');
  log=data;channels=list;fileName=name;
  focus=null;judge=false;
  $('judge').setAttribute('aria-pressed','false');
  $('channels').replaceChildren();$('rows').replaceChildren();
  channels.forEach(add);
  start=Math.min(...channels.map(c=>c.samples[0].us));
  stop=Math.max(...channels.map(c=>c.samples[c.samples.length-1].us+Math.max(1,Math.round(c.step))));
  $('welcome').hidden=true;main.hidden=false;
  $('source').textContent=(data.isDemo?'【模擬データ】 ':'')+name;
  $('source').title=name;
  $('source').classList.toggle('mock',!!data.isDemo);
  $('distance').hidden=!channels.some(c=>c.marks);
  $('info').textContent=channels.length+' 信号　'+channels.reduce((n,c)=>n+c.samples.length,0).toLocaleString()+' 点';
  warning((data.warnings||[]).join('　'));
  cursor=start;
  windowAt(start,total());
  layout();
}
function warning(msg){$('error').textContent=msg;$('error').hidden=!msg}
async function load(file){
  if(liveSession)stopLive();
  const token=++request;
  try{
    const bytes=file?await file.arrayBuffer():null;
    if(token!==request)return;
    const data=file?SensorLog.parse(bytes,file.name):SensorLog.demo();
    if(!file)data.isDemo=true;
    captureId=null;
    $('saveLive').hidden=true;
    $('export').hidden=false;
    $('range').value='complete';
    show(data,file?file.name:'デモ');
  }catch(e){if(token===request)warning('読込失敗　'+e.message)}
}
$('open').onclick=$('pick').onclick=()=>$('file').click();
$('file').onchange=e=>{if(e.target.files.length)load(e.target.files[0]);e.target.value=''};
$('demo').onclick=$('try').onclick=()=>load();
window.ondragover=e=>{e.preventDefault();document.body.classList.add('drag')};
window.ondragleave=e=>{if(!e.relatedTarget)document.body.classList.remove('drag')};
window.ondrop=e=>{
  e.preventDefault();document.body.classList.remove('drag');
  if(e.dataTransfer.files.length)load(e.dataTransfer.files[0]);
};
function layout(){
  main.classList.toggle('max',!!focus);
  const list=shown(),area=$('rows'),n=list.length;
  const cols=n<3?1:Math.min(n,Math.max(1,Math.min(Math.ceil(Math.sqrt(n)),Math.floor(area.clientWidth/(n>9?225:290)))));
  area.style.setProperty('--cols',cols);
  for(const c of channels){
    c.row.hidden=!list.includes(c);
    c.row.style.gridColumn=n===3&&cols===2&&c===list[0]?'1 / -1':'';
    c.extra.hidden=!judge||!c.marks;
    const small=!focus&&(area.clientWidth/cols<380||area.clientHeight/Math.ceil(n/cols)<119);
    c.row.classList.toggle('small',small);
    c.max.textContent=focus?'戻す':small?'⤢':'最大化';
    c.max.title=focus?'分割表示に戻す':'最大化';
  }
  redraw();
}
$('all').onclick=()=>{liveSolo=false;for(const c of channels)c.check.checked=true;layout()};
$('solo').onclick=()=>{liveSolo=true;channels.forEach((c,i)=>c.check.checked=!i);layout()};
$('judge').onclick=()=>{judge=!judge;$('judge').setAttribute('aria-pressed',judge);layout()};
new ResizeObserver(layout).observe($('rows'));
function windowAt(pos,width){
  span=clamp(width,Math.min(total(),10000),total());
  from=clamp(pos,start,stop-span);
  cursor=clamp(cursor,from,from+span-1);
  $('pan').disabled=total()===span;
  $('pan').value=(from-start)/Math.max(1,total()-span)*10000;
  $('interval').textContent=seconds(from)+' 〜 '+seconds(from+span);
  $('back').disabled=from<=start;
  $('next').disabled=from+span>=stop;
  for(const b of document.querySelectorAll('[data-width]'))b.setAttribute('aria-pressed',span===(Number(b.dataset.width)*1e6||total()));
  redraw();
}
function zoom(width,anchor=cursor){
  if(liveSession&&!hold){
    liveWidth=clamp(width,10000,30000000);
    dirty=true;updateLive();return;
  }
  const w=clamp(width,Math.min(total(),10000),total());
  windowAt(anchor-(anchor-from)*w/span,w);
}
$('pan').oninput=e=>{pauseLive();windowAt(start+(total()-span)*e.target.value/10000,span)};
$('back').onclick=()=>{pauseLive();windowAt(from-span,span)};
$('next').onclick=()=>{pauseLive();windowAt(from+span,span)};
$('zoomIn').onclick=()=>zoom(span/2);
$('zoomOut').onclick=()=>zoom(span*2);
for(const b of document.querySelectorAll('[data-width]'))b.onclick=()=>zoom(Number(b.dataset.width)*1e6||(liveSession&&!hold?30000000:total()));
function interact(canvas){
  let drag;
  const fraction=e=>clamp((e.clientX-canvas.getBoundingClientRect().left-left)/(canvas.clientWidth-left-10),0,1);
  canvas.onpointerdown=e=>{
    pauseLive();
    canvas.setPointerCapture(e.pointerId);
    drag={x:e.clientX,from};cursor=from+fraction(e)*(span-1);readings();
  };
  canvas.onpointermove=e=>{
    if(drag)windowAt(drag.from+(drag.x-e.clientX)*span/(canvas.clientWidth-left-10),span);
  };
  canvas.onlostpointercapture=()=>{drag=null};
  canvas.onwheel=e=>{
    e.preventDefault();
    zoom(span*(e.deltaY>0?1.4:1/1.4),from+fraction(e)*span);
  };
}
function readings(){
  $('cursor').textContent='カーソル '+(cursor/1e6).toFixed(6)+' s';
  const utcUs=log.utcOffsetUs==null?null:log.utcOffsetUs+Math.round(cursor);
  $('utc').textContent=utcUs==null?'':new Date(Math.floor(utcUs/1000)).toISOString()
    .replace('Z',String(((utcUs%1000)+1000)%1000).padStart(3,'0')+'Z');
  for(const c of channels){
    const a=c.samples,i=lower(a,cursor);
    if(!a.length){c.output.textContent='—';c.reading.textContent='— '+c.unit;continue}
    const s=i===0?a[0]:i===a.length||cursor-a[i-1].us<a[i].us-cursor?a[i-1]:a[i];
    const value=s.us>=from&&s.us<from+span&&Math.abs(s.us-cursor)<=c.step*1.5?fmt(s.value):'—';
    c.output.textContent=value;
    c.reading.textContent=value+' '+c.unit;
    c.line.hidden=false;
    c.line.style.left=left+(cursor-from)/span*(c.canvas.clientWidth-left-10)+'px';
  }
}

function stats(c,i,j){
  let count=0,below=0,valid=0;
  for(;i<j;i++){
    const s=c.samples[i];
    if(s.value==null)continue;
    count++;
    if(s.value!==20000)below++;
    if(!c.marks[i]||c.marks[i]===2)valid++;
  }
  $('rate').textContent=(count*1e6/span).toFixed(1)+' Hz';
  $('below').textContent=(below*1e6/span).toFixed(1)+' Hz';
  $('valid').textContent=count?(100*valid/count).toFixed(1)+'%':'—';
}
function axes(c,i,j){
  const [min,max]=c.inputs;
  if(c.mode.value==='fixed'){
    const ok=Number.isFinite(min.valueAsNumber)&&Number.isFinite(max.valueAsNumber)&&min.valueAsNumber<max.valueAsNumber;
    min.setCustomValidity(ok?'':'下限と上限を確認');
    if(ok){c.lo=min.valueAsNumber;c.hi=max.valueAsNumber}
    if(Number.isFinite(c.lo))return;
  }
  const auto=c.mode.value==='auto',values=[];
  let lo=Infinity,hi=-Infinity;
  for(;i<j;i++){
    const v=c.samples[i].value;
    if(v==null)continue;
    lo=Math.min(lo,v);hi=Math.max(hi,v);
    if(auto&&c.marks?.[i]!==1)values.push(v);
  }
  if(values.length){
    values.sort((a,b)=>a-b);
    const trim=Math.floor(values.length*.02);
    lo=values[trim];hi=values[values.length-1-trim];
  }
  if(!isFinite(lo)){lo=0;hi=1}
  const pad=(hi-lo)*.07||Math.abs(hi)*.01||1;
  c.lo=lo-pad;c.hi=hi+pad;
}
function plot(c,canvas,begin,end,extra){
  const w=canvas.clientWidth,h=canvas.clientHeight,dpr=Math.min(devicePixelRatio||1,2);
  const width=w-left-10,top=extra?6:10,height=h-top-(extra?6:24);
  canvas.width=Math.round(w*dpr);canvas.height=Math.round(h*dpr);
  if(width<5||height<2)return;
  const g=canvas.getContext('2d');
  g.scale(dpr,dpr);
  g.textAlign='right';g.font=Math.min(15,Math.max(10,left/6))+'px monospace';
  let lo=c.lo,hi=c.hi;
  if(extra){
    lo=0;hi=50000;
    for(let i=begin;i<end;i++)if(c.marks[i]){
      const v=c.samples[i].value;
      lo=Math.min(lo,v);hi=Math.max(hi,v);
    }
  }
  const y=v=>top+height*clamp((hi-v)/(hi-lo),0,1);
  const ticks=Math.max(1,Math.min(6,Math.floor(width/105)));
  for(let i=0;i<=ticks;i++){
    const x=left+width*i/ticks;
    g.fillStyle='#2e2e2e';g.fillRect(x,top,1,height);
    if(!extra){
      g.fillStyle='#ccc';
      g.fillText(seconds(from+span*i/ticks),x+8,h-5,Math.min(left+6,width/ticks-4));
    }
  }
  if(!extra){
    const n=Math.max(1,Math.min(4,Math.floor(height/44)));
    for(let i=0;i<=n;i++){
      const v=lo+(hi-lo)*i/n;
      g.fillStyle='#292929';g.fillRect(left,y(v),width,1);
      g.fillStyle='#ccc';g.fillText(fmt(v),left-6,y(v)+4,left-8);
    }
  }
  const radius=Number($('dot').value)/2;
  for(let i=begin;i<end;i++){
    const s=c.samples[i],mark=c.marks?.[i];
    if(extra&&!mark)continue;
    const x=left+width*(s.us-from)/span;
    if(s.value==null){
      g.fillStyle='#611921';g.fillRect(x,top,Math.max(1,Math.min(left+width-x,c.step*width/span)),height);
    }else{
      g.fillStyle=extra?'#ffba43':mark===1?'#aaa':c.color;
      g.beginPath();g.arc(x,y(s.value),radius,0,2*Math.PI);g.fill();
    }
  }
}
function draw(){
  frame=0;
  if(!log)return;
  left=Math.min(92,Math.round(parseFloat(getComputedStyle(document.documentElement).fontSize)*4.5));
  for(const c of channels){
    if(!c.marks&&c.row.hidden)continue;
    const [i,j]=bounds(c);
    if(c.marks)stats(c,i,j);
    if(c.row.hidden)continue;
    axes(c,i,j);
    plot(c,c.canvas,i,j,false);
    if(!c.extra.hidden)plot(c,c.extra.querySelector('canvas'),i,j,true);
  }
  readings();
}
function csv(v){
  let s=String(v??'');
  if(typeof v==='string'&&/^\s*[=+\-@]/.test(s))s="'"+s;
  return /[",\r\n]/.test(s)?'"'+s.replaceAll('"','""')+'"':s;
}
$('save').onclick=()=>{
  const chunks=['\ufefftime_us,seq,channel,value,unit,status,raw,name,source,utc_us,pc_received_at,pc_received_unix_us,time_source,packet_seq,sd_recording\r\n'];
  let text='';
  const whole=$('range').value!=='window';
  if($('range').value==='complete')for(const s of log.sync){
    if(!s.inferred)text+=[s.us,s.seq,'sync',s.utcUs,'µs',0,s.utcUs??0,'SYNC',s.source??(log.isDemo?'MOCK':'実測'),s.utcUs,
      s.received,s.unix,s.clock??1,s.packet,s.sd].map(csv).join(',')+'\r\n';
  }
  for(const c of $('range').value==='complete'?channels:selected()){
    const [begin,end]=bounds(c,whole);
    for(let i=begin;i<end;i++){
      const s=c.samples[i];
      text+=[s.us,s.seq,c.id,s.value,c.unit,s.status,s.raw,c.name,s.source??(log.isDemo?'MOCK':'実測'),
        log.utcOffsetUs==null?'':log.utcOffsetUs+s.us,s.received,s.unix,s.clock,s.packet,s.sd].map(csv).join(',')+'\r\n';
      if(text.length>262144){chunks.push(text);text=''}
    }
  }
  chunks.push(text);
  const a=document.createElement('a');
  a.href=URL.createObjectURL(new Blob(chunks,{type:'text/csv;charset=utf-8'}));
  a.download=(log.isDemo?'MOCK-':'')+fileName.replace(/\.[^.]+$/,'')+(whole?'-all':'-view')+'.csv';
  a.click();setTimeout(()=>URL.revokeObjectURL(a.href),30000);
};
$('full').onclick=async()=>{
  try{
    if(document.fullscreenElement)await document.exitFullscreen();
    else await document.documentElement.requestFullscreen();
  }catch{warning('全画面を開始できない。ブラウザの全画面機能を利用する。')}
};
document.onfullscreenchange=()=>{$('full').textContent=document.fullscreenElement?'全画面解除':'全画面'};
document.onkeydown=e=>{
  if(e.key==='Escape'&&focus&&!document.querySelector('dialog[open]')){focus=null;layout()}
};
$('help').onclick=()=>$('guide').showModal();
$('settings').onclick=()=>$('preferences').showModal();
let socket=null, linkTimer=0, paintTimer=0, liveSession=null, rendered=null, hold=false, captureId=null;
$('saveLive').onclick=()=>{
  if(!captureId)return;
  const a=document.createElement('a');
  a.href='/capture/'+captureId+'.csv';
  a.download='';
  a.click();
};
let liveWidth=2000000, dirty=false, liveSolo=false;
function link(text,waiting=false){
  $('link').hidden=false;
  $('link').classList.toggle('wait',waiting);
  $('link').textContent=text;
}
function pauseLive(value=true){
  if(!liveSession || hold===value)return;
  hold=value;
  $('hold').textContent=hold?'最新に戻る':'一時停止';
  $('hold').setAttribute('aria-pressed',hold);
  // The USB receiver continues to fill the rolling window while inspecting a snapshot.
  if(hold)for(const c of channels)c.samples=c.samples.slice();
  else {dirty=true;updateLive()}
}
function stopLive(){
  clearTimeout(linkTimer);clearInterval(paintTimer);
  const old=socket;socket=null;old?.close();
  liveSession=rendered=null;
  hold=false;
  $('live').textContent='USB ライブ';
  $('live').setAttribute('aria-pressed','false');
  $('hold').hidden=$('link').hidden=true;
  if(location.hash==='#live')window.history.replaceState(null,'',location.pathname+location.search);
}
function connectLive(){
  const ws=socket=new WebSocket('ws://'+location.host+'/usb?session='+captureId);
  ws.binaryType='arraybuffer';
  ws.onmessage=e=>{
    if(socket!==ws)return;
    if(typeof e.data==='string'){
      if(e.data==='capture-error'){
        $('saveLive').disabled=true;
        warning('PCの一時保存に失敗。空き容量を確認する。全件のCSVは保存できない。');
        return;
      }
      if(dirty)updateLive();
      link(e.data,true);
      return;
    }
    try {
      liveSession.feed(new Uint8Array(e.data));
      dirty=true;
    } catch(err){link(err.message,true)}
  };
  ws.onclose=()=>{
    if(socket!==ws)return;
    link('USB サーバーに再接続中',true);
    linkTimer=setTimeout(connectLive,1200);
  };
}
function startLive(){
  if(!['localhost','127.0.0.1'].includes(location.hostname)||location.port==='8767'){
    window.open('http://127.0.0.1:8768/#live','_blank','noopener');
    return;
  }
  ++request;
  captureId=crypto.randomUUID();
  $('export').hidden=true;
  $('saveLive').hidden=true;
  $('saveLive').disabled=false;
  liveSession=new S27Live.Session();
  rendered=null;hold=false;dirty=false;liveSolo=false;liveWidth=2000000;
  $('live').textContent='USB 切断';
  $('live').setAttribute('aria-pressed','true');
  $('hold').textContent='一時停止';
  $('hold').setAttribute('aria-pressed','false');
  $('hold').hidden=true;
  $('welcome').hidden=false;main.hidden=true;
  $('source').textContent='';
  warning('');
  link('USB 接続中',true);
  connectLive();
  paintTimer=setInterval(updateLive,33);
}
function updateLive(){
  if(!liveSession || !dirty || !liveSession.channels.size)return;
  const h=liveSession;
  dirty=false;
  link((h.isDemo?'模擬':'実測')+'・USB ／ SD '+(h.sd?'記録中':'なし')+
    ' ／ USB 欠落 '+h.missing+(h.clockWarning?' ／ 同期ずれ':''),h.missing>0||h.clockWarning);
  if(hold)return;
  const list=[...h.channels.values()];
  if(rendered!==h.channels){
    rendered=h.channels;
    show({channels:list.map(c=>({...c})),isDemo:h.isDemo,utcOffsetUs:h.utcOffsetUs},'USB');
    $('hold').hidden=false;
    $('saveLive').hidden=false;
  }
  log.utcOffsetUs=h.utcOffsetUs;
  let changed=false,points=0;
  for(let i=0;i<list.length;i++){
    const src=list[i];
    if(i>=channels.length){
      channels.push({...src});
      add(channels[i],i);
      changed=true;
    }
    const c=channels[i],a=c.samples=src.samples;
    points+=a.length;
    if(a.length>1)c.step=Math.max(1,(a.at(-1).us-a[0].us)/(a.length-1));
    if(c.marks)c.marks=candidates(a);
  }
  if(changed){
    $('distance').hidden=!channels.some(c=>c.marks);
    layout();
  }
  start=Math.max(h.first,h.latest-30000000);
  stop=h.latest+1;
  cursor=h.latest;
  const width=Math.min(liveWidth,total());
  windowAt(stop-width,width);
  $('info').textContent=channels.length+' 信号　'+points.toLocaleString()+' 点 ／ 直近30秒';
}
$('live').onclick=()=>liveSession?stopLive():startLive();
$('hold').onclick=()=>pauseLive(!hold);
function scale(){
  document.documentElement.style.fontSize=$('size').value+'%';
  $('sizeText').textContent=$('size').value+'%';
  $('dotText').textContent=$('dot').value+' px';
  layout();
}
$('size').oninput=$('dot').oninput=scale;
$('reset').onclick=()=>{$('size').value=100;$('dot').value=2;scale()};
scale();
if(location.hash==='#live')startLive();
})();
