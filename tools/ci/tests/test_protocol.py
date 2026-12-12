"""Schema audits, deterministic output and independent shared clock decoding."""
import copy
import importlib.util
import json
from pathlib import Path
import sys
import subprocess
import tempfile
import unittest

ROOT=Path(__file__).resolve().parents[3]
sys.path.insert(0,str(ROOT/'tools/ci'))
sys.path.insert(0,str(ROOT/'protocol/generated/python'))
import gen_protocol as gen
from utai_protocol import clock, runtime

class ProtocolTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls): cls.schema=gen.load(ROOT/'protocol/schema/protocol.json')
    def test_source_controls(self):
        fixtures=list((ROOT/'tools/ci/tests/fixtures/protocol').glob('*.json'))
        self.assertEqual(len(fixtures),3)
        for path in fixtures:
            with self.subTest(fixture=path.name):
                f=gen.load(path);s=copy.deepcopy(self.schema);node=s
                for k in f['path'][:-1]:node=node[k]
                node[f['path'][-1]]=f['value']
                with self.assertRaises(ValueError):gen.validate(s)
    def test_unsupported_duplicate_and_ambiguous_definitions(self):
        with self.assertRaisesRegex(ValueError,'duplicate'):json.loads('{"types":{},"types":{}}',object_pairs_hook=gen.unique)
        for edit in ['unknown','method','union','cycle','emptyNote','foreignNote','versionBoolean']:
            with self.subTest(edit=edit):
                s=copy.deepcopy(self.schema)
                if edit=='unknown':s['types']['Empty']['unsupported']=True
                elif edit=='method':s['methods'].append(copy.deepcopy(s['methods'][0]))
                elif edit=='union':s['types']['ProbedString']['variants']=['ProbeStringValue','ProbeStringValue']
                elif edit=='cycle':s['types']['Empty']['fields']['child']={'type':'Empty'}
                elif edit=='emptyNote':s['types']['TaskListResult']['note']=''
                elif edit=='versionBoolean':s['schemaVersion']=True
                else:s['types']['TaskListResult']['note']='English \u3042'
                with self.assertRaises(ValueError):gen.validate(s)
    def test_safe_integer_null_and_unknown(self):
        value={'done':2**53-1,'total':None,'unit':'frames','future':True}
        canonical,unknown=runtime.project('Progress',value)
        self.assertEqual(unknown,1);self.assertNotIn('total',canonical)
        self.assertEqual(runtime.decode('Progress',runtime.encode('Progress',value)),canonical)
        for bad in [2**53,-2**53,True,1.0,'1',None]:
            with self.subTest(bad=bad):
                with self.assertRaisesRegex(runtime.WireError,'IPC_FRAME_MALFORMED'):runtime.encode('Progress',{'done':bad,'unit':'frames'})
        with self.assertRaises(runtime.WireError):runtime.decode('Progress',b'{"done":9007199254740992,"unit":"frames"}')
        self.assertEqual(runtime.project('Role','futureRole')[0],'futureRole')
        with self.assertRaises(runtime.WireError):runtime.project('TaskState','futureState')
        with self.assertRaises(runtime.WireError):runtime.project('ProbedString',{'value':'x','unknown':{'code':'x'}})
        self.assertEqual(runtime.project('ProbedString',{'unknown':{'code':'x'}})[0],{'unknown':{'code':'x'}})
    def test_unpaired_surrogates(self):
        half='a\ud83c'
        command=lambda **fields:{'clientSeq':1,'command':{'op':'x','fields':fields}}
        for name,value in [('SettingsGet',{'key':half}),('DocApply',{'clientSeq':1,'command':{'op':half,'fields':{}}}),('DocApply',command(**{half:1})),('DocApply',command(deep=[{'x':'\udfb5\ud83c'}])),('DocApply',command(deep=[{half:None}]))]:
            with self.subTest(name=name,value=ascii(value)):
                with self.assertRaisesRegex(runtime.WireError,'unpaired surrogate'):runtime.project(name,value)
        with self.assertRaisesRegex(runtime.WireError,'unpaired surrogate'):runtime.decode('SettingsGet',b'{"key":"\\ud83c"}')
        self.assertEqual(runtime.decode('SettingsGet',b'{"key":"\\ud83c\\udfb5"}'),{'key':'\U0001f3b5'})
    def test_nested_values(self):
        def nested(containers):
            value=1
            for n in range(containers):value=[value] if n%2 else {'k':value}
            return value
        # The limit of the Rust decoder is 128 containers for the whole message.
        self.assertEqual(runtime.project('JsonValue',nested(100))[0],nested(100))
        self.assertEqual(runtime.project('JsonValue',[nested(99)]*3)[0],[nested(99)]*3)
        for name,value in [('JsonValue',nested(101)),('SettingsSet',{'key':'k','value':[0,nested(100)]})]:
            with self.subTest(name=name),self.assertRaisesRegex(runtime.WireError,'more than 100 nested containers'):runtime.project(name,value)
    def test_clock_vectors(self):
        seen=0
        for p in sorted((ROOT/'protocol/vectors').glob('clock-*.json')):
            expectation=json.loads(p.read_text());seen+=1
            with self.subTest(vector=p.stem):
                if expectation['result']=='ok':
                    record=clock.decode_clock(p.with_suffix('.bin').read_bytes())
                    self.assertEqual(record['anchorTimelineFrame'],-9007199254740993)
                else:
                    with self.assertRaisesRegex(clock.DecodeError,expectation['result']):clock.decode_clock(p.with_suffix('.bin').read_bytes())
        self.assertEqual(seen,4)
    def test_drift_control_and_determinism(self):
        output=gen.generate(self.schema,ROOT)
        self.assertEqual(output,gen.generate(self.schema,ROOT))
        # Keep scratch evidence; this suite never deletes its temporary trees.
        scratch=Path(tempfile.mkdtemp(prefix='protocol-drift-'))
        for p,data in output.items():
            path=scratch/p;path.parent.mkdir(parents=True,exist_ok=True);path.write_bytes(data)
        schema=copy.deepcopy(self.schema)
        schema['constants']['handshakeTimeoutMs']['value']+=1
        path=scratch/'protocol/schema/protocol.json';path.parent.mkdir(parents=True,exist_ok=True);path.write_text(json.dumps(schema))
        (path.parent/'error-codes.tsv').write_bytes((ROOT/'protocol/schema/error-codes.tsv').read_bytes())
        fixtures=scratch/'tools/ci/tests/fixtures/protocol';fixtures.mkdir(parents=True)
        for path in (ROOT/'tools/ci/tests/fixtures/protocol').glob('*.json'):(fixtures/path.name).write_bytes(path.read_bytes())
        result=subprocess.run([sys.executable,'-I','-B',str(ROOT/'tools/ci/gen_protocol.py'),'--root',str(scratch),'--check'],capture_output=True,text=True)
        self.assertEqual(result.returncode,1,result.stdout+result.stderr)
        self.assertIn('PROTOCOL_DRIFT',result.stdout)

if __name__=='__main__':unittest.main()
