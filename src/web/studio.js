"use strict";
const el = id => document.getElementById(id);
let key = location.hash.slice(1);
try {
  if (key) sessionStorage.setItem("studio-key", key);
  else key = sessionStorage.getItem("studio-key");
} catch {}
if (location.hash) history.replaceState(null, "", location.pathname);
let rows = [], revision = -1, online = false, pending = false, gridEdited = false, repeatEdited = false, state;
async function api(path, method = "GET", settings) {
  const headers = {Authorization: "Bearer " + (key || "")};
  if (settings) headers["X-Sweep-Settings"] = JSON.stringify(settings);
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
  el("run").disabled = !(idle && state.ready);
  el("stopBtn").disabled = !(online && !pending && state && state.running);
}
// The displayed range belongs to this browser. Repeated acquisitions reuse it.
const scale = {range:"3", low:1, high:5, log:false};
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
};
for (const id of ["low","high"]) el(id).oninput=()=>el("high").setCustomValidity("");
function draw() {
  const canvas=el("plot"), w=canvas.clientWidth, h=canvas.clientHeight, ratio=devicePixelRatio||1;
  canvas.width=Math.round(w*ratio); canvas.height=Math.round(h*ratio);
  const c=canvas.getContext("2d"); c.scale(ratio,ratio); c.font="12px system-ui";c.fillStyle="#afc0cb";
  const metric=Number(el("metric").value), values=rows.map(p=>p[metric]).filter(Number.isFinite);
  el("clipped").hidden=true;
  if (!values.length) {c.fillText(rows.length?"No finite values for this trace":"Run a sweep to view its trace",12,h/2);return;}
  const left=55, right=w-9, top=14, bottom=h-28;
  let lo=Math.min(...values), hi=Math.max(...values);
  let log=false;
  if(metric===1) {
    lo=scale.range==="custom"?scale.low:1;
    hi=scale.range==="auto"?Math.max(2,hi):scale.range==="custom"?scale.high:Number(scale.range);
    log=scale.range==="custom"?scale.log:scale.range==="auto" && hi>10;
    const outside=values.filter(v=>v<lo || v>hi).length;
    if(outside) {
      el("clipped").textContent=outside+" displayed sample"+(outside===1?"":"s")+" outside scale";
      el("clipped").hidden=false;
    }
  } else if(lo===hi){lo-=0.5;hi+=0.5;}
  const axis=v=>log?Math.log(v):v;
  const axisLo=axis(lo), axisHi=axis(hi);

  const x0=rows[0][0],x1=rows[rows.length-1][0];
  for(let i=0;i<=4;i++){
    const y=bottom+(top-bottom)*i/4;
    c.strokeStyle="#34434e";c.beginPath();c.moveTo(left,y);c.lineTo(right,y);c.stroke();
    const tick=axisLo+(axisHi-axisLo)*i/4;
    c.fillText(Number((log?Math.exp(tick):tick).toPrecision(4)).toString(),0,y+4);
  }
  c.fillText((x0/1e6)+" MHz",left,h-5);c.textAlign="right";c.fillText((x1/1e6)+" MHz",right,h-5);
  c.save();c.beginPath();c.rect(left,top,right-left,bottom-top);c.clip();
  c.beginPath();c.strokeStyle="#ffff00";c.lineWidth=2;let connect=false;
  for(const p of rows){
    if(!Number.isFinite(p[metric])){connect=false;continue;}
    const x=left+(p[0]-x0)/(x1-x0||1)*(right-left), y=bottom-(axis(p[metric])-axisLo)/(axisHi-axisLo)*(bottom-top);
    if(connect)c.lineTo(x,y);else c.moveTo(x,y);connect=true;
  }
  c.stroke();c.restore();
}
async function refresh(){
  try{
    const s=await api("state");state=s;online=true;el("link").textContent="Studio online";el("pairBox").hidden=true;
    el("source").textContent=s.source==="Demo"?"Demo source":"USB · "+s.usb+(s.port?" · "+s.port:"");
    if(!gridEdited)for(const id of ["start","stop","count"])el(id).value=s[id];
    if(!repeatEdited)el("repeat").checked=s.repeat;
    el("status").textContent=s.status+(s.running?" · "+s.done+" / "+s.total:"");
    el("progress").hidden=!s.running;
    if(s.running){el("progress").max=s.total;el("progress").value=s.done;}
    if(revision!==s.revision){
      const data=await api("trace");rows=data.rows;revision=data.revision;draw();
    }
    el("trace").textContent=s.samples ? s.traceSource+" · "+s.samples+" points"+(s.samples>rows.length?" · "+rows.length+" displayed":"") : "No completed sweep";
  }catch(e){online=false;const pairing=e.status===401;
    el("pairBox").hidden=!pairing;el("link").textContent=pairing?"Pairing required":"Studio unavailable";
    el("source").textContent="";el("status").textContent=pairing?"Pair this browser to view the instrument.":e.message+" · Check that Studio is sharing.";el("progress").hidden=true;}
  controls();
}
async function poll(){await refresh();setTimeout(poll,document.hidden?3000:900);}
async function command(name){
  if(pending)return;
  pending=true;controls();el("error").textContent="";
  try{
    const grid=gridEdited?Object.fromEntries(["start","stop","count"].map(id=>[id,el(id).value])):null;
    await api(name,"POST",name==="start"?{grid,repeat:el("repeat").checked}:undefined);
    gridEdited=false;repeatEdited=false;
  }catch(e){el("error").textContent=e.message;}
  await refresh();pending=false;controls();
}
for(const id of ["start","stop","count"])el(id).oninput=()=>{gridEdited=true;};
el("repeat").onchange=()=>{repeatEdited=true;};
el("form").onsubmit=e=>{e.preventDefault();if(!el("run").disabled)command("start");};
el("stopBtn").onclick=()=>command("stop");
el("metric").onchange=()=>{scaleControls();draw();};new ResizeObserver(draw).observe(el("plot"));poll();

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
