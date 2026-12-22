import fs from 'node:fs'
const {rels,ways,nodes}=JSON.parse(fs.readFileSync(0))
const BBOX=[71.188,50.828,71.815,51.381]
const inb=c=>c&&c[0]>=BBOX[0]&&c[0]<=BBOX[2]&&c[1]>=BBOX[1]&&c[1]<=BBOX[3]
const cnt={in_area:0,used:0,by_kind:{},by_via:{node:0,way:0},skipped:{except_car:0,conditional_only:0,other_vehicle_only:0},has_conditional_tag:0,malformed:0,malformed_ids:{},cannot_happen:0,cannot_happen_by_reason:{}}
const inc=(o,k)=>o[k]=(o[k]??0)+1
const DRIVE=/^(motorway|trunk|primary|secondary|tertiary|unclassified|residential|living_street|service|road)(_link)?$/
const no=v=>['no','private'].includes(v)
const drivable=t=>DRIVE.test(t.highway??'')&&!no(t.motorcar??t.motor_vehicle??t.vehicle??t.access)
const dir=t=>{const o=t['oneway:motorcar']??t['oneway:motor_vehicle']??t.oneway;if(o=='-1'||o=='reverse')return -1;if(['yes','true','1'].includes(o))return 1;if(o=='no')return 0;return /^(roundabout|circular)$/.test(t.junction)||/^motorway/.test(t.highway)?1:0}
// neighbours of node v along way w: [node, canArrive (nb->v), canLeave (v->nb), index of v, step]
const nbs=(w,v)=>{const d=dir(w.t),r=[];w.n.forEach((n,i)=>{if(n!=v)return
  if(i)r.push({n:w.n[i-1],in:d>=0,out:d<=0,i,s:-1});if(i<w.n.length-1)r.push({n:w.n[i+1],in:d<=0,out:d>=0,i,s:1})});return r}
const at=new Map;for(const w of Object.values(ways))for(const n of new Set(w.n))(at.get(n)??at.set(n,[]).get(n)).push(w)
const m=(a,b)=>Math.hypot((a[0]-b[0])*111320*Math.cos(a[1]*Math.PI/180),(a[1]-b[1])*111320)
const C=c=>c.map(x=>+x.toFixed(7))
const walk=(w,nb,len)=>{let i=nb.i,p=nodes[w.n[i]];while(i+nb.s>=0&&i+nb.s<w.n.length){const q=nodes[w.n[i+nb.s]],d=m(p,q);if(d>=len)return C([p[0]+(q[0]-p[0])*len/d,p[1]+(q[1]-p[1])*len/d]);len-=d;p=q;i+=nb.s}return C(p)}
const out=[]
for(const r of rels){
  const g=x=>r.m.filter(k=>k[2]==x),F=g('from'),T=g('to'),V=g('via')
  if(!r.m.some(([t,id])=>t=='n'?inb(nodes[id]):t=='w'&&ways[id]?.n.some(n=>inb(nodes[n]))))continue
  cnt.in_area++
  const t=r.tags
  if(Object.keys(t).some(k=>/^restriction.*:conditional$/.test(k)))cnt.has_conditional_tag++
  if((t.except??'').split(/[;,]/).some(x=>['motorcar','motor_vehicle'].includes(x.trim()))){cnt.skipped.except_car++;continue}
  const kind=t['restriction:motorcar']??t['restriction:motor_vehicle']??t.restriction
  if(!kind){inc(cnt.skipped,Object.keys(t).some(k=>k.endsWith(':conditional'))?'conditional_only':'other_vehicle_only');continue}
  const bad=why=>{cnt.malformed++;(cnt.malformed_ids[why]??=[]).push(r.id)}
  if(!/^(no|only)_/.test(kind)){bad('unknown kind '+kind);continue}
  if(F.length!=1||T.length!=1||!V.length||(V[0][0]=='n'&&V.length>1)){bad('member count');continue} // none in this extract
  const f=ways[F[0][1]],to=ways[T[0][1]]
  if(!f||!to||V.some(v=>v[0]=='w'?!ways[v[1]]:!nodes[v[1]])){bad('missing member');continue}
  let chain
  if(V[0][0]=='n')chain=[V[0][1]]
  else{ // orient the via ways from the from way to the to way
    chain=null
    for(const start of f.n){let c=[start],ok=true
      for(const v of V){const n=ways[v[1]].n,l=c.at(-1);if(n[0]==l)c.push(...n.slice(1));else if(n.at(-1)==l)c.push(...n.toReversed().slice(1));else{ok=false;break}}
      if(ok&&to.n.includes(c.at(-1))){chain=c;break}}
    if(!chain){bad('via ways do not connect');continue}
    if(kind.startsWith('only_'))throw Error('only_* with via way: not supported by the checker '+r.id)
  }
  const a=nbs(f,chain[0]),b=nbs(to,chain.at(-1))
  if(!a.length){bad('via not on from way');continue}
  if(!b.length){bad('via not on to way');continue}
  if(a.length>1||b.length>1)inc(cnt,'way_passes_through_via')
  const o={id:r.id,kind,from:F[0][1],to:T[0][1],via:V[0][0]=='n'?V[0][1]:V.map(v=>v[1]),v:chain.map(n=>C(nodes[n])),f:a.map(x=>C(nodes[x.n])),t:b.map(x=>C(nodes[x.n]))}
  // other legal car exits at the last via node
  const last=chain.at(-1),skip=new Set([...a,...b].map(x=>x.n))
  if(chain.length==1){const x=[...new Set((at.get(last)??[]).filter(w=>drivable(w.t)).flatMap(w=>nbs(w,last)).filter(q=>q.out&&!skip.has(q.n)).map(q=>q.n))];if(x.length)o.x=x.map(n=>C(nodes[n]))}
  o.s=walk(f,a[0],60);o.e=walk(to,b[0],60)
  const why=!drivable(f.t)||!drivable(to.t)?'from or to way closed to cars':!a.some(x=>x.in)?'from way is oneway away from via':!b.some(x=>x.out)?'to way is oneway towards via':null
  if(why){o.dead=why;cnt.cannot_happen++;inc(cnt.cannot_happen_by_reason,why+' ('+kind.split('_')[0]+'_*)')}
  cnt.used++;inc(cnt.by_kind,kind);inc(cnt.by_via,V[0][0]=='n'?'node':'way')
  out.push(o)
}
const legend={about:'Turn restrictions for cars, from OpenStreetMap (© OpenStreetMap contributors, ODbL), kazakhstan.osm.pbf. Coordinates are [lon,lat].',
 from:'way id',to:'way id',via:'node id, or list of way ids',v:'via node, or every node of the via ways in driving order',f:'node(s) next to via on the from way',t:'node(s) next to via on the to way; for only_* the only allowed next node',x:'other nodes a car may legally leave via towards, ignoring restrictions',s:'point up to 60 m back on the from way',e:'point up to 60 m along the to way',dead:'why oneway or access rules already make from-via-to impossible'}
fs.writeFileSync(process.argv[2],`{"legend":${JSON.stringify(legend)},\n"bbox":${JSON.stringify(BBOX)},\n"counts":${JSON.stringify(cnt)},\n"restrictions":[\n${out.map(o=>JSON.stringify(o)).join(',\n')}\n]}\n`)
console.log(cnt)
// static judgeability
let close=0,sharp=0;for(const o of out){if(Math.min(...o.f.map(p=>m(p,o.v[0])),...o.t.map(p=>m(p,o.v.at(-1))))<2.5)close++}
console.log({close})
