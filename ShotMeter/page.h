#pragma once
static const char PAGE[] PROGMEM = R"HTML(<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>Shot meter</title><style>
body{font:17px system-ui,sans-serif;margin:0 auto;max-width:640px;padding:16px;background:#fff;color:#1a1a1a}
#big{font-size:64px;font-weight:700;line-height:1.1}#sub{color:#555;min-height:1.4em}
.hot{color:#b00020;font-weight:600}h2{font-size:18px;margin:24px 0 8px}
table{width:100%;border-collapse:collapse}td,th{text-align:left;padding:8px 4px;border-bottom:1px solid #ddd}
input,button{font:inherit;padding:10px;border:1px solid #888;border-radius:6px;background:#fff;color:inherit}
label{display:block;margin:10px 0 4px}.row{display:flex;gap:8px}.row input{flex:1;min-width:0}a{color:#0b57d0}
</style></head><body>
<div id="big">--</div><div id="sub">Waiting for a shot</div>
<label for="set">Setup being tested</label><div class="row"><input id="set" maxlength="24"><button id="bset">Use</button></div>
<h2>Averages</h2><table><thead><tr><th>Setup<th>Shots<th>Avg dB<th>SD</tr></thead><tbody id="avg"></tbody></table>
<h2>Shots</h2><table><thead><tr><th>#<th>Setup<th>Peak dB<th><th></tr></thead><tbody id="log"></tbody></table>
<p><a href="/csv">Download CSV</a></p>
<h2>Settings</h2><label for="th">Trigger level (dB)</label><input id="th" type="number" step="1">
<label for="of">Offset for this unit (dB)</label><input id="of" type="number" step="0.1">
<p><button id="save">Save settings</button> <button id="clr">Clear all shots</button></p>
<p id="stat"></p>
<script>
const $=i=>document.getElementById(i);let first=true;
const cell=(r,t,c)=>{const d=r.insertCell();if(t instanceof Node)d.append(t);else d.textContent=t;if(c)d.className=c;return d};
const post=(u,o)=>fetch(u,{method:'POST',body:new URLSearchParams(o)}).then(load);
async function load(){try{const d=await(await fetch('/data')).json();
 if(first){$('set').value=d.set;$('th').value=d.th;$('of').value=d.of;first=false}
 const s=d.shots,l=s[s.length-1];
 $('big').textContent=l?l.db.toFixed(1)+' dB':'--';
 $('sub').textContent=l?'Shot '+l.id+', '+l.set+(l.hot?'. Too loud for the mic, move it back':''):'Waiting for a shot';
 $('sub').className=l&&l.hot?'hot':'';
 const g=new Map();s.filter(x=>!x.hot).forEach(x=>g.set(x.set,[...(g.get(x.set)||[]),x.db]));
 $('avg').replaceChildren();for(const[k,v]of g){const m=v.reduce((a,b)=>a+b)/v.length;
  const sd=v.length>1?Math.sqrt(v.reduce((a,b)=>a+(b-m)**2,0)/(v.length-1)).toFixed(1):'--';
  const r=$('avg').insertRow();cell(r,k);cell(r,v.length);cell(r,m.toFixed(1));cell(r,sd)}
 $('log').replaceChildren();for(const x of[...s].reverse()){const r=$('log').insertRow();
  cell(r,x.id);cell(r,x.set);cell(r,x.db.toFixed(1)+(x.hot?' HOT':''),x.hot?'hot':'');
  let a='';if(x.wav){a=document.createElement('a');a.href='/wav?id='+x.id;a.textContent='WAV'}cell(r,a);
  const b=document.createElement('button');b.textContent='Delete';b.onclick=()=>post('/del',{id:x.id});cell(r,b)}
 $('stat').textContent='Missed triggers: '+d.missed+'. Audio gaps: '+d.gaps+'.';
}catch(e){$('stat').textContent='Not connected to the meter'}}
$('bset').onclick=()=>post('/set',{name:$('set').value});
$('save').onclick=()=>post('/cfg',{th:$('th').value,of:$('of').value});
$('clr').onclick=()=>{if(confirm('Clear all shots?'))post('/clear',{})};
load();setInterval(load,1000);
</script></body></html>)HTML";
