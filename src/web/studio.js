"use strict";
const el = id => document.getElementById(id);
let key = location.hash.slice(1);
try {
  if (key) sessionStorage.setItem("studio-key", key);
  else key = sessionStorage.getItem("studio-key");
} catch {}
if (location.hash) history.replaceState(null, "", location.pathname);
let fileEpoch=0;
let rows = [], revision = -1, online = false, pending = false, gridEdited = false, repeatEdited = false, state;
async function api(path, method = "GET", settings) {
  const headers = {Authorization: "Bearer " + (key || "")};
  if (settings) headers["X-Sweep-Settings"] = JSON.stringify(settings).replace(/[^\x20-\x7e]/g,
    c=>"\\u"+c.charCodeAt(0).toString(16).padStart(4,"0"));
  const controller = new AbortController(), timer = setTimeout(() => controller.abort(), 5500);
  try {
    const response = await fetch("/api/" + path, {method, headers, signal:controller.signal, cache:"no-store"});
    const body = await response.json();
    if (!response.ok) throw Object.assign(Error(body.error || "Request failed"),{status:response.status});
    return body;
  } finally { clearTimeout(timer); }
}
function controls() {
  const idle = online && !pending && state && !state.busy && !state.running;
  el("fields").disabled = !idle;
  el("syncClock").disabled=!(idle && state.clock?.writable && state.clock.ready && !state.clock.syncing);
  el("pinTools").disabled=!online || pending;
  for(const id of ["pinMove","pinRemove","pinClear","pinToggle","pinType"])el(id).disabled=!el("pinId").value;
  el("run").disabled = !(idle && state.ready);
  el("stopBtn").disabled = !(online && !pending && state && state.running);
}
// The displayed range belongs to this browser. Repeated acquisitions reuse it.
const scale = {range:"20", low:1, high:20, log:false};
function validRange(low, high) {
  return Number.isFinite(low) && Number.isFinite(high) && low >= 1 && high > low && high <= 1e16;
}
try {
  const saved=JSON.parse(localStorage.getItem("studio-swr-scale"));
  if (saved && Array.from(el("range").options).some(o=>o.value===saved.range) &&
      validRange(saved.low,saved.high)) {
    Object.assign(scale,{range:saved.range,low:saved.low,high:saved.high,log:saved.log===true});
  }
} catch {}
function scaleControls() {
  el("swrScale").hidden=el("metric").value!=="1";
  el("customRange").hidden=scale.range!=="custom";
}
function saveScale() {
  yView=null;
  try {localStorage.setItem("studio-swr-scale",JSON.stringify(scale));} catch {}
  scaleControls();
  draw();
}
el("range").value=scale.range;
el("low").value=scale.low;
el("high").value=scale.high;
el("logScale").checked=scale.log;
scaleControls();
el("range").onchange=()=>{scale.range=el("range").value;saveScale();};
el("customRange").onsubmit=e=>{
  e.preventDefault();
  const low=el("low").valueAsNumber, high=el("high").valueAsNumber;
  if (!validRange(low,high)) {
    el("high").setCustomValidity("Choose a maximum greater than the minimum.");
    el("high").reportValidity();
    return;
  }
  Object.assign(scale,{low,high,log:el("logScale").checked});
  saveScale();
  if(drawer.open)drawer.close();
};
for (const id of ["low","high"]) el(id).oninput=()=>el("high").setCustomValidity("");
try {
  if(localStorage.getItem("studio-line-mode")==="sinc")el("lineMode").value="sinc";
} catch {}
el("lineMode").onchange=()=>{
  try {localStorage.setItem("studio-line-mode",el("lineMode").value);} catch {}
  draw();
};

// Lanczos-3 on an intact uniform frequency grid, split at missing readings.
function tracePath(rows, metric, sinc, width, vertex) {
  const n=rows.length;
  const spacing=n>1?(rows[n-1][0]-rows[0][0])/(n-1):0;
  const uniform=sinc && spacing>0 && rows.every((p,i)=>
    (!i || p[0]>rows[i-1][0]) && Math.abs(p[0]-rows[0][0]-i*spacing)<=1);
  const steps=uniform?Math.min(32,Math.max(2,Math.ceil(2*width/n))):1;
  const kernels=[];
  for(let k=1;k<steps;k++){
    const weights=Array.from({length:6},(_,j)=>{
      const x=Math.PI*(k/steps+2-j);
      return Math.sin(x)/x * (Math.sin(x/3)/(x/3));
    });
    const sum=weights.reduce((a,b)=>a+b,0);
    kernels.push(weights.map(w=>w/sum));
  }
  for(let first=0;first<n;){
    if(!Number.isFinite(rows[first][metric])){first++;continue;}
    let end=first;
    while(end+1<n && Number.isFinite(rows[end+1][metric]))end++;
    vertex(rows[first][0],rows[first][metric],true);
    for(let i=first;i<end;i++){
      const a=rows[i][metric], slope=rows[i+1][metric]-a;
      for(let k=1;k<steps && end-first>=2;k++){
        const t=k/steps;
        let y=a+t*slope;
        for(let j=0;j<6;j++){
          const off=j-2, index=i+off;
          let v;
          if(index<first)v=rows[first][metric]+(index-first)*(rows[first+1][metric]-rows[first][metric]);
          else if(index>end)v=rows[end][metric]+(index-end)*(rows[end][metric]-rows[end-1][metric]);
          else v=rows[index][metric];
          y+=kernels[k-1][j]*(v-(a+off*slope));
        }
        vertex(rows[i][0]+t*(rows[i+1][0]-rows[i][0]),y,false);
      }
      vertex(rows[i+1][0],rows[i+1][metric],false);
    }
    first=end+1;
  }
}
// Browser-local view in Hz and transformed vertical units. Never change the acquisition grid.
let xView=null, yView=null, axes=null;
const plot=el("plot"), fingers=new Map();
let gesture=null, lastTap=null, moved=false, tapTimer;
function fitWindow(start,width,min,max,smallest){
  width=Math.min(max-min,Math.max(smallest,width));
  start=Math.max(min,Math.min(max-width,start));
  return [start,start+width];
}
function resetView(){
  clearTimeout(tapTimer);
  xView=yView=lastTap=null;
  draw();
}
function shift(pair,from,to,zoom,min,max,smallest){
  const span=pair[1]-pair[0];
  const width=Math.min(max-min,Math.max(smallest,span/zoom));
  return fitWindow(pair[0]+span*from-width*to,width,min,max,smallest);
}
function transform(a,start,end,zx,zy){
  const r=el("plotGuides").getBoundingClientRect();
  if(!r.width || !r.height)return;
  if(zx!==1 || start.x!==end.x){
    xView=shift(a.x,(start.x-r.left)/r.width,(end.x-r.left)/r.width,zx,a.min,a.max,a.step);
    if(xView[1]-xView[0]>=a.max-a.min)xView=null;
  }
  if(zy!==1 || start.y!==end.y){
    yView={log:a.log,pair:shift(a.y,(r.bottom-start.y)/r.height,(r.bottom-end.y)/r.height,zy,a.floor,a.ceiling,a.smallest)};
  }
  draw();
}
function contact(){
  const [a,b]=fingers.values();
  if(!b)return a;
  return {x:(a.x+b.x)/2,y:(a.y+b.y)/2,dx:Math.abs(a.x-b.x),dy:Math.abs(a.y-b.y)};
}
plot.onpointerdown=e=>{
  if(!axes || e.button!==0 || fingers.size>=2)return;
  plot.setPointerCapture(e.pointerId);
  fingers.set(e.pointerId,{x:e.clientX,y:e.clientY});
  moved=fingers.size>1;
  gesture={start:contact(),axes};
  if(moved){clearTimeout(tapTimer);lastTap=null;}
};
plot.addEventListener("pointermove",e=>{
  if(!fingers.has(e.pointerId))return;
  fingers.set(e.pointerId,{x:e.clientX,y:e.clientY});
  const p=contact(), s=gesture.start;
  if(!moved && Math.hypot(p.x-s.x,p.y-s.y)<5)return;
  moved=true;
  // Lock a mostly horizontal or vertical pinch to its intended axis.
  const horizontal=s.dx>=24 && s.dx>=s.dy*.45;
  const vertical=s.dy>=24 && s.dy>=s.dx*.45;
  if(fingers.size===2){
    if(!horizontal)p.x=s.x;
    if(!vertical)p.y=s.y;
  }
  transform(gesture.axes,s,p,horizontal?Math.max(1,p.dx)/s.dx:1,vertical?Math.max(1,p.dy)/s.dy:1);
});
function releasePointer(e){
  if(!fingers.delete(e.pointerId))return;
  if(fingers.size){gesture={start:contact(),axes};return;}
  if(moved || e.type!=="pointerup" || !axes)return;
  const now=performance.now();
  if(lastTap && now-lastTap.time<330 && Math.hypot(e.clientX-lastTap.x,e.clientY-lastTap.y)<28){
    resetView();return;
  }
  lastTap={time:now,x:e.clientX,y:e.clientY};
  const r=el("plotGuides").getBoundingClientRect();
  const t=Math.min(1,Math.max(0,(e.clientX-r.left)/r.width));
  const hz=Math.round(axes.x[0]+t*(axes.x[1]-axes.x[0]));
  clearTimeout(tapTimer);
  tapTimer=setTimeout(()=>{
    el("pinMHz").value=String(hz/1e6);
    el("markers").querySelector("details").open=true;
  },340);
}
for(const type of ["pointerup","pointercancel","lostpointercapture"])plot.addEventListener(type,releasePointer);
plot.oncontextmenu=e=>{e.preventDefault();if(e.pointerType!=="touch")resetView();};
plot.addEventListener("wheel",e=>{
  if(!axes || e.ctrlKey)return;
  const r=el("plotGuides").getBoundingClientRect();
  if(e.clientX>=r.left && e.clientY<r.bottom)return;
  e.preventDefault();
  const p={x:e.clientX,y:e.clientY}, z=e.deltaY<0?1.25:.8;
  transform(axes,p,p,e.clientX<r.left?1:z,e.clientX<r.left?z:1);
},{passive:false});
function draw() {
  if(!el("physical").hidden)return;
  const canvas=el("plot"), w=canvas.clientWidth, h=canvas.clientHeight, ratio=devicePixelRatio||1;
  canvas.width=Math.round(w*ratio); canvas.height=Math.round(h*ratio);
  const c=canvas.getContext("2d"); c.scale(ratio,ratio); c.font="12px system-ui";c.fillStyle="#afc0cb";
  const metric=Number(el("metric").value), values=rows.map(p=>p[metric]).filter(Number.isFinite);
  el("clipped").hidden=true;
  const compact=document.body.classList.contains("chart-view");
  const wide=document.body.classList.contains("docked") || (compact && w>h && h<560);
  const left=wide?35:compact?(w<380?32:40):55, right=w-(compact?3:9);
  const top=wide?6:compact?9:14, bottom=h-(wide?17:compact?20:38);
  const guides=el("plotGuides");
  Object.assign(guides.style,{left:left+"px",top:top+"px",width:Math.max(0,right-left)+"px",height:Math.max(0,bottom-top)+"px"});
  axes=null;
  const min=rows.length?rows[0][0]:Number(state?.start)*1e6;
  const max=rows.length?rows[rows.length-1][0]:Number(state?.stop)*1e6;
  const step=4*(max-min)/Math.max(1,rows.length-1);
  if(xView && rows.length){
    xView=xView[0]>=max || xView[1]<=min ? null : fitWindow(xView[0],xView[1]-xView[0],min,max,step);
  }
  const [x0,x1]=xView || [min,max];
  if(Number.isFinite(x0) && x1>x0 && right>left){
    const columns=Math.min(8,Math.max(1,Math.floor((right-left)/105)),Math.max(1,Math.round(x1-x0)));
    c.strokeStyle="#34434e";
    for(let i=0;i<=columns;i++){
      const x=left+(right-left)*i/columns;
      c.beginPath();c.moveTo(x,top);c.lineTo(x,bottom);c.stroke();
      c.textAlign=i===0?"left":i===columns?"right":"center";
      c.fillText(String(Math.round(x0+(x1-x0)*i/columns)/1e6),x,bottom+15);
    }
    c.textAlign="left";
    if(compact)c.fillText("MHz",0,bottom+15);
    else {c.textAlign="center";c.fillText("Frequency (MHz)",(left+right)/2,h-5);c.textAlign="left";}
  }
  if (!values.length) {c.fillText(rows.length?"No finite values for this trace":"Run a sweep to view its trace",12,h/2);return;}
  let lo=Math.min(...values), hi=Math.max(...values);
  let log=false;
  if(metric===1) {
    lo=scale.range==="custom"?scale.low:1;
    hi=scale.range==="auto"?Math.max(2,hi):scale.range==="custom"?scale.high:Number(scale.range);
    log=scale.range==="custom"?scale.log:scale.range==="auto" && hi>10;
  } else if(lo===hi){lo-=0.5;hi+=0.5;}
  if(!(max>min))return;
  if(yView)log=yView.log;
  const axis=v=>log?Math.log(v):v;
  const base=[axis(lo),axis(hi)];
  const floor=metric===1?axis(1):Math.min(base[0],yView?.pair[0]??Infinity);
  const ceiling=Math.max(base[1],axis(Math.max(...values)),yView?.pair[1]??-Infinity);
  const smallest=Math.max(1e-6,Math.min(.01,(base[1]-base[0])/1000));
  const [axisLo,axisHi]=yView?.pair || base;
  axes={min,max,step,x:[x0,x1],y:[axisLo,axisHi],floor,ceiling,smallest,log};
  if(metric===1){
    const outside=rows.filter(([hz,v])=>hz>=x0 && hz<=x1 && Number.isFinite(v) &&
      (axis(v)<axisLo || axis(v)>axisHi)).length;
    if(outside) {
      el("clipped").textContent=compact ? outside+" off scale" : outside+" displayed sample"+(outside===1?"":"s")+" outside scale";
      el("clipped").hidden=false;
    }
  }

  for(let i=0;i<=4;i++){
    const y=bottom+(top-bottom)*i/4;
    c.strokeStyle="#34434e";c.beginPath();c.moveTo(left,y);c.lineTo(right,y);c.stroke();
    const tick=axisLo+(axisHi-axisLo)*i/4;
    c.fillText(Number((log?Math.exp(tick):tick).toPrecision(4)).toString(),0,y+4,left-4);
  }
  c.save();c.beginPath();c.rect(left,top,right-left,bottom-top);c.clip();
  c.beginPath();c.strokeStyle="#ffd352";c.lineWidth=2;
  // Keep the neighbouring samples required by the Lanczos kernel.
  let visible=rows;
  if(xView){
    const first=rows.findIndex(p=>p[0]>=x0);
    const end=rows.findIndex(p=>p[0]>x1);
    visible=rows.slice(Math.max(0,first-4),end<0?rows.length:end+4);
  }
  tracePath(visible,metric,el("lineMode").value==="sinc" && state?.samples===rows.length,w,(hz,value,start)=>{
    const x=left+(hz-x0)/(x1-x0||1)*(right-left);
    const y=bottom-(axis(log?Math.max(value,lo*.01):value)-axisLo)/(axisHi-axisLo)*(bottom-top);
    if(start)c.moveTo(x,y);else c.lineTo(x,y);
  });
  c.stroke();c.restore();
  c.textAlign="left";
  if(state?.showMarkers===false)return;
  for(const pin of state?.pins || []) {
    const p=pin.sample;
    if(!pin.enabled || !p || !Number.isFinite(p[metric]) || p[0]<x0 || p[0]>x1)continue;
    if(yView && (axis(p[metric])<axisLo || axis(p[metric])>axisHi))continue;
    const x=left+(p[0]-x0)/(x1-x0||1)*(right-left);
    const y=Math.max(top,Math.min(bottom,bottom-(axis(p[metric])-axisLo)/(axisHi-axisLo)*(bottom-top)));
    c.strokeStyle=c.fillStyle=pin.color;c.beginPath();c.arc(x,y,4,0,Math.PI*2);c.stroke();
    c.fillText("M"+pin.id,Math.min(right-23,x+5),Math.max(top+10,y-5));
  }
}
let refreshTask;
function refresh(){
  if(!refreshTask)refreshTask=readState().finally(()=>{refreshTask=null;});
  return refreshTask;
}
async function readState(){
  try{
    const s=await api("state");state=s;online=true;el("link").textContent="Studio online";el("pairBox").hidden=true;
    const clock=s.clock;
    const identity=s.model || "USB";
    el("panelUsb").textContent=el("source").textContent=s.source==="Demo"?"Demo source":identity+" \u00b7 "+s.usb+(s.port?" \u00b7 "+s.port:"");
    el("clockPanel").hidden=!clock?.readable;
    if(clock?.readable){
      el("rtcReading").textContent="Last read \u00b7 "+clock.value;
      el("syncClock").hidden=!clock.writable;
      el("clockResult").textContent=clock.writable?(clock.message || "Uses the Studio computer's local time."):"Read only";
    }
    for(const id of ["start","stop","pinMHz"]){
      el(id).min=s.minHz/1e6;
      el(id).max=s.maxHz/1e6;
    }
    el("maxRange").textContent="Max range "+s.minHz/1e6+"–"+s.maxHz/1e6+" MHz";
    if(!gridEdited){
      for(const id of ["start","stop","count"])el(id).value=s[id];
      if(!spanEdited) syncSpan();
      el("density").value=s.step_hz?"step":"count";if(s.step_hz)el("step").value=s.step_hz;densityControls();
    }
    if(el("showMarkers").checked!==s.showMarkers || el("pinValues").hidden===s.showMarkers) {
      el("showMarkers").checked=s.showMarkers;
      el("pinValues").hidden=!s.showMarkers;
      draw();
    }
    updateMarkerSettings(s);updatePins(s.pins || []);await updateLCD(s);
    if(!repeatEdited)el("repeat").checked=s.repeat;
    el("status").textContent=s.status+(s.running?" · "+s.done+" / "+s.total:"");
    el("progress").hidden=!s.running;
    if(s.running){el("progress").max=s.total;el("progress").value=s.done;}
    if(el("physical").hidden && revision!==s.revision){
      const data=await api("trace");
      rows=data.rows;revision=data.revision;
      if(fileEpoch!==data.fileEpoch){
        fileEpoch=data.fileEpoch;
        xView=yView=null;
      }
      const metric=el("metric");
      for(const option of metric.options){
        option.disabled=option.value==="3" ? data.s11Only : data.s21Only;
      }
      if((data.s21Only && metric.value!=="3") || (data.s11Only && metric.value==="3")){
        metric.value=data.s21Only?"3":"1";
        yView=null;
        scaleControls();
        renderReadings(s.pins || []);
      }
      draw();
    } else if(el("physical").hidden && !rows.length)draw();
    el("trace").textContent=s.samples ? s.traceSource+" · "+s.samples+" points"+(s.samples>rows.length?" · "+rows.length+" displayed":"") : "No completed sweep";
  }catch(e){online=false;const pairing=e.status===401;
    el("pairBox").hidden=!pairing;el("link").textContent=pairing?"Pairing required":"Studio unavailable";
    el("panelUsb").textContent=el("source").textContent="";el("status").textContent=pairing?"Pair this browser to view the instrument.":e.message+" · Check that Studio is sharing.";el("progress").hidden=true;}
  controls();
  chartLayout();
}
// Move the live controls so rotating a phone preserves edits and event handlers.
const wideToolbar=matchMedia("(min-width: 1024px)");
const drawer=el("optionsPanel"), bar=el("chartBar"), chart=el("measurement");
new ResizeObserver(()=>{
  chart.style.setProperty("--bar-height",(bar.offsetHeight+3)+"px");
}).observe(bar);
const homes=new Map();
let focused=false;
function relocate(node,parent,before=null) {
  const home=document.createComment("control");
  node.before(home);
  homes.set(node,home);
  parent.insertBefore(node,before);
}
// Keep one set of live controls so edits survive window resizing and focus mode.
const panel=el("workspacePanel");
function dockControls(dock){
  if(dock===!panel.hidden)return;
  panel.hidden=!dock;
  document.body.classList.toggle("docked",dock);
  if(dock){
    panel.append(el("sweepSettings"),el("readings"));
  }else{
    drawer.insertBefore(el("sweepSettings"),el("markers"));
    chart.insertBefore(el("readings"),chart.querySelector(".plot-frame"));
  }
  setReadings(false);
}
function chartLayout(){
  const compact=el("physical").hidden && el("pairBox").hidden;
  document.body.classList.toggle("focus",focused && compact);
  el("expand").textContent=focused?"×":"⛶";
  el("expand").setAttribute("aria-label",focused?"Restore controls":"Maximize chart");
  el("expand").title=el("expand").getAttribute("aria-label");
  const dock=compact && wideToolbar.matches && !focused;
  if(!dock)dockControls(false);
  if(!compact || focused)setReadings(false);
  el("labels").setAttribute("aria-pressed",String(state?.showMarkers!==false));
  el("labels").textContent=state?.showMarkers===false?"Labels off":"Labels on";
  if(compact!==document.body.classList.contains("chart-view")){
    document.body.classList.toggle("chart-view",compact);
    if(compact){
      for(const node of [document.querySelector("header"),document.querySelector("nav"),el("lineMode"),el("customRange"),el("sweepSettings"),el("markers")])relocate(node,drawer);
      for(const id of ["metric","range"])relocate(el(id),bar,el("quickMarkers"));
      relocate(el("clipped"),bar,el("chartSource"));
      for(const id of ["run","stopBtn"])relocate(el(id),bar,el("expand"));
      for(const id of ["progress","error"])relocate(el(id),chart);
      el("range").setAttribute("aria-label","SWR scale");
    }else{
      drawer.close();
      for(const [node,home] of homes)home.replaceWith(node);
      homes.clear();
      for(const id of ["range","run","stopBtn","status"])el(id).hidden=false;
      el("customRange").hidden=scale.range!=="custom";
    }
  }
  if(compact){
    if(dock)dockControls(true);
    const line=el("lineMode");
    if(wideToolbar.matches && line.parentNode!==bar)bar.insertBefore(line,el("metric"));
    if(!wideToolbar.matches && line.parentNode===bar)drawer.insertBefore(line,el("customRange"));
    const summary=el("chartSource");
    summary.title=online ? el("source").textContent : "Offline";
    summary.textContent=online && state?.model && state.clock?.target?.startsWith("HW")
      ? state.clock.target+" \u00b7 "+state.usb : summary.title;
    el("chartStatus").textContent=el("status").textContent;
    el("range").hidden=el("metric").value!=="1";
    el("customRange").hidden=el("range").hidden || scale.range!=="custom";
    el("run").hidden=!!state?.running;
    el("stopBtn").hidden=!state?.running;
    el("status").hidden=false;
  }
}
wideToolbar.addEventListener("change",chartLayout);
el("resetView").onclick=resetView;
el("options").onclick=()=>drawer.showModal();
el("dismiss").onclick=()=>drawer.close();
el("maximize").onclick=el("expand").onclick=()=>{focused=!focused;chartLayout();};
function setReadings(open){
  el("readings").hidden=!open && panel.hidden;
  el("quickMarkers").setAttribute("aria-expanded",String(open));
}
el("quickMarkers").onclick=()=>setReadings(el("readings").hidden);
el("closePins").onclick=()=>{setReadings(false);el("quickMarkers").focus();};
el("labels").onclick=async()=>{
  await markerAction({op:"visibility",visible:!state?.showMarkers});
  el("quickError").textContent=el("pinError").textContent;
};
el("managePins").onclick=()=>{
  setReadings(false);
  el("markers").querySelector("details").open=true;
  drawer.showModal();
  el("markers").scrollIntoView({block:"start"});
};
el("metric").addEventListener("change",chartLayout);
el("range").addEventListener("change",()=>{
  if(document.body.classList.contains("chart-view") && el("range").value==="custom")drawer.showModal();
});
document.addEventListener("keydown",e=>{
  if(e.key==="Escape" && !drawer.open)setReadings(false);
  if(e.key==="Escape" && focused && !drawer.open){focused=false;chartLayout();}
});
async function poll(){await refresh();setTimeout(poll,document.hidden?3000:900);}
async function command(name){
  if(pending)return;
  pending=true;controls();el("error").textContent="";
  try{
    const grid=gridEdited?gridInput():null;
    await api(name,"POST",name==="start"?{grid,repeat:el("repeat").checked}:undefined);
    if(name!=="clock/sync"){gridEdited=false;repeatEdited=false;}
  }catch(e){el("error").textContent=e.message;}
  await refresh();pending=false;controls();
}
for(const id of ["start","stop","count","step"])el(id).oninput=()=>{gridEdited=true;};
el("repeat").onchange=()=>{repeatEdited=true;};
el("form").onsubmit=e=>{e.preventDefault();if(!el("run").disabled)command("start");};
el("syncClock").onclick=()=>command("clock/sync");
el("stopBtn").onclick=()=>command("stop");
el("metric").onchange=()=>{renderReadings(state?.pins || []);yView=null;scaleControls();draw();};new ResizeObserver(draw).observe(el("plot"));

el("pairForm").onsubmit=async event=>{
  event.preventDefault();
  try{
    const response=await fetch("/api/pair",{method:"POST",headers:{"X-Pair-Code":el("pin").value.trim()},cache:"no-store"});
    const body=await response.json();
    if(!response.ok)throw Error(body.error||"Pairing failed");
    key=body.key;try{sessionStorage.setItem("studio-key",key);}catch{}
    el("pin").value="";el("pairError").textContent="";await refresh();
  }catch(e){el("pairError").textContent=e.message;}
};

function densityControls() {
  const fixed=el("density").value==="step";
  el("count").hidden=el("count").disabled=fixed;el("step").hidden=el("step").disabled=!fixed;
}
function gridInput(){
  return {start:el("start").value,stop:el("stop").value,count:el("count").value,
          step_hz:el("density").value==="step"?el("step").valueAsNumber:null};
}
el("density").onchange=()=>{gridEdited=true;densityControls();};
el("maxRange").onclick=()=>{el("start").value=state.minHz/1e6;el("stop").value=state.maxHz/1e6;gridEdited=true;};
el("applyGrid").onclick=async()=>{
  if(!el("form").reportValidity())return;
  try{await api("grid","POST",gridInput());gridEdited=false;el("error").textContent="";await refresh();}
  catch(e){el("error").textContent=e.message;}
};
function markerType(p){return !p.enabled?"Off":p.automatic?(p.hz?(p.peak?"Auto peak":"Auto dip"):"Auto"):"Manual";}
function updatePinToggle(){
  const p=state?.pins.find(p=>String(p.id)===el("pinId").value);
  el("pinType").value=p?.search || "manual";
  el("pinToggle").textContent=p?.enabled?"Turn off":"Turn on";
}
function updateMarkerSettings(s){
  el("autoCount").value=s.autoCount;el("autoSearch").value=s.autoSearch;
  const names=s.markerSets || [],list=el("setList");
  if(JSON.stringify(names)!==list.dataset.names){
    const old=list.value;
    list.replaceChildren(...names.map(n=>new Option(n,n)));
    if(names.includes(old))list.value=old;
    list.dataset.names=JSON.stringify(names);
  }
  el("setLoad").disabled=el("setDelete").disabled=!names.length;
}
async function markerAction(data){
  try{await api("marker","POST",data);el("pinError").textContent="";await refresh();}
  catch(e){el("pinError").textContent=e.message;}
}
for(const id of ["autoCount","autoSearch"])el(id).onchange=()=>markerAction({op:"configure",count:Number(el("autoCount").value),search:el("autoSearch").value});
el("pinType").onchange=()=>markerAction({op:"set_type",id:Number(el("pinId").value),search:el("pinType").value==="manual"?null:el("pinType").value}).finally(updatePinToggle);
el("showMarkers").onchange=()=>markerAction({op:"visibility",visible:el("showMarkers").checked});
el("pinToggle").onclick=()=>{
  const pin=state.pins.find(p=>String(p.id)===el("pinId").value);
  if(pin)markerAction({op:"enable",id:pin.id,enabled:!pin.enabled});
};
el("setList").onchange=()=>{el("setName").value=el("setList").value;};
el("setSave").onclick=()=>{
  const name=el("setName").value.trim();
  if(!state.markerSets.includes(name) || confirm("Replace this saved marker set?"))markerAction({op:"save_set",name});
};
el("setLoad").onclick=()=>markerAction({op:"load_set",name:el("setList").value});
el("setDelete").onclick=()=>{if(confirm("Delete this saved marker set?"))markerAction({op:"delete_set",name:el("setList").value});};
function renderReadings(pins){
  const metric=Number(el("metric").value);
  const table=document.createElement("table");
  table.className="readouts";
  const header=table.createTHead().insertRow();
  for(const title of ["ID","MHz",["","SWR","S11 dB","S21 dB"][metric],"Mode"]){
    const th=document.createElement("th");
    th.scope="col";
    th.textContent=title;
    header.append(th);
  }
  const body=table.createTBody();
  for(const pin of pins){
    const row=body.insertRow(), id=row.insertCell();
    id.textContent="M"+pin.id;
    id.style.color=pin.color;
    row.insertCell().textContent=pin.hz?(pin.hz/1e6).toFixed(6):"—";
    const value=pin.sample?.[metric];
    const reading=row.insertCell();
    if(!pin.enabled)reading.textContent="—";
    else if(!pin.hz)reading.textContent="Waiting";
    else if(!pin.sample)reading.textContent=state?.samples?"Outside":"No data";
    else if(!Number.isFinite(value))reading.textContent="—";
    else reading.textContent=metric===1 && value>999?"∞":value.toFixed(2);
    const mode=row.insertCell();
    mode.textContent=markerType(pin);
    mode.dataset.short=mode.textContent.replace("Auto ","").replace("Manual","Man");
    mode.title=mode.textContent;
  }
  if(!pins.length){
    const empty=body.insertRow().insertCell();
    empty.colSpan=4;
    empty.textContent="No markers configured";
  }
  el("quickValues").replaceChildren(table);
  el("pinValues").replaceChildren(table.cloneNode(true));
}
let pinSignature="";
function updatePins(pins){
  const signature=JSON.stringify([!!state.samples,pins]);
  if(signature===pinSignature)return;
  pinSignature=signature;
  const list=el("pinId"), old=list.value;
  list.replaceChildren(...pins.map(p=>new Option("M"+p.id+" · "+markerType(p)+(p.hz?" · "+p.hz/1e6+" MHz":""),String(p.id))));
  if(pins.some(p=>String(p.id)===old))list.value=old;
  updatePinToggle();
  renderReadings(pins);
  draw();
}
el("pinId").onchange=()=>{
  const p=state?.pins.find(p=>String(p.id)===el("pinId").value);
  if(p)el("pinMHz").value=p.hz?p.hz/1e6:"";
  updatePinToggle();
};
function hidePlotGuides(){
  el("plotGuides").classList.remove("active");
  el("plot").style.cursor="";
}
el("plot").onpointermove=e=>{
  if(e.pointerType==="touch"){hidePlotGuides();return;}
  const guides=el("plotGuides"), rect=guides.getBoundingClientRect();
  const x=e.clientX-rect.left, y=e.clientY-rect.top;
  if(x<0 || y<0 || x>=rect.width || y>=rect.height){hidePlotGuides();return;}
  guides.style.setProperty("--x",x+"px");guides.style.setProperty("--y",y+"px");
  guides.classList.add("active");el("plot").style.cursor="crosshair";
};
el("plot").onpointerleave=el("plot").onpointercancel=hidePlotGuides;
async function editPin(op){
  const data={op};
  if(op==="remove" || op==="move")data.id=Number(el("pinId").value);
  if(op==="add" || op==="move"){
    data.hz=Math.round(el("pinMHz").valueAsNumber*1e6);
    if(!(data.hz>=state.minHz && data.hz<=state.maxHz)){el("pinError").textContent="Enter a frequency within "+el("pinMHz").min+" to "+el("pinMHz").max+" MHz.";return;}
  }
  if(op==="clear" && !confirm("Remove all Studio markers?"))return;
  try{await api("marker","POST",data);el("pinError").textContent="";await refresh();}
  catch(e){el("pinError").textContent=e.message;}
}
for(const [id,op] of [["pinAdd","add"],["pinMin","minimum"],["pinMove","move"],["pinRemove","remove"],["pinClear","clear"]])
  el(id).onclick=()=>editPin(op);

let spanEdited=false;
function syncSpan(){
  const a=el("start").valueAsNumber,b=el("stop").valueAsNumber;
  if(a<b){el("centre").value=Number(((a+b)/2).toFixed(7));el("span").value=Number((b-a).toFixed(6));}
}
for(const id of ["centre","span"])el(id).oninput=()=>{spanEdited=true;};
for(const id of ["start","stop"])el(id).addEventListener("input",()=>{spanEdited=false;syncSpan();});
el("setSpan").onclick=()=>{
  const c=el("centre").valueAsNumber,d=el("span").valueAsNumber;
  const a=Math.round((c-d/2)*1e6),b=Math.round((c+d/2)*1e6);
  if(!(a>=state.minHz && b<=state.maxHz && a<b)){el("error").textContent="Choose a range within "+el("start").min+" to "+el("stop").max+" MHz.";return;}
  el("start").value=a/1e6;el("stop").value=b/1e6;gridEdited=true;spanEdited=false;el("error").textContent="";
};
el("maxRange").addEventListener("click",()=>{spanEdited=false;syncSpan();});

let lcdFrame=-1,lcdSending=false,nextRead=0;
function mode(mirror){
  el("optionsPanel").close();
  focused=false;
  el("physical").hidden=!mirror;
  el("hostMode").setAttribute("aria-pressed",String(!mirror));
  el("mirrorMode").setAttribute("aria-pressed",String(mirror));
  for(const section of document.querySelectorAll("[data-host]"))section.hidden=mirror;
  el("livePanel").checked=false;
  chartLayout();
  refresh();
}
el("hostMode").onclick=()=>mode(false);
el("mirrorMode").onclick=()=>mode(true);
el("livePanel").onchange=()=>{nextRead=0;};

async function updateLCD(s){
  if(el("physical").hidden)return;
  const ready=s.source==="Instrument" && !!s.port && !s.busy && !s.running && !s.panelBusy && !lcdSending;
  el("lcdRead").disabled=!ready;
  el("livePanel").disabled=s.source!=="Instrument" || !s.port;
  if(el("livePanel").disabled)el("livePanel").checked=false;
  el("lcdStatus").textContent=s.source==="Demo"?"Select an instrument on the desktop.":s.running?"Studio sweep in progress.":s.panelStatus;
  if(lcdFrame!==s.panelFrame){
    lcdFrame=-1;
    const data=await api("lcd");
    if(data.image){el("lcd").src="data:image/png;base64,"+data.image;await el("lcd").decode();el("lcd").hidden=false;}
    else{el("lcd").hidden=true;el("lcd").removeAttribute("src");}
    lcdFrame=data.frame;
    el("lcdSave").hidden=!data.image;
    if(data.image)el("lcdSave").href=el("lcd").src;
    else {el("lcdSave").removeAttribute("href");if(s.panelStatus)el("livePanel").checked=false;}
    nextRead=Date.now()+2500;
  }
  for(const button of document.querySelectorAll("[data-key]"))button.disabled=!ready || el("lcd").hidden;
  if(ready && !document.hidden && !el("physical").hidden && el("livePanel").checked && Date.now()>=nextRead){
    nextRead=Infinity;
    void panelInput({op:"refresh"});
  }
}
async function panelInput(data){
  if((data.op!=="refresh" && lcdFrame<0) || lcdSending || !online || state.busy || state.running)return;
  lcdSending=true;nextRead=Date.now()+2500;
  try{await api("panel","POST",data);el("lcdError").textContent="";}
  catch(e){el("lcdError").textContent=e.message;el("livePanel").checked=false;}
  await refresh();lcdSending=false;
}
el("lcdRead").onclick=()=>panelInput({op:"refresh"});
for (const button of document.querySelectorAll("[data-key]"))
  button.onclick=()=>panelInput({op:"key",frame:lcdFrame,key:button.dataset.key});
el("lcd").onclick=e=>{
  const img=el("lcd"),r=img.getBoundingClientRect();
  if(!img.complete || !img.naturalWidth)return;
  const x=Math.floor((e.clientX-r.left)*img.naturalWidth/r.width),y=Math.floor((e.clientY-r.top)*img.naturalHeight/r.height);
  panelInput({op:"tap",frame:lcdFrame,x,y});
};

poll();
