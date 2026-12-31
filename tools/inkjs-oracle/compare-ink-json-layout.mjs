// PROTOTYPE: does brink's ink JSON have the same structure as inkjs's? Groups stories by
// their first difference. Object key order is ignored.
//   node compare-ink-json-layout.mjs <emitted dir> <story dir> [groups to show]
// first structural difference per story, after optional normalisations, bucketed
import { compileStory } from "./explorer.mjs"; import { readFileSync, readdirSync, existsSync } from "node:fs"; import { join } from "node:path";
const [,,em,root,show]=process.argv; const cases=[]; (function w(d,r){for(const e of readdirSync(d,{withFileTypes:true})) e.isDirectory()?w(join(d,e.name),join(r,e.name)):e.name==="story.ink"&&cases.push(r)})(root,"");
const isC=Array.isArray;
// resolve every path to absolute so relative/absolute spelling is separated from shape
const norm=(j)=>{ const walk=(c,p)=>{ const last=c[c.length-1]; const abs=x=>{ if(typeof x!=="string"||!x.startsWith("."))return x; const seg=x.slice(1).split("."); const q=[...p,"@"]; for(const s of seg) s==="^"?q.pop():q.push(s); return q.join("."); };
  c.forEach((e,i)=>{ if(isC(e)){const n=e[e.length-1]?.["#n"]; walk(e,[...p,n??String(i)]);} else if(e&&typeof e==="object"&&i<c.length-1){ for(const k of ["->","f()","->t->","CNT?","*"]) if(k in e&&!e.var) e[k]=abs(e[k]); } });
  if(last&&typeof last==="object") for(const k in last) if(isC(last[k])) walk(last[k],[...p,k]); }; walk(j,[]); return j; };
const kind=e=>isC(e)?"[container]":e===null?"null":typeof e==="object"?"{"+Object.keys(e).filter(k=>k!=="flg"&&k!=="exArgs").slice(0,3).map(k=>/^(c|g)-\d+$/.test(k)?k[0]+"-N":["->","f()","->t->","CNT?","*","var","c","re","temp=","VAR=","VAR?","^->","^var","ci","list","origins","x()","s","b","#f","#n"].includes(k)?k:"name").join(",")+"}":typeof e==="string"?(e.startsWith("^")?"text":e):typeof e;
const diff=(a,b,p)=>{ if(isC(a)&&isC(b)){ for(let i=0;i<Math.max(a.length,b.length);i++){ if(i>=a.length||i>=b.length) return [p,"len",a[i]===undefined?"—":kind(a[i]),b[i]===undefined?"—":kind(b[i])]; const d=diff(a[i],b[i],[...p,i]); if(d) return d; } return; }
  if(a&&b&&typeof a==="object"&&typeof b==="object"&&!isC(a)&&!isC(b)){ const ka=Object.keys(a).sort(),kb=Object.keys(b).sort(); if(ka.join()!==kb.join()) return [p,"keys","{"+ka.filter(k=>!kb.includes(k)).map(k=>k.replace(/\d+/,"N")).slice(0,3)+"}","{"+kb.filter(k=>!ka.includes(k)).map(k=>k.replace(/\d+/,"N")).slice(0,3)+"}"]; for(const k of ka){const d=diff(a[k],b[k],[...p,k]); if(d) return d;} return; }
  if(a!==b) return [p,"val",kind(a),kind(b),JSON.stringify(a)?.slice(0,60),JSON.stringify(b)?.slice(0,60)]; };
let n=0,exact=0,shape=0; const bk={};
for(const c of cases.sort()){ const f=join(em,c,"out.json"); if(!existsSync(f)) continue; let r; try{r=JSON.parse(compileStory(readFileSync(join(root,c,"story.ink"),"utf8").replace(/^\uFEFF/,""),join(root,c),"story.ink").ToJson()).root;}catch{continue} const g=JSON.parse(readFileSync(f,"utf8")).root; n++;
  if(!diff(r,g,[])) exact++; const d=diff(norm(r),norm(g),[]); if(!d){shape++;continue} const k=d[1]+": inkjs "+d[2]+" | brink "+d[3]; (bk[k]??=[]).push(c+" @"+d[0].slice(-4).join(".")+(d[4]?" "+d[4]+" vs "+d[5]:"")); }
console.log(`exact ${exact} of ${n}, same shape ${shape}`); for(const [k,v] of Object.entries(bk).sort((a,b)=>b[1].length-a[1].length).slice(0,+(show??18))) console.log(String(v.length).padStart(4),k,"\n       e.g.",v.slice(0,2).join("  ;  ").slice(0,230));
