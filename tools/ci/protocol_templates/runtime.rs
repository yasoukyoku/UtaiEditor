use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, Map};
use std::sync::OnceLock;
use super::constants::IPC_FRAME_MALFORMED;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireError { pub code: &'static str, pub detail: String }
impl std::fmt::Display for WireError { fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {write!(f,"{}: {}",self.code,self.detail)} }
impl std::error::Error for WireError {}
pub fn error(detail:impl ToString)->WireError {WireError{code:IPC_FRAME_MALFORMED,detail:detail.to_string()}}
fn definitions()-> &'static Value {static D:OnceLock<Value>=OnceLock::new();D.get_or_init(||serde_json::from_str(SCHEMA_LITERAL).expect("validated generated schema"))}
fn json_value(v:&Value)->Result<(),WireError>{
    match v {
      Value::Number(n)=>{let x=n.as_f64().ok_or_else(||error("number"))?;if !x.is_finite()||(x.fract()==0.0&&x.abs()>9007199254740991.0){return Err(error("integer outside safe JSON range"));}}
      Value::Array(a)=>{for x in a {json_value(x)?;}}
      Value::Object(o)=>{for x in o.values(){json_value(x)?;}}
      _=>{}
    } Ok(())
}
pub fn project(t:&str,v:Value)->Result<(Value,u64),WireError>{
    if let Some(inner)=t.strip_suffix("[]") {
        let a=v.as_array().ok_or_else(||error("expected array"))?;let mut out=Vec::new();let mut count=0;
        for x in a {let(x,n)=project(inner,x.clone())?;out.push(x);count+=n;}return Ok((Value::Array(out),count));
    }
    if let Some(inner)=t.strip_prefix("map:") {
        let o=v.as_object().ok_or_else(||error("expected map"))?;let mut out=Map::new();let mut count=0;
        for(k,x)in o {let(x,n)=project(inner,x.clone())?;out.insert(k.clone(),x);count+=n;}return Ok((Value::Object(out),count));
    }
    let valid=match t {
        "string"=>Some(v.is_string()),
        "decimal"=>Some(v.as_str().is_some_and(|s|!s.is_empty()&&s.bytes().all(|b|b.is_ascii_digit()))),
        "runId"=>Some(v.as_str().is_some_and(|s|s.len()==32&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)))),
        "bool"=>Some(v.is_boolean()),
        "u8"=>Some(v.as_u64().is_some_and(|n|n<=u8::MAX.into())),
        "u16"=>Some(v.as_u64().is_some_and(|n|n<=u16::MAX.into())),
        "u32"=>Some(v.as_u64().is_some_and(|n|n<=u32::MAX.into())),
        "i32"=>Some(v.as_i64().is_some_and(|n|i32::try_from(n).is_ok())),
        "u64"=>Some(v.as_u64().is_some_and(|n|n<=9007199254740991)),
        "i64"=>Some(v.as_i64().is_some_and(|n|(-9007199254740991..=9007199254740991).contains(&n))),
        "f32"|"f64"=>Some(v.as_f64().is_some_and(|n|n.is_finite()&&(n.fract()!=0.0||n.abs()<=9007199254740991.0)&&(t!="f32"||n.abs()<=f64::from(f32::MAX)))),
        "JsonValue"=>{json_value(&v)?;Some(true)},
        "jsonMap"=>{json_value(&v)?;Some(v.is_object())},
        _=>None
    };
    if let Some(ok)=valid {return if ok{Ok((v,0))}else{Err(error(format!("invalid {t}, width or safe JSON range")))};}
    let d=definitions().get(t).ok_or_else(||error("unknown type"))?;
    if d["kind"]=="enum" {
        if !v.is_string()||(!d["extensible"].as_bool().unwrap_or(false)&&!d["values"].as_array().expect("enum").contains(&v)){return Err(error("closed enum"));}
        return Ok((v,0));
    }
    let input=v.as_object().ok_or_else(||error("required object is null or missing"))?;
    if d["kind"]=="union" {
        let matches:Vec<_>=d["variants"].as_array().expect("union").iter().filter_map(|n|n.as_str()).filter(|n|definitions()[n]["fields"].as_object().expect("fields").keys().any(|k|input.contains_key(k))).collect();
        if matches.len()!=1{return Err(error("ambiguous union"));}return project(matches[0],v);
    }
    let fields=d["fields"].as_object().expect("fields");let mut out=Map::new();let mut ignored=input.keys().filter(|k|!fields.contains_key(*k)).count() as u64;
    for(k,f)in fields {
        let x=match input.get(k) {Some(x)if !x.is_null()=>x,_=>{if f["optional"].as_bool().unwrap_or(false){continue;}return Err(error(format!("missing or null required field {k}")));}};
        let(x,n)=project(f["type"].as_str().expect("type"),x.clone())?;ignored+=n;
        if f.get("const").is_some_and(|c|c!=&x)||f.get("choices").is_some_and(|c|!c.as_array().expect("choices").contains(&x))||f["maxItems"].as_u64().is_some_and(|n|x.as_array().is_some_and(|a|a.len() as u64>n)){return Err(error(format!("field constraint {k}")));}
        out.insert(k.clone(),x);
    } Ok((Value::Object(out),ignored))
}
pub fn encode<T:Serialize>(name:&str,value:&T)->Result<Vec<u8>,WireError>{let v=serde_json::to_value(value).map_err(error)?;let(v,_)=project(name,v)?;serde_json::to_vec(&v).map_err(error)}
pub fn decode<T:DeserializeOwned>(name:&str,bytes:&[u8])->Result<(T,u64),WireError>{let v=serde_json::from_slice(bytes).map_err(error)?;let(v,n)=project(name,v)?;Ok((serde_json::from_value(v).map_err(error)?,n))}
