"""Validate and generate the single-source protocol (Python 3.12+, standard library).
SPDX-License-Identifier: MIT OR Apache-2.0
"""
from __future__ import annotations
import argparse
import copy
import json
from pathlib import Path
import re
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
import protocol_clock

ROOT = Path(__file__).resolve().parents[2]
META = {'candidate', 'note'}
PRIMITIVES = {'string', 'decimal', 'runId', 'bool', 'u8', 'u16', 'u32', 'i32', 'i64', 'u64', 'f32', 'f64', 'jsonMap', 'JsonValue'}
NUMBERS = {'u8', 'u16', 'u32', 'i32', 'i64', 'u64', 'f32', 'f64', 'number'}
SIZES = dict(ascii4=4, u8=1, u16=2, u32=4, i32=4, i64=8, f32=4, f64=8)
IDENT = re.compile(r'^[A-Z][A-Za-z0-9]*$')
FIELD = re.compile(r'^[a-z][A-Za-z0-9]*$')
INTERNAL = re.compile(r'\bW' + r'P-\w+|\b[GRCP]\d+[a-z]?\b|\bD-\d+|\b(?:DP|HO|DEC) L\d+|K/|SK-\w+')
CJK = re.compile('[\u3040-\u30ff\u3400-\u9fff\U00020000-\U0003134f]')

def fail(message):
    raise ValueError(message)

def keys(d, allowed, required, path):
    if not isinstance(d, dict): fail(path + ': expected object')
    if set(d) - set(allowed) - META: fail(path + ': unknown keys: ' + ', '.join(sorted(set(d) - set(allowed) - META)))
    if set(required) - set(d): fail(path + ': missing keys: ' + ', '.join(sorted(set(required) - set(d))))

def unique(pairs):
    d = {}
    for k,v in pairs:
        if k in d: fail('duplicate JSON key: '+k)
        d[k] = v
    return d

def load(path):
    return json.loads(path.read_text(encoding='utf-8'), object_pairs_hook=unique)

def walk(value, path='$'):
    if isinstance(value, dict):
        yield path, value
        for k,v in value.items(): yield from walk(v, path+'.'+k)
    elif isinstance(value, list):
        for i,v in enumerate(value): yield from walk(v, path+f'[{i}]')

def candidates(s):
    return [(p,d['note']) for p,d in walk(s) if d.get('candidate')]

def validate(s):
    keys(s, {'spdx','schemaVersion','integerWire','types','methods','errors','layouts','constants','notes','apis'},
         {'spdx','schemaVersion','integerWire','types','methods','errors','layouts','constants','notes','apis'}, '$')
    if s['spdx'] != 'MIT OR Apache-2.0' or type(s['schemaVersion']) is not int or s['schemaVersion'] != 1 or s['integerWire'] != 'safeNumber': fail('unsupported schema metadata')
    for name in ('types','constants','apis'):
        if not isinstance(s[name],dict): fail(name+': expected an object')
    for name in ('methods','layouts','notes'):
        if not isinstance(s[name],list): fail(name+': expected an array')
    for p,d in walk(s):
        if 'candidate' in d and type(d['candidate']) is not bool: fail(p+': candidate must be boolean')
        if d.get('candidate') and not d.get('note'): fail(p+': candidate requires an English note')
        if 'note' in d:
            n = d['note']
            if not isinstance(n,str) or not n.strip() or not re.search('[A-Za-z]',n) or CJK.search(n) or INTERNAL.search(n): fail(p+': note must be English and contain no internal identifiers')
    types = s['types']
    if not isinstance(types,dict): fail('types must be an object')
    def typ(ty, path):
        if not isinstance(ty,str): fail(path+': type must be a string')
        if ty.endswith('[]'):
            if ty[:-2] in NUMBERS: fail(path+': numeric/sample arrays outside the clock are forbidden')
            if ty[:-2].endswith('[]') or ty[:-2].startswith('map:'): fail(path+': nested container expressions are unsupported; name an object wrapper')
            return typ(ty[:-2],path)
        if ty.startswith('map:'):
            if ty[4:].endswith('[]') or ty[4:].startswith('map:'): fail(path+': nested container expressions are unsupported; name an object wrapper')
            return typ(ty[4:],path)
        if ty not in PRIMITIVES and ty not in types: fail(path+': unsupported type '+ty)
    for n,d in types.items():
        if not IDENT.fullmatch(n) or n in PRIMITIVES: fail('invalid or reserved type name: '+n)
        if not isinstance(d,dict): fail(n+': expected a type definition object')
        kind = d.get('kind')
        if kind == 'object':
            keys(d, {'kind','fields'}, {'kind','fields'},n)
            if not isinstance(d['fields'],dict): fail(n+': fields must be an object')
            emitted = set()
            for k,f in d['fields'].items():
                if not FIELD.fullmatch(k): fail(n+': invalid camelCase field '+k)
                if snake(k) in emitted: fail(n+': ambiguous Rust field name '+k)
                emitted.add(snake(k))
                keys(f, {'type','optional','const','choices','maxItems'}, {'type'},n+'.'+k)
                typ(f['type'],n+'.'+k)
                if 'optional' in f and type(f['optional']) is not bool: fail(n+'.'+k+': optional must be boolean')
                if 'const' in f and ('choices' in f or f.get('optional')): fail(n+'.'+k+': ambiguous const')
                if 'maxItems' in f and (type(f['maxItems']) is not int or f['maxItems'] < 0 or not f['type'].endswith('[]')): fail(n+'.'+k+': invalid maxItems')
                if 'choices' in f and (not isinstance(f['choices'],list) or not f['choices'] or len({json.dumps(x) for x in f['choices']}) != len(f['choices'])): fail(n+'.'+k+': invalid choices')
                for v in ([f['const']] if 'const' in f else f.get('choices',[])):
                    ty=f['type']
                    if ty not in {'string','bool'} | NUMBERS: fail(n+'.'+k+': constraints require a primitive scalar')
                    if ty=='string' and not isinstance(v,str) or ty=='bool' and type(v) is not bool or ty in NUMBERS and (type(v) is not int or not -(2**53-1)<=v<=2**53-1): fail(n+'.'+k+': invalid scalar constraint')
        elif kind == 'enum':
            keys(d, {'kind','values','extensible','annotations'}, {'kind','values'},n)
            vals=d['values']
            if not isinstance(vals,list) or not vals or any(not isinstance(v,str) or not re.fullmatch('[A-Za-z][A-Za-z0-9]*',v) for v in vals) or len(set(vals))!=len(vals): fail(n+': duplicate or invalid enum value')
            if len({v.lower() for v in vals}) != len(vals): fail(n+': ambiguous enum variants')
            if 'extensible' in d and type(d['extensible']) is not bool: fail(n+': extensible must be boolean')
            if not isinstance(d.get('annotations',{}),dict): fail(n+': annotations must be an object')
            for v,a in d.get('annotations',{}).items():
                if v not in vals: fail(n+': annotation for unknown value')
                keys(a,set(),set(),n+'.'+v)
        elif kind == 'union':
            keys(d,{'kind','variants'},{'kind','variants'},n)
            vs=d['variants']
            if not isinstance(vs,list) or len(vs)<2 or len(set(vs))!=len(vs): fail(n+': duplicate or insufficient union variants')
            names=set()
            for v in vs:
                if v not in types or types[v].get('kind')!='object': fail(n+': union variants must be objects')
                fs=types[v]['fields']
                if len(fs)!=1 or any(f.get('optional') for f in fs.values()) or names.intersection(fs): fail(n+': ambiguous union; use distinct required singleton keys')
                names.update(fs)
        else: fail(n+': unsupported construct '+str(kind))
    # Cycles would make finite owned Rust types or terminating validation ambiguous.
    def refs(ty):
        while ty.endswith('[]'): ty=ty[:-2]
        while ty.startswith('map:'): ty=ty[4:]
        return [ty] if ty in types else []
    def visit(n, stack):
        if n in stack: fail('recursive definitions are unsupported: '+n)
        if len(stack)>128: fail('type nesting exceeds supported depth')
        d=types[n]
        children=d.get('variants',[]) + [x for f in d.get('fields',{}).values() for x in refs(f['type'])]
        for child in children: visit(child,stack|{n})
    for n in types: visit(n,set())
    names=set(); markers=set()
    for m in s['methods']:
        keys(m,{'name','params','result','notification','route','diagnostic'},{'name','params','result','notification','route','diagnostic'},'method')
        n=m['name']
        marker=''.join(x.title() for x in n.split('.'))
        if not re.fullmatch(r'[a-z][A-Za-z0-9]*\.[a-z][A-Za-z0-9]*',n) or n in names or marker in markers: fail('duplicate or ambiguous method: '+n)
        names.add(n); markers.add(marker)
        if m['params'] not in types or types[m['params']]['kind']!='object': fail(n+': params must name an object')
        if type(m['notification']) is not bool or m['notification'] != (m['result'] is None): fail(n+': ambiguous request/notification')
        if m['result'] is not None and m['result'] not in types: fail(n+': unknown result')
        if type(m['diagnostic']) is not bool or not isinstance(m['route'],str) or not m['route']: fail(n+': invalid route or diagnostic')
    if len(s['layouts']) != 1: fail('exactly one clock layout is supported')
    lay=s['layouts'][0]
    keys(lay,{'kind','name','byteOrder','recordBytes','fields','crc','states','flags','holdReasons'}, {'kind','name','byteOrder','recordBytes','fields','crc','states','flags','holdReasons'},'layout')
    if lay['kind']!='binaryLayout' or lay['name']!='ClockRecord' or lay['byteOrder']!='little' or lay['recordBytes']!=128: fail('unsupported clock layout metadata')
    off=0; seen=set()
    for f in lay['fields']:
        keys(f,{'name','type','offset','bytes','const'},{'name','type','offset','bytes'},'clock field')
        if f['name'] in seen: fail('duplicate layout field: '+f['name'])
        if not isinstance(f['name'],str) or not FIELD.fullmatch(f['name']): fail('invalid clock field name')
        seen.add(f['name'])
        if f['type'] not in SIZES or f['bytes']!=SIZES[f['type']]: fail('unsupported layout type or wrong size')
        if type(f['offset']) is not int or type(f['bytes']) is not int: fail('clock offsets and sizes must be integers')
        if 'const' in f:
            v=f['const'];ty=f['type']
            if ty=='ascii4':
                if not isinstance(v,str) or len(v)!=4 or not v.isascii() or not v.isalnum(): fail('ascii4 constants must be four ASCII alphanumeric characters')
            elif ty in {'f32','f64'}:
                if type(v) not in (float,int) or not -(2**53-1)<=v<=2**53-1: fail('unsupported floating layout constant')
            elif type(v) is not int or not (0 if ty.startswith('u') else -(2**(int(ty[1:])-1)))<=v<2**(int(ty[1:])-(ty.startswith('i'))): fail('layout constant is outside storage width')
        if f['bytes']==8 and f['offset']%8: fail('misaligned 8-byte clock field: '+f['name'])
        if f['offset']!=off: fail('noncontiguous clock field: '+f['name'])
        off+=f['bytes']
    if off!=lay['recordBytes']: fail('layout sizes do not sum to record size')
    keys(lay['crc'],{'polynomial','initial','finalXor','ranges'},{'polynomial','initial','finalXor','ranges'},'crc')
    if (lay['crc']['polynomial'],lay['crc']['initial'],lay['crc']['finalXor'])!=(0xedb88320,0xffffffff,0xffffffff): fail('unsupported CRC parameters')
    for a,b in lay['crc']['ranges']:
        if not 0<=a<b<=off: fail('CRC range outside record')
    for group in ('states','flags','holdReasons'):
        if any(not FIELD.fullmatch(k) or type(v) is not int or v<0 or v>65535 for k,v in lay[group].items()): fail('invalid layout value table')
    keys(s['errors'],{'application','standard','mapping','protocol'},{'application','standard','mapping','protocol'},'errors')
    if not isinstance(s['errors']['protocol'],list) or len(set(s['errors']['protocol']))!=len(s['errors']['protocol']) or any(not isinstance(c,str) or not re.fullmatch('[A-Z]+(?:_[A-Z]+)+',c) for c in s['errors']['protocol']): fail('protocol errors must be unique string code names')
    keys(s['errors']['application'],{'value'},{'value'},'application')
    app=s['errors']['application']['value']
    if type(app) is not int or not -(2**31)<=app<2**31 or -32768<=app<=-32000: fail('application error code must be outside reserved interval')
    standard=dict(parseError=-32700,invalidRequest=-32600,methodNotFound=-32601,invalidParams=-32602,internalError=-32603)
    if s['errors']['standard']!=standard: fail('unsupported standard error codes')
    keys(s['errors']['mapping'],{'message','data'},{'message','data'},'mapping')
    if s['errors']['mapping']['message']!='englishDetail' or s['errors']['mapping']['data']!='ErrorObject': fail('unsupported error mapping')
    for n,d in s['constants'].items():
        if not FIELD.fullmatch(n): fail('invalid constant name')
        keys(d,{'value'},{'value'},n)
        if not isinstance(d['value'],str) and (type(d['value']) is not int or not 0<=d['value']<=2**53-1): fail('unsupported constant value')
    for d in s['notes']: keys(d,{'name'},{'name'},'notes')
    apis={'ShellBridge':('shellBridge',{}),'ClockReader':('clockReader',{}),'QpcMapper':('qpcMapper',{'syncMethod':('Empty','QpcSync')}),'WindowBridge':('windowBridge',{'openMethod':('WindowOpen','WindowOpened')}),'AuditionBridge':('auditionBridge',{'startMethod':('AuditionStart','Started'),'stopMethod':('VoiceOwner',None)}),'DiagBridge':('diagBridge',{'injectMethod':('DiagInject','Armed')})}
    if set(s['apis'])!=set(apis): fail('unsupported bridge interface set')
    for n,(kind,refs) in apis.items():
        d=s['apis'][n];keys(d,{'kind'}|set(refs),{'kind'}|set(refs),'api '+n)
        methods={m['name']:m for m in s['methods']}
        if d['kind']!=kind or any(d[k] not in methods or (methods[d[k]]['params'],methods[d[k]]['result'])!=signature for k,signature in refs.items()): fail('unsupported bridge definition '+n)
    # The clock codec has explicitly supported sentinel fields, not arbitrary executable expressions.
    required={'magic':('ascii4',0,'UTCK'),'layoutVersion':('u16',4,1),'recordBytes':('u16',6,128),'seqBegin':('u32',8,None),'crc32':('u32',120,None),'seqEnd':('u32',124,None),'reserved':('u32',116,0)}
    by={f['name']:f for f in lay['fields']}
    for n,(ty,offset,val) in required.items():
        f=by.get(n,{})
        if (f.get('type'),f.get('offset'),f.get('const'))!=(ty,offset,val): fail('unsupported clock sentinel: '+n)
    if lay['crc']['ranges']!=[[0,8],[12,120]]: fail('CRC must cover header and payload, excluding sequence and checksum fields')

def snake(s): return re.sub(r'(?<!^)(?=[A-Z])','_',s).lower()
def const(s): return snake(s.replace('.','_')).upper()
def marker(s): return ''.join(p[0].upper()+p[1:] for p in s.split('.'))+'Method'
def rust_field(s): return 'r#'+s if s in {'type','loop','ref','self','match','in','fn','mod','use','impl','move','async','await'} else s
def rt(t):
    if t.endswith('[]'): return 'Vec<'+rt(t[:-2])+'>'
    if t.startswith('map:'): return 'std::collections::BTreeMap<String, '+rt(t[4:])+'>'
    return {'string':'String','decimal':'String','runId':'String','jsonMap':'std::collections::BTreeMap<String, serde_json::Value>','JsonValue':'serde_json::Value'}.get(t,t)
def tt(t):
    if t.endswith('[]'): return 'Array<'+tt(t[:-2])+'>'
    if t.startswith('map:'): return 'Record<string, '+tt(t[4:])+'>'
    return {**{n:'number' for n in NUMBERS},'decimal':'string','runId':'string','bool':'boolean','jsonMap':'Record<string, JsonValue>'}.get(t,t)
def pt(t):
    if t.endswith('[]'): return 'list['+pt(t[:-2])+']'
    if t.startswith('map:'): return 'dict[str, '+pt(t[4:])+']'
    return {**{n:('float' if n in {'f32','f64'} else 'int') for n in NUMBERS},'decimal':'str','runId':'str','string':'str','jsonMap':'dict[str, JsonValue]'}.get(t,t)
def header(lang, source='protocol/schema/protocol.json'):
    p='#' if lang=='py' else '//'
    return f'{p} Generated from {source} by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.\n{p} SPDX-License-Identifier: MIT OR Apache-2.0\n'
def comment(d,p): return p+' Candidate: '+d['note']+'\n' if d.get('candidate') else ''

def generate(s, root):
    out={}
    r=header('rs')+'use serde::{Deserialize, Serialize};\n'
    ts=header('ts')+'export type JsonValue = null | boolean | number | string | JsonValue[] | {[key:string]: JsonValue};\n'
    py=header('py')+'from __future__ import annotations\nfrom typing import Literal, NotRequired, TypedDict\ntype JsonValue = None | bool | int | float | str | list[JsonValue] | dict[str, JsonValue]\n'
    for n,d in s['types'].items():
        r+=comment(d,'///'); ts+=comment(d,'//'); py+=comment(d,'#')
        if d['kind']=='object':
            r+=f'#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]\npub struct {n} {{\n'
            ts+=f'export interface {n} {{\n'; py+=f'class {n}(TypedDict):\n'
            if not d['fields']: py+='    pass\n'
            for k,f in d['fields'].items():
                ty=f['type']; opt=f.get('optional',False)
                r+=comment(f,'///');ts+=comment(f,'  //');py+=comment(f,'    #')
                attrs=[f'rename = "{k}"']
                if opt: attrs+=['default','skip_serializing_if = "Option::is_none"']
                if ty in {'u64','i64'}: attrs+=[f'with = "safe_{ty}'+('_option' if opt else '')+'"']
                r+='#[serde('+', '.join(attrs)+')]\n'+f'pub {rust_field(snake(k))}: '+('Option<'+rt(ty)+'>' if opt else rt(ty))+',\n'
                ts+=f'  {k}{"?" if opt else ""}: {tt(ty)};\n'
                py+=f'    {k}: '+('NotRequired['+pt(ty)+']' if opt else pt(ty))+'\n'
            r+='}\n';ts+='}\n'
        elif d['kind']=='enum':
            if d.get('extensible'):
                r+=f'#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]\n#[serde(transparent)]\npub struct {n}(pub String);\nimpl {n} {{\n'
                for v in d['values']: r+=f'pub const {const(v)}: &\'static str = "{v}";\n'
                r+='}\n'
            else:
                r+=f'#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]\npub enum {n} {{\n'
                for v in d['values']: r+=comment(d.get('annotations',{}).get(v,{}),'///')+f'#[serde(rename = "{v}")]\n{v[0].upper()+v[1:]},\n'
                r+='}\n'
            ts+=f'export type {n} = '+' | '.join(json.dumps(v) for v in d['values'])+(' | (string & {})' if d.get('extensible') else '')+';\n'
            py+=f'{n} = Literal['+', '.join(repr(v) for v in d['values'])+']'+(' | str' if d.get('extensible') else '')+'\n'
        else:
            r+=f'#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]\n#[serde(untagged)]\npub enum {n} {{\n'
            for v in d['variants']: r+=f'{v}({v}),\n'
            r+='}\n';ts+=f'export type {n} = '+' | '.join(d['variants'])+';\n';py+=f'{n} = '+' | '.join(d['variants'])+'\n'
    for ty in ('i64','u64'):
        for opt in (False,True):
            if not any(f['type']==ty and f.get('optional',False)==opt for d in s['types'].values() for f in d.get('fields',{}).values()): continue
            name='safe_'+ty+('_option' if opt else '')
            rustty=f'Option<{ty}>' if opt else ty
            check='v.is_some_and(|n| !valid(n))' if opt else '!valid(*v)'
            valid_expr='(-9007199254740991..=9007199254740991).contains(&n)' if ty=='i64' else 'n <= 9007199254740991'
            r+=f'''mod {name} {{
use serde::{{Deserialize, Deserializer, Serialize, Serializer}};
fn valid(n:{ty})->bool {{ {valid_expr} }}
pub fn serialize<S:Serializer>(v:&{rustty},s:S)->Result<S::Ok,S::Error>{{
if {check} {{return Err(serde::ser::Error::custom("IPC_FRAME_MALFORMED: integer outside safe JSON range"));}} v.serialize(s) }}
pub fn deserialize<'de,D:Deserializer<'de>>(d:D)->Result<{rustty},D::Error>{{
let v=<{rustty}>::deserialize(d)?;
if {check.replace('*v','v')} {{return Err(serde::de::Error::custom("IPC_FRAME_MALFORMED: integer outside safe JSON range"));}} Ok(v) }}
}}
'''
    out['crates/utai-protocol/src/generated/types.rs']=r
    out['ui/src/generated/protocol/types.ts']=ts
    out['protocol/generated/python/utai_protocol/types.py']=py
    r=header('rs')+'use super::types::*;\nuse serde::{Serialize, de::DeserializeOwned};\npub trait Method { type Params: Serialize + DeserializeOwned; type Result: Serialize + DeserializeOwned; const NAME: &\'static str; const NOTIFICATION: bool; }\n'
    ts=header('ts')+'import type * as T from "./types.js";\ninterface Definitions {\n'
    py=header('py')+'from . import types as T\n'
    entries=[]
    for m in s['methods']:
        n=const(m['name']); mk=marker(m['name']); result=m['result'] or '()'
        r+=comment(m,'///')+f'pub const {n}: &str = "{m["name"]}";\npub struct {mk};\nimpl Method for {mk} {{ type Params={m["params"]}; type Result={result}; const NAME:&\'static str={n}; const NOTIFICATION:bool={str(m["notification"]).lower()}; }}\n'
        ts+=comment(m,'  //')+f'"{m["name"]}": {{params:T.{m["params"]}; result:'+('T.'+m['result'] if m['result'] else 'void')+f'; notification:{str(m["notification"]).lower()}'+'};\n'
        py+=comment(m,'#')+f'{n} = "{m["name"]}"\n'
        entries.append(f'({n}, "{m["params"]}", '+('Some("'+m['result']+'")' if m['result'] else 'None')+')')
    r+='pub const METHOD_TABLE: &[(&str,&str,Option<&str>)] = &['+','.join(entries)+'];\n'
    r+='pub fn lookup(name:&str)->Option<(&\'static str,Option<&\'static str>)>{ METHOD_TABLE.iter().find(|x|x.0==name).map(|x|(x.1,x.2)) }\n'
    ts+='}\nexport type MethodTable = {[M in keyof Definitions]: Definitions[M]};\nexport type RequestMethod = {[M in keyof MethodTable]: MethodTable[M]["notification"] extends false ? M : never}[keyof MethodTable];\nexport type NotificationMethod = Exclude<keyof MethodTable,RequestMethod>;\nexport type ParamsOf<M extends keyof MethodTable> = MethodTable[M]["params"];\nexport type ResultOf<M extends keyof MethodTable> = MethodTable[M]["result"];\n'
    for m in s['methods']: ts+=f'export const {const(m["name"])} = "{m["name"]}" as const;\n'
    ts+='/** The type names of each params and result, for project() in runtime.ts; a notification has no result. */\nexport const METHOD_TYPES: {readonly [M in keyof MethodTable]: readonly [params: string, result: string | null]} = {\n'+''.join(f'"{m["name"]}": ["{m["params"]}", '+(f'"{m["result"]}"' if m['result'] else 'null')+'],\n' for m in s['methods'])+'};\n'
    py+='METHODS = {\n'+''.join(f'{const(m["name"])}: (T.{m["params"]}, '+('T.'+m['result'] if m['result'] else 'None')+'),\n' for m in s['methods'])+'}\n'
    out['crates/utai-protocol/src/generated/methods.rs']=r
    out['ui/src/generated/protocol/methods.ts']=ts
    out['protocol/generated/python/utai_protocol/methods.py']=py
    ts=header('ts')+'import type * as T from "./types.js";\nimport type {RequestMethod, NotificationMethod, ParamsOf, ResultOf} from "./methods.js";\n'
    ts+=(Path(__file__).parent/'protocol_templates/bridge.ts').read_text()
    out['ui/src/generated/protocol/bridge.ts']=ts
    r=header('rs');ts=header('ts');py=header('py')
    codes=[]
    parameters=[]
    for line in (root/'protocol/schema/error-codes.tsv').read_text().splitlines():
        if line and not line.startswith('#') and not line.startswith('code\t'):
            columns=line.split('\t')
            codes.append(columns[0])
            parameters.append([] if columns[2]=='-' else columns[2].split(','))
    if codes!=s['errors']['protocol']: fail('protocol error references must match the owned TSV table')
    for code in codes:
        r+=f'pub const {code}: &str = "{code}";\n';ts+=f'export const {code} = "{code}";\n';py+=f'{code} = "{code}"\n'
    r+='/// Declared message parameters from the protocol error catalogue.\n'
    r+='pub const ERROR_PARAMETERS: &[(&str, &[&str])] = &[\n'
    for code,params in zip(codes,parameters):
        r+=f'({code}, &['+','.join(json.dumps(p) for p in params)+']),\n'
    r+='];\n'
    r+='pub fn error_parameters(code: &str) -> Option<&\'static [&\'static str]> { ERROR_PARAMETERS.iter().find(|entry| entry.0 == code).map(|entry| entry.1) }\n'
    vals={'applicationError':s['errors']['application']['value'],**s['errors']['standard']}
    for n,v in vals.items():
        r+=f'pub const {const(n)}: i32 = {v};\n';ts+=f'export const {const(n)} = {v};\n';py+=f'{const(n)} = {v}\n'
    for n,d in s['constants'].items():
        v=d['value']; r+=comment(d,'///');ts+=comment(d,'//');py+=comment(d,'#')
        r+=f'pub const {const(n)}: '+('&str' if isinstance(v,str) else 'u64')+f' = {json.dumps(v)};\n'
        ts+=f'export const {const(n)} = {json.dumps(v)};\n';py+=f'{const(n)} = {v!r}\n'
    out['crates/utai-protocol/src/generated/constants.rs']=r
    out['ui/src/generated/protocol/constants.ts']=ts
    out['protocol/generated/python/utai_protocol/constants.py']=py
    descriptor=json.dumps(s['types'],separators=(',',':'))
    for lang,ext,dest in [('rust','rs','crates/utai-protocol/src/generated'),('typescript','ts','ui/src/generated/protocol'),('python','py','protocol/generated/python/utai_protocol')]:
        template=(Path(__file__).parent/'protocol_templates'/('runtime.'+ext)).read_text()
        literal=json.dumps(descriptor) if lang!='python' else repr(descriptor)
        out[dest+'/runtime.'+ext]=header('py' if lang=='python' else ext)+template.replace('SCHEMA_LITERAL',literal)
    protocol_clock.OUTPUT.clear()
    protocol_clock.clock(s,Path(''), 'a')
    for p,v in protocol_clock.OUTPUT.items():
        if p=='rust/clock.rs': out['crates/utai-protocol/src/generated/clock.rs']=v
        if p=='python/clock.py': out['protocol/generated/python/utai_protocol/clock.py']=v
        if p=='ts/clock.ts': out['ui/src/generated/protocol/clock.ts']=v.split('export type DecodeError')[0]
    out['crates/utai-protocol/src/generated/mod.rs']=header('rs')+''.join(f'pub mod {n};\n' for n in ('types','methods','constants','runtime','clock'))
    out['protocol/generated/python/utai_protocol/__init__.py']=header('py')
    for p,v in list(out.items()):
        if p.endswith('.rs'):
            fmt=subprocess.run(['rustfmt','--edition','2024','--emit','stdout'],input=v,text=True,encoding='utf-8',capture_output=True,cwd=root)
            if fmt.returncode: raise OSError('rustfmt failed: '+fmt.stderr)
            v=fmt.stdout
        out[p]=v.replace('\r\n','\n').encode()
    return out

def controls(root,s):
    fixtures=sorted((root/'tools/ci/tests/fixtures/protocol').glob('*.json'))
    if len(fixtures)!=3: fail('all three protocol audit positive controls are required')
    for p in fixtures:
        fixture=load(p); bad=copy.deepcopy(s)
        node=bad
        parts=fixture['path']
        for k in parts[:-1]: node=node[k]
        node[parts[-1]]=fixture['value']
        try: validate(bad)
        except ValueError as exc:
            print('protocol control '+p.name+': rejected ('+str(exc)+')')
            continue
        fail('positive control unexpectedly passed: '+p.name)

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--root',type=Path,default=ROOT)
    ap.add_argument('--check',action='store_true')
    ap.add_argument('--list-candidates',action='store_true')
    ap.add_argument('--source',type=Path,help='validate a source document without generating')
    args=ap.parse_args();root=args.root.resolve()
    try:
        s=load(args.source or root/'protocol/schema/protocol.json');validate(s)
        if args.source: print('protocol: source validation PASS');return 0
        if args.list_candidates:
            for p,n in candidates(s): print(p+': '+n)
            print(f'protocol candidates: {len(candidates(s))}');return 0
        controls(root,s)
        output=generate(s,root);drift=[]
        dirs={root/Path(p).parent for p in output}
        expected={root/p for p in output}
        for folder in dirs:
            if folder.exists():
                drift.extend(p.relative_to(root).as_posix() for p in folder.iterdir() if p.is_file() and p not in expected)
        for p,data in output.items():
            path=root/p
            if args.check:
                if not path.exists() or path.read_bytes()!=data: drift.append(p)
            else:
                path.parent.mkdir(parents=True,exist_ok=True);path.write_bytes(data)
        if drift:
            for p in drift: print(p+':1: PROTOCOL_DRIFT generated output differs')
            return 1
        print(f'protocol: {len(output)} generated files; source validation, audits and controls PASS');return 0
    except (ValueError,KeyError,TypeError) as exc:
        print('protocol:1: PROTOCOL_SCHEMA '+str(exc));return 1
    except OSError as exc:
        print('protocol:0: NOT_RUN '+str(exc));return 2

if __name__=='__main__': raise SystemExit(main())
