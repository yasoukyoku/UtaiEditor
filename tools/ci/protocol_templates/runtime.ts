type Field = {type:string;optional?:boolean;const?:unknown;choices?:unknown[];maxItems?:number};
type Def = {kind:string;fields?:Record<string,Field>;values?:string[];extensible?:boolean;variants?:string[]};
const definitions: Record<string,Def> = JSON.parse(SCHEMA_LITERAL) as Record<string,Def>;
export class WireError extends Error {readonly code = "IPC_FRAME_MALFORMED";}
function fail(message:string): never {throw new WireError("IPC_FRAME_MALFORMED: "+message);}
function object(v:unknown):Record<string,unknown> {if(v===null||typeof v!=="object"||Array.isArray(v))fail("expected object");return v as Record<string,unknown>;}
/** JSON.stringify would escape an unpaired surrogate, and the Rust decoder rejects that escape. */
function text(v:string):string {if(/\p{Surrogate}/u.test(v))fail("unpaired surrogate in a string");return v;}
/** The Rust decoder stops at 128 nested containers, counted from the message itself, and then cannot tell which request it
 *  was. This lower limit leaves room for the containers around the value. */
const MAX_JSON_DEPTH=100;
function jsonValue(v:unknown,depth=1):unknown {
  if(v===null||typeof v==="boolean")return v;
  if(typeof v==="string")return text(v);
  if(typeof v==="number"){if(!Number.isFinite(v)||(Number.isInteger(v)&&!Number.isSafeInteger(v)))fail("unsafe JSON number");return v;}
  if(depth>MAX_JSON_DEPTH)fail("a JSON value with more than "+MAX_JSON_DEPTH+" nested containers");
  if(Array.isArray(v))return v.map(x=>jsonValue(x,depth+1));
  return Object.fromEntries(Object.entries(object(v)).map(([k,x])=>[text(k),jsonValue(x,depth+1)]));
}
export function project(t:string,v:unknown):unknown {
  if(t.endsWith("[]")){if(!Array.isArray(v))fail("expected array");return v.map(x=>project(t.slice(0,-2),x));}
  if(t.startsWith("map:"))return Object.fromEntries(Object.entries(object(v)).map(([k,x])=>[text(k),project(t.slice(4),x)]));
  if(["string","decimal","runId"].includes(t)){
    if(typeof v!=="string")fail("expected string");
    if(t==="decimal"&&!/^[0-9]+$/.test(v))fail("expected decimal string");
    if(t==="runId"&&!/^[0-9a-f]{32}$/.test(v))fail("expected random run identifier");return text(v);
  }
  if(t==="bool"){if(typeof v!=="boolean")fail("expected boolean");return v;}
  if(["u8","u16","u32","i32","i64","u64"].includes(t)){
    const bits=Number(t.slice(1)), signed=t.startsWith("i");
    if(typeof v!=="number"||!Number.isSafeInteger(v)||v<(signed?-(2**(bits-1)):0)||v>2**(bits-(signed?1:0))-1)fail("integer outside width or safe JSON range");return v;
  }
  if(t==="f32"||t==="f64"){if(typeof v!=="number"||!Number.isFinite(v)||(Number.isInteger(v)&&!Number.isSafeInteger(v))||(t==="f32"&&Math.abs(v)>3.4028234663852886e38))fail("invalid number");return v;}
  if(t==="JsonValue")return jsonValue(v);
  if(t==="jsonMap"){object(v);return jsonValue(v);}
  const d=definitions[t];if(!d)fail("unknown type");
  if(d.kind==="enum"){if(typeof v!=="string"||(!d.extensible&&!d.values?.includes(v)))fail("closed enum");return text(v);}
  const input=object(v);
  if(d.kind==="union"){
    const matches=(d.variants??[]).filter(n=>Object.keys(definitions[n]?.fields??{}).some(k=>Object.hasOwn(input,k)));
    if(matches.length!==1)fail("ambiguous union");return project(matches[0]!,v);
  }
  const out:Record<string,unknown>={};
  for(const [k,f] of Object.entries(d.fields??{})){
    if(!Object.hasOwn(input,k)||input[k]===null||input[k]===undefined){if(f.optional)continue;fail("missing or null required field "+k);}
    const x=project(f.type,input[k]);
    if((Object.hasOwn(f,"const")&&x!==f.const)||(f.choices&&!f.choices.includes(x))||(f.maxItems!==undefined&&(x as unknown[]).length>f.maxItems))fail("field constraint "+k);
    out[k]=x;
  }
  return out;
}
export function decode(t:string,data:string):unknown {try{return project(t,JSON.parse(data) as unknown);}catch(e){if(e instanceof WireError)throw e;return fail("invalid JSON");}}
export function encode(t:string,value:unknown):string {return JSON.stringify(project(t,value));}
