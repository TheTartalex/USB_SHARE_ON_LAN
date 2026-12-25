// ristampa i blocchi (numeri fermi in numeri.json), senza i testi della sola riga di comando
const fs=require('fs');const S='/tmp/claude-0/s/829971264484/scratchpad/';const l=JSON.parse(fs.readFileSync(S+'numeri.json'));
for(const f of fs.readdirSync(S+'tr'))if(/^b/.test(f))fs.unlinkSync(S+'tr/'+f);
const q=s=>s.replace(/\n/g,'\\n');let b='',n=0,f=1,tot=0,ch=0;const out=()=>{fs.writeFileSync(S+`tr/b${String(++f).padStart(2,'0')}.txt`,b);b='';n=0};
for(const e of l){if(e.id<=162)continue;if(/src\/(main|format|mcp)\.rs/.test(e.at))continue;const it=e.it.filter(t=>t!==e.en&&!(t.includes('¦'))).map(q);
 const line=`${e.id}\t${q(e.en)}\t${it.join(' ‖ ')}\n`;b+=line;n+=line.length;tot++;ch+=e.en.length;if(n>15000)out()}out();console.log(tot,ch,f);
