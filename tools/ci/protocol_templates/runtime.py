from __future__ import annotations
import json
import math
import re

DEFINITIONS = json.loads(SCHEMA_LITERAL)
SAFE_INTEGER = 2**53-1
# The Rust decoder stops at 128 nested containers, counted from the message itself. This leaves room for the outer ones.
MAX_JSON_DEPTH = 100

class WireError(ValueError):
    code = 'IPC_FRAME_MALFORMED'

def error(detail):
    raise WireError(WireError.code + ': ' + detail)

def text(v):
    # json.loads accepts an escaped unpaired surrogate, which the Rust decoder rejects.
    if any('\ud800'<=c<='\udfff' for c in v): error('unpaired surrogate in a string')
    return v

def json_value(v, depth=1):
    if v is None or type(v) is bool: return v
    if type(v) is str: return text(v)
    if type(v) is int:
        if not -SAFE_INTEGER <= v <= SAFE_INTEGER: error('integer outside safe JSON range')
        return v
    if type(v) is float:
        if not math.isfinite(v) or (v.is_integer() and abs(v)>SAFE_INTEGER): error('nonfinite or unsafe number')
        return v
    if depth > MAX_JSON_DEPTH: error(f'a JSON value with more than {MAX_JSON_DEPTH} nested containers')
    if isinstance(v,list): return [json_value(x,depth+1) for x in v]
    if isinstance(v,dict) and all(isinstance(k,str) for k in v): return {text(k):json_value(x,depth+1) for k,x in v.items()}
    error('invalid JSON value')

def project(t, v):
    """Return canonical wire data and recursively count ignored object fields."""
    if t.endswith('[]'):
        if not isinstance(v,list): error('expected array')
        pairs=[project(t[:-2],x) for x in v]
        return [x for x,_ in pairs],sum(n for _,n in pairs)
    if t.startswith('map:'):
        if not isinstance(v,dict) or not all(isinstance(k,str) for k in v): error('expected map')
        pairs={text(k):project(t[4:],x) for k,x in v.items()}
        return {k:x for k,(x,_) in pairs.items()},sum(n for _,n in pairs.values())
    if t in ('string','decimal','runId'):
        if not isinstance(v,str): error('expected string')
        if t=='decimal' and not re.fullmatch('[0-9]+',v): error('expected unsigned decimal string')
        if t=='runId' and not re.fullmatch('[0-9a-f]{32}',v): error('expected random run identifier')
        return text(v),0
    if t=='bool':
        if type(v) is not bool: error('expected boolean')
        return v,0
    if t in ('u8','u16','u32','i32','u64','i64'):
        bits=int(t[1:]); lo=0 if t[0]=='u' else -2**(bits-1); hi=2**(bits-(t[0]=='i'))-1
        if type(v) is not int or not max(lo,-SAFE_INTEGER)<=v<=min(hi,SAFE_INTEGER): error('integer outside width or safe JSON range')
        return v,0
    if t in ('f32','f64'):
        if type(v) not in (int,float) or not math.isfinite(v) or (float(v).is_integer() and abs(v)>SAFE_INTEGER) or (t=='f32' and abs(v)>3.4028234663852886e38): error('invalid number')
        return v,0
    if t=='JsonValue': return json_value(v),0
    if t=='jsonMap':
        if not isinstance(v,dict): error('expected JSON object')
        return json_value(v),0
    d=DEFINITIONS[t]
    if d['kind']=='enum':
        if not isinstance(v,str) or not d.get('extensible') and v not in d['values']: error('unknown closed enum value')
        return text(v),0
    if not isinstance(v,dict): error('required object is null or missing')
    if d['kind']=='union':
        matches=[x for x in d['variants'] if next(iter(DEFINITIONS[x]['fields'])) in v]
        if len(matches)!=1: error('ambiguous union')
        return project(matches[0],v)
    out={}; ignored=len(v.keys()-d['fields'].keys())
    for k,f in d['fields'].items():
        if k not in v or v[k] is None:
            if f.get('optional'): continue
            error('missing or null required field '+k)
        x,n=project(f['type'],v[k]);ignored+=n
        if 'const' in f and x!=f['const'] or 'choices' in f and x not in f['choices'] or 'maxItems' in f and len(x)>f['maxItems']: error('field constraint '+k)
        out[k]=x
    return out,ignored

def decode(t, data):
    try: value=json.loads(data, parse_constant=lambda _: error('nonfinite JSON'))
    except (ValueError,UnicodeError) as exc: error(str(exc))
    return project(t,value)[0]

def encode(t, value):
    return json.dumps(project(t,value)[0],separators=(',',':'),ensure_ascii=True,allow_nan=False).encode('utf-8')
