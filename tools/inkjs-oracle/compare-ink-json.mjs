// PROTOTYPE: play one story from brink's ink JSON and from inkjs's own, and compare.
// node compare-ink-json.mjs <emitted root> <story root> <story dir>   (see compare-ink-json.sh)
import { Explorer, compileStory } from "./explorer.mjs";
import { createRequire } from "node:module"; const require = createRequire(import.meta.url);
const { Story } = require("inkjs/engine/Story");
import { readFileSync, existsSync, readdirSync, writeFileSync } from "node:fs"; import { join } from "node:path";
const [,, em, corpus] = process.argv; const si=0,sn=1;
const cases=[process.argv[4]];
const cfg={maxEpisodes:40,maxDepth:6,maxStepsPerEpisode:2000};
const strip=(eps,full)=>eps.map(e=>({p:e.choice_path,o:typeof e.outcome==="string"?e.outcome:(e.outcome.Error?"Error":e.outcome),s:e.steps.map(s=>({t:s.text,g:s.tags,o:s.outcome,v:s.variable_changes,...(full?{c:s.visit_changes}:{})}))}));
const res=[];
for(const [i,c] of cases.entries()){ if(i%sn!==si) continue; let r={c};
  try{
    const src=readFileSync(join(corpus,c,"story.ink"),"utf8").replace(/^\uFEFF/,""); let ref;
    try{ const rs=new Story(compileStory(src,join(corpus,c),"story.ink").ToJson()); rs.allowExternalFunctionFallbacks=true; ref=new Explorer(rs,cfg).explore(); }catch(e){ r.k="ref-fail"; res.push(r); continue; }
    const f=join(em,c,"out.json");
    if(!existsSync(f)){ r.k=existsSync(join(em,c,"unsupported.txt"))?"unsupported":existsSync(join(em,c,"panic.txt"))?"panic":"brink-compile-err"; r.d=["unsupported.txt","panic.txt","err.txt"].map(n=>join(em,c,n)).filter(existsSync).map(p=>readFileSync(p,"utf8").slice(0,300))[0]; res.push(r); continue; }
    let got; try{ const s=new Story(readFileSync(f,"utf8")); s.allowExternalFunctionFallbacks=true; got=new Explorer(s,cfg).explore(); }catch(e){ r.k="load-fail"; r.d=String(e.message).slice(0,200); res.push(r); continue; }
    const a=JSON.stringify(strip(ref)),b=JSON.stringify(strip(got)); r.k=a===b?"match":"mismatch"; r.n=ref.length;
    if(r.k==="mismatch"){ const er=got.find(e=>e.outcome.Error); r.d=er?("ERR "+er.outcome.Error).slice(0,200):"diff"; const ra=strip(ref),rb=strip(got); outer: for(let x=0;x<ra.length;x++){ if(JSON.stringify(ra[x])!==JSON.stringify(rb[x])){ const sa=ra[x].s,sb=rb[x]?.s??[]; for(let y=0;y<=sa.length;y++) if(JSON.stringify(sa[y])!==JSON.stringify(sb[y])){ r.x=[JSON.stringify(sa[y])?.slice(0,220),JSON.stringify(sb[y])?.slice(0,220)]; break outer;} break; } } }
    else r.visits=JSON.stringify(strip(ref,true))===JSON.stringify(strip(got,true));
  }catch(e){ r.k="harness-err"; r.d=String(e.message).slice(0,200); }
  res.push(r); }
process.stdout.write(JSON.stringify(res[0]));
