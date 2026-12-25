// controlla i file tr/t*.txt: sei lingue per riga, stesse parti variabili
const fs=require('fs');const S='/tmp/claude-0/s/829971264484/scratchpad/';const L=JSON.parse(fs.readFileSync(S+'numeri.json')),by=new Map(L.map(x=>[x.id,x]));const LG=['de','fr','es','pt','nl','pl'];
const got=new Map(),fix=new Map();let bad=0;const uni=s=>s.replace(/\\n/g,'\n');
for(const f of fs.readdirSync(S+'tr').filter(f=>/^t.*\.txt$/.test(f)).sort())for(const l of fs.readFileSync(S+'tr/'+f,'utf8').split('\n')){if(!l.trim())continue;
 if(l[0]==='='){const m=/^=(\d+)\|(.*)$/.exec(l);fix.set(+m[1],uni(m[2]));continue}
 // «{2|a|b}» contiene la barra: si protegge
 const p=l.replace(/\{\d+\|[^}]*\}/g,x=>x.replace(/\|/g,'\u0001')).split('|').map(x=>uni(x.replace(/\u0001/g,'|')));const id=+p.shift(),e=by.get(id);
 if(!e||p.length!==6){console.log(f,'riga',l.slice(0,90),p.length);bad++;continue}
 const en=fix.get(id)||e.en,n=en.split('{}').length-1,sp=(s)=>[/^\s*/.exec(s)[0].length,/\s*$/.exec(s)[0].length].join();
 p.forEach((t,i)=>{let k=0;const u=new Set();t.replace(/\{(\d*)(?:\|[^}]*)?\}/g,(a,d)=>u.add(d?+d:++k));const miss=[...Array(n)].some((_,i)=>!u.has(i+1))||[...u].some(x=>x>n);if(miss||!t.trim()){console.log(f,id,LG[i],'parti variabili:',en.slice(0,70),'→',t.slice(0,70));bad++}if(sp(t)!==sp(en)){console.log(f,id,LG[i],'spazi',JSON.stringify(t.slice(0,40)));bad++}});
 got.set(id,p)}
console.log('tradotti',got.size,'su',L.length,'inglese corretto',fix.size,'errori',bad);module.exports={got,fix,by,L,LG};
