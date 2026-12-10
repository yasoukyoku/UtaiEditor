"""Clock backend adapted from the protocol decision prototype.
SPDX-License-Identifier: MIT OR Apache-2.0
"""
import json
from pathlib import Path
import re
def snake(s): return re.sub(r'(?<!^)(?=[A-Z])', '_', s).lower()
def const(s): return snake(s).upper()
def comments(d, prefix):
    return prefix + ' Candidate: ' + d['note'] + '\n' if d.get('candidate') else ''
def header(label, lang):
    p = '#' if lang == 'python' else '//'
    return f'{p} Generated from protocol/schema/protocol.json by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.\n{p} SPDX-License-Identifier: MIT OR Apache-2.0\n'
OUTPUT = {}
def write(path, value): OUTPUT[str(path).replace('\\', '/')] = value
"""In-repository CRC-32/IEEE reflected lookup table; no CRC crate.

SPDX-License-Identifier: MIT OR Apache-2.0
This literal table is part of the generator, reviewed alongside its tests.
The generator checks it against the polynomial in each schema source.
"""
TABLE = (
    0x00000000, 0x77073096, 0xEE0E612C, 0x990951BA, 0x076DC419, 0x706AF48F, 0xE963A535, 0x9E6495A3,
    0x0EDB8832, 0x79DCB8A4, 0xE0D5E91E, 0x97D2D988, 0x09B64C2B, 0x7EB17CBD, 0xE7B82D07, 0x90BF1D91,
    0x1DB71064, 0x6AB020F2, 0xF3B97148, 0x84BE41DE, 0x1ADAD47D, 0x6DDDE4EB, 0xF4D4B551, 0x83D385C7,
    0x136C9856, 0x646BA8C0, 0xFD62F97A, 0x8A65C9EC, 0x14015C4F, 0x63066CD9, 0xFA0F3D63, 0x8D080DF5,
    0x3B6E20C8, 0x4C69105E, 0xD56041E4, 0xA2677172, 0x3C03E4D1, 0x4B04D447, 0xD20D85FD, 0xA50AB56B,
    0x35B5A8FA, 0x42B2986C, 0xDBBBC9D6, 0xACBCF940, 0x32D86CE3, 0x45DF5C75, 0xDCD60DCF, 0xABD13D59,
    0x26D930AC, 0x51DE003A, 0xC8D75180, 0xBFD06116, 0x21B4F4B5, 0x56B3C423, 0xCFBA9599, 0xB8BDA50F,
    0x2802B89E, 0x5F058808, 0xC60CD9B2, 0xB10BE924, 0x2F6F7C87, 0x58684C11, 0xC1611DAB, 0xB6662D3D,
    0x76DC4190, 0x01DB7106, 0x98D220BC, 0xEFD5102A, 0x71B18589, 0x06B6B51F, 0x9FBFE4A5, 0xE8B8D433,
    0x7807C9A2, 0x0F00F934, 0x9609A88E, 0xE10E9818, 0x7F6A0DBB, 0x086D3D2D, 0x91646C97, 0xE6635C01,
    0x6B6B51F4, 0x1C6C6162, 0x856530D8, 0xF262004E, 0x6C0695ED, 0x1B01A57B, 0x8208F4C1, 0xF50FC457,
    0x65B0D9C6, 0x12B7E950, 0x8BBEB8EA, 0xFCB9887C, 0x62DD1DDF, 0x15DA2D49, 0x8CD37CF3, 0xFBD44C65,
    0x4DB26158, 0x3AB551CE, 0xA3BC0074, 0xD4BB30E2, 0x4ADFA541, 0x3DD895D7, 0xA4D1C46D, 0xD3D6F4FB,
    0x4369E96A, 0x346ED9FC, 0xAD678846, 0xDA60B8D0, 0x44042D73, 0x33031DE5, 0xAA0A4C5F, 0xDD0D7CC9,
    0x5005713C, 0x270241AA, 0xBE0B1010, 0xC90C2086, 0x5768B525, 0x206F85B3, 0xB966D409, 0xCE61E49F,
    0x5EDEF90E, 0x29D9C998, 0xB0D09822, 0xC7D7A8B4, 0x59B33D17, 0x2EB40D81, 0xB7BD5C3B, 0xC0BA6CAD,
    0xEDB88320, 0x9ABFB3B6, 0x03B6E20C, 0x74B1D29A, 0xEAD54739, 0x9DD277AF, 0x04DB2615, 0x73DC1683,
    0xE3630B12, 0x94643B84, 0x0D6D6A3E, 0x7A6A5AA8, 0xE40ECF0B, 0x9309FF9D, 0x0A00AE27, 0x7D079EB1,
    0xF00F9344, 0x8708A3D2, 0x1E01F268, 0x6906C2FE, 0xF762575D, 0x806567CB, 0x196C3671, 0x6E6B06E7,
    0xFED41B76, 0x89D32BE0, 0x10DA7A5A, 0x67DD4ACC, 0xF9B9DF6F, 0x8EBEEFF9, 0x17B7BE43, 0x60B08ED5,
    0xD6D6A3E8, 0xA1D1937E, 0x38D8C2C4, 0x4FDFF252, 0xD1BB67F1, 0xA6BC5767, 0x3FB506DD, 0x48B2364B,
    0xD80D2BDA, 0xAF0A1B4C, 0x36034AF6, 0x41047A60, 0xDF60EFC3, 0xA867DF55, 0x316E8EEF, 0x4669BE79,
    0xCB61B38C, 0xBC66831A, 0x256FD2A0, 0x5268E236, 0xCC0C7795, 0xBB0B4703, 0x220216B9, 0x5505262F,
    0xC5BA3BBE, 0xB2BD0B28, 0x2BB45A92, 0x5CB36A04, 0xC2D7FFA7, 0xB5D0CF31, 0x2CD99E8B, 0x5BDEAE1D,
    0x9B64C2B0, 0xEC63F226, 0x756AA39C, 0x026D930A, 0x9C0906A9, 0xEB0E363F, 0x72076785, 0x05005713,
    0x95BF4A82, 0xE2B87A14, 0x7BB12BAE, 0x0CB61B38, 0x92D28E9B, 0xE5D5BE0D, 0x7CDCEFB7, 0x0BDBDF21,
    0x86D3D2D4, 0xF1D4E242, 0x68DDB3F8, 0x1FDA836E, 0x81BE16CD, 0xF6B9265B, 0x6FB077E1, 0x18B74777,
    0x88085AE6, 0xFF0F6A70, 0x66063BCA, 0x11010B5C, 0x8F659EFF, 0xF862AE69, 0x616BFFD3, 0x166CCF45,
    0xA00AE278, 0xD70DD2EE, 0x4E048354, 0x3903B3C2, 0xA7672661, 0xD06016F7, 0x4969474D, 0x3E6E77DB,
    0xAED16A4A, 0xD9D65ADC, 0x40DF0B66, 0x37D83BF0, 0xA9BCAE53, 0xDEBB9EC5, 0x47B2CF7F, 0x30B5FFE9,
    0xBDBDF21C, 0xCABAC28A, 0x53B39330, 0x24B4A3A6, 0xBAD03605, 0xCDD70693, 0x54DE5729, 0x23D967BF,
    0xB3667A2E, 0xC4614AB8, 0x5D681B02, 0x2A6F2B94, 0xB40BBE37, 0xC30C8EA1, 0x5A05DF1B, 0x2D02EF8D,
)

def clock(s,base,label):
    lay=s['layouts'][0];fs=lay['fields'];size=lay['recordBytes'];by={f['name']:f for f in fs};crc=lay['crc']
    rs=header(label,'rust');ts=header(label,'ts');py=header(label,'python')+'import struct\nimport zlib\n'
    for f in fs:
        for suffix,val in [('OFFSET',f['offset']),('SIZE',f['bytes'])]:
            n=const(f['name'])+'_'+suffix
            rs+=comments(f,'///')+f'pub const {n}: usize = {val};\n'
            ts+=comments(f,'//')+f'export const {n} = {val};\n'
            py+=comments(f,'#')+f'{n} = {val}\n'
    rs+=f'pub const RECORD_BYTES: usize = {size};\n';ts+=f'export const RECORD_BYTES = {size};\n';py+=f'RECORD_BYTES = {size}\n'
    for group in ('states','flags','holdReasons'):
        for n,v in lay[group].items():
            k=const(group)+'_'+const(n)
            rs+=f'pub const {k}: u16 = {v};\n';ts+=f'export const {k} = {v};\n';py+=f'{k} = {v}\n'
    rs+='#[derive(Debug, Clone, PartialEq)]\npub struct ClockRecord {\n'
    ts+='export interface ClockRecord {\n'
    payload=[f for f in fs if 'const' not in f and f['name'] not in ('crc32','seqEnd')]
    for f in payload:
        rs+=comments(f,'///')+f'pub {snake(f["name"])}: {f["type"]},\n';ts+=comments(f,'  //')+f'{f["name"]}: '+('bigint' if f['type']=='i64' else 'number')+';\n'
    rs+='}\n';ts+='}\n'
    # Deliberately plain bit-at-a-time CRC; polynomial, init and ranges are data.
    # A literal, reviewed lookup table is emitted (no external CRC dependency).
    table=[]
    for i in range(256):
        c=i
        for _ in range(8): c=(c>>1)^crc['polynomial'] if c&1 else c>>1
        table.append(c)
    if tuple(table)!=TABLE: raise ValueError('Literal CRC-32 table disagrees with source polynomial')
    table=TABLE
    rs+='const CRC_TABLE: [u32; 256] = ['+','.join(hex(n) for n in table)+'];\n'
    ranges=' + '.join(f'len(b[{a}:{z}])' for a,z in crc['ranges'])
    rs+=f'pub fn crc32(b: &[u8; RECORD_BYTES]) -> u32 {{ let mut c: u32 = {crc["initial"]};\n'
    for a,z in crc['ranges']: rs+=f'for byte in &b[{a}..{z}] {{ c = CRC_TABLE[((c ^ u32::from(*byte)) & 255) as usize] ^ (c >> 8); }}\n'
    rs+=f'c ^ {crc["finalXor"]} }}\n'
    rs+='''#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError { Magic, Version, Size, Sequence, Reserved, Crc }
impl ClockRecord {
pub fn encode(&self) -> [u8; RECORD_BYTES] { let mut b = [0_u8; RECORD_BYTES];
'''
    for f in fs:
        a=f['offset'];z=a+f['bytes'];t=f['type'];n=f['name']
        if n=='crc32': rs+=f'let checksum = crc32(&b); b[{a}..{z}].copy_from_slice(&checksum.to_le_bytes());\n';continue
        v=repr(f['const']) if 'const' in f else 'self.'+snake('seqBegin' if n=='seqEnd' else n)
        if t=='ascii4': rs+=f'b[{a}..{z}].copy_from_slice(b"{f["const"]}");\n'
        elif t=='u8': rs+=f'b[{a}] = {v};\n'
        else:
            if 'const' in f: v=f'{f["const"]}_{t}'
            rs+=f'b[{a}..{z}].copy_from_slice(&({v}).to_le_bytes());\n'
    rs+='b }\npub fn decode(b: &[u8; RECORD_BYTES]) -> Result<Self, DecodeError> {\n'
    def rd(f):
        a=f['offset'];z=a+f['bytes'];t=f['type']
        if t=='u8': return f'b[{a}]'
        return f'{t}::from_le_bytes(['+','.join(f'b[{i}]' for i in range(a,z))+'])'
    rs+=f'if &b[0..4] != b"{by["magic"]["const"]}" {{ return Err(DecodeError::Magic); }}\n'
    for n,e in [('layoutVersion','Version'),('recordBytes','Size')]: rs+=f'if {rd(by[n])} != {by[n]["const"]} {{ return Err(DecodeError::{e}); }}\n'
    rs+=f'if {rd(by["seqBegin"])} != {rd(by["seqEnd"])} {{ return Err(DecodeError::Sequence); }}\nif {rd(by["reserved"])} != 0 {{ return Err(DecodeError::Reserved); }}\nif {rd(by["crc32"])} != crc32(b) {{ return Err(DecodeError::Crc); }}\nOk(Self {{\n'
    for f in payload:rs+=f'{snake(f["name"])}: {rd(f)},\n'
    rs+='}) }}\n'
    # Encoder vectors use nonzero, negative and greater-than-2^53 integers.
    rs+='pub fn vector_record() -> ClockRecord { ClockRecord {\n'
    expected={}
    for f in payload:
        n=f['name']; t=f['type'];v={'seqBegin':'42','state':'1','flags':'5','projectSampleRateHz':'48000','anchorTimelineFrame':'-9007199254740993','anchorQpc':'9007199254740995','qpcFrequency':'10000000','rate':'1.0','loopStartFrame':'-64','loopEndFrame':'48000','meterRangeStartFrame':'-128','meterPeakLDb':'-12.5','meterPeakRDb':'-9.25','userLatencyOffsetFrames':'-3'}.get(n,'7' if t not in ('f32','f64') else '0.0')
        rs+=f'{snake(n)}: {v},\n'
        expected[n]=v if t=='i64' else float(v) if t in ('f32','f64') else int(v)
    rs+='} }\n'
    # TS reads seqEnd first as a single read, copies only 0..123, then reads seqBegin
    # as a separate second read. All validation uses the captured bytes.
    ts+='export type DecodeError = "Magic"|"Version"|"Size"|"Sequence"|"Crc";\n'
    ts+=f'const CRC_TABLE = [{",".join(str(n) for n in table)}];\n'
    ts+=f'function crc32(b: Uint8Array):number {{let c={crc["initial"]};\n'
    for a,z in crc['ranges']:ts+=f'for(let i={a};i<{z};i++)c=CRC_TABLE[(c ^ b[i]!) & 255]! ^ (c >>> 8);\n'
    ts+=f'return (c ^ {crc["finalXor"]}) >>> 0;}}\n'
    ts+='''export function decodeClock(v: DataView): ClockRecord {
if(v.byteLength!==RECORD_BYTES)throw Error("Size");
'''
    ts+=f'if(String.fromCharCode(...[0,1,2,3].map(i=>v.getUint8(i)))!=="{by["magic"]["const"]}")throw Error("Magic");\n'
    ts+=f'if(v.getUint16(LAYOUT_VERSION_OFFSET,true)!=={by["layoutVersion"]["const"]})throw Error("Version");\nif(v.getUint16(RECORD_BYTES_OFFSET,true)!==RECORD_BYTES)throw Error("Size");\nif(v.getUint32(SEQ_BEGIN_OFFSET,true)!==v.getUint32(SEQ_END_OFFSET,true))throw Error("Sequence");\n'
    ts+='const bytes=new Uint8Array(v.buffer,v.byteOffset,v.byteLength);if(v.getUint32(CRC32_OFFSET,true)!==crc32(bytes))throw Error("Crc");\nreturn {\n'
    getters=dict(u8='getUint8',u16='getUint16',u32='getUint32',i32='getInt32',i64='getBigInt64',f32='getFloat32',f64='getFloat64')
    for f in payload:ts+=f'{f["name"]}:v.{getters[f["type"]]}({const(f["name"])}_OFFSET'+('' if f['type']=='u8' else ',true')+'),\n'
    ts+='};}\n'
    ts+='''export class ClockReader {
  lastGood: ClockRecord | undefined;
  read(source: DataView): ClockRecord | undefined {
    if(source.byteLength!==RECORD_BYTES)return this.lastGood;
    for(let attempt=0;attempt<3;attempt++){
      const end=source.getUint32(SEQ_END_OFFSET,true);
      const snapshot=new Uint8Array(RECORD_BYTES);
      for(let i=0;i<SEQ_END_OFFSET;i++)snapshot[i]=source.getUint8(i);
      const beginAgain=source.getUint32(SEQ_BEGIN_OFFSET,true);
      const view=new DataView(snapshot.buffer);
      view.setUint32(SEQ_END_OFFSET,end,true);
      if(end!==beginAgain||end!==view.getUint32(SEQ_BEGIN_OFFSET,true))continue;
      try{const record=decodeClock(view);this.lastGood=record;return record;}catch{continue;}
    }
    return this.lastGood;
  }
}
'''
    fmts=dict(ascii4='4s',u8='B',u16='H',u32='I',i32='i',i64='q',f32='f',f64='d')
    py+='''class DecodeError(ValueError):
    pass
def decode_clock(b: bytes) -> dict[str, object]:
    if len(b) != RECORD_BYTES: raise DecodeError('Size')
'''
    py+='    values = {}\n'
    for f in fs:py+=f'    values[{f["name"]!r}] = struct.unpack_from("<{fmts[f["type"]]}", b, {f["offset"]})[0]\n'
    py+=f'    if values["magic"] != b"{by["magic"]["const"]}": raise DecodeError("Magic")\n'
    py+=f'    if values["layoutVersion"] != {by["layoutVersion"]["const"]}: raise DecodeError("Version")\n    if values["recordBytes"] != RECORD_BYTES: raise DecodeError("Size")\n'
    py+='    if values["seqBegin"] != values["seqEnd"]: raise DecodeError("Sequence")\n'
    py+='    if values["reserved"] != 0: raise DecodeError("Reserved")\n'
    py+='    crc = zlib.crc32('+ ' + '.join(f'b[{a}:{z}]' for a,z in crc['ranges'])+')\n    if values["crc32"] != crc: raise DecodeError("Crc")\n'
    py+='    return {k:values[k] for k in '+repr([f['name'] for f in payload])+'}\n'
    write(base/'rust/clock.rs',rs);write(base/'ts/clock.ts',ts);write(base/'python/clock.py',py)
    write(base/'rust/vector_expected.json',json.dumps({'_generated':f'Generated from {'protocol/schema/protocol.json'} by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.','record':expected},indent=2)+'\n')
