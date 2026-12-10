// SPDX-License-Identifier: MIT OR Apache-2.0
use crate::{coded, malformed};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utai_protocol::{
    constants,
    methods::{self, Method},
    runtime,
    types::ErrorObject,
};
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Id {
    Number(i64),
    String(String),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
    pub data: ErrorObject,
}
impl RpcError {
    pub fn application(data: ErrorObject) -> Self {
        Self {
            code: constants::APPLICATION_ERROR,
            message: data.english_detail.clone(),
            data,
        }
    }
    pub fn protocol(code: i32, data: ErrorObject) -> Self {
        Self {
            code,
            message: data.english_detail.clone(),
            data,
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub enum Envelope {
    Request {
        id: Id,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    Response {
        id: Id,
        result: Value,
    },
    Error {
        id: Option<Id>,
        error: RpcError,
    },
}
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    pub envelope: Envelope,
    pub unknown_fields: u64,
}
fn project(name: &str, v: Value) -> Result<(Value, u64), ErrorObject> {
    runtime::project(name, v).map_err(|e| malformed(e.detail))
}
fn value<T: Serialize>(v: &T) -> Result<Value, ErrorObject> {
    serde_json::to_value(v).map_err(|e| malformed(e.to_string()))
}
fn id(v: &Value) -> Result<Id, ErrorObject> {
    match v {
        Value::String(s) => Ok(Id::String(s.clone())),
        Value::Number(n) => n
            .as_i64()
            .filter(|n| (-9007199254740991..=9007199254740991).contains(n))
            .map(Id::Number)
            .ok_or_else(|| malformed("unsafe request identifier")),
        _ => Err(malformed("invalid request identifier")),
    }
}
pub fn request<M: Method>(id: Id, params: &M::Params) -> Result<Envelope, ErrorObject> {
    if M::NOTIFICATION {
        return Err(malformed("notification method used as request"));
    }
    let (p, _) = methods::lookup(M::NAME).expect("generated method");
    let (params, _) = project(p, value(params)?)?;
    Ok(Envelope::Request {
        id,
        method: M::NAME.into(),
        params,
    })
}
pub fn notification<M: Method>(params: &M::Params) -> Result<Envelope, ErrorObject> {
    if !M::NOTIFICATION {
        return Err(malformed("request method used as notification"));
    }
    let (p, _) = methods::lookup(M::NAME).expect("generated method");
    let (params, _) = project(p, value(params)?)?;
    Ok(Envelope::Notification {
        method: M::NAME.into(),
        params,
    })
}
pub fn response<M: Method>(id: Id, result: &M::Result) -> Result<Envelope, ErrorObject> {
    let (_, r) = methods::lookup(M::NAME).expect("generated method");
    let (result, _) = project(
        r.ok_or_else(|| malformed("notification has no response"))?,
        value(result)?,
    )?;
    Ok(Envelope::Response { id, result })
}
pub fn typed_params<M: Method>(envelope: &Envelope) -> Result<M::Params, ErrorObject> {
    match envelope {
        Envelope::Request { method, params, .. } | Envelope::Notification { method, params }
            if method == M::NAME =>
        {
            serde_json::from_value(params.clone()).map_err(|e| malformed(e.to_string()))
        }
        _ => Err(malformed("method mismatch")),
    }
}
pub fn typed_result<M: Method>(envelope: &Envelope) -> Result<M::Result, ErrorObject> {
    if let Envelope::Response { result, .. } = envelope {
        let (_, r) = methods::lookup(M::NAME).expect("generated method");
        let (v, _) = project(
            r.ok_or_else(|| malformed("notification result"))?,
            result.clone(),
        )?;
        serde_json::from_value(v).map_err(|e| malformed(e.to_string()))
    } else {
        Err(malformed("expected result"))
    }
}
pub fn encode(envelope: &Envelope) -> Result<Vec<u8>, ErrorObject> {
    let v = match envelope {
        Envelope::Request { id, method, params } => {
            json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
        }
        Envelope::Notification { method, params } => {
            json!({"jsonrpc":"2.0","method":method,"params":params})
        }
        Envelope::Response { id, result } => json!({"jsonrpc":"2.0","id":id,"result":result}),
        Envelope::Error { id, error } => json!({"jsonrpc":"2.0","id":id,"error":error}),
    };
    runtime::project("JsonValue", v.clone()).map_err(|e| malformed(e.detail))?;
    let bytes = serde_json::to_vec(&v).map_err(|e| malformed(e.to_string()))?;
    let decoded = decode(&bytes, None)?;
    if let Envelope::Request { method, .. } | Envelope::Notification { method, .. } =
        &decoded.envelope
        && methods::lookup(method).is_none()
    {
        return Err(malformed("outbound method is not generated"));
    }
    // Re-encode projected params so optional nulls and unknown fields never escape.
    match decoded.envelope {
        Envelope::Request { id, method, params } => {
            serde_json::to_vec(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
                .map_err(|e| malformed(e.to_string()))
        }
        Envelope::Notification { method, params } => {
            serde_json::to_vec(&json!({"jsonrpc":"2.0","method":method,"params":params}))
                .map_err(|e| malformed(e.to_string()))
        }
        _ => Ok(bytes),
    }
}
pub fn decode(body: &[u8], response_method: Option<&str>) -> Result<Decoded, ErrorObject> {
    let v: Value =
        serde_json::from_slice(body).map_err(|e| malformed(format!("JSON parse error: {e}")))?;
    let o = v
        .as_object()
        .ok_or_else(|| malformed("JSON-RPC must be an object"))?;
    if o.get("jsonrpc") != Some(&json!("2.0")) {
        return Err(malformed("JSON-RPC version must be 2.0"));
    }
    let mut unknown = 0;
    let envelope = if let Some(method) = o.get("method") {
        if o.contains_key("result") || o.contains_key("error") {
            return Err(malformed("ambiguous request envelope"));
        }
        let name = method
            .as_str()
            .ok_or_else(|| malformed("method must be a string"))?;
        let mut params = o.get("params").cloned().unwrap_or_else(|| json!({}));
        if let Some((p, r)) = methods::lookup(name) {
            if r.is_some() != o.contains_key("id") {
                return Err(malformed("method direction mismatch"));
            }
            let (c, n) = project(p, params)?;
            params = c;
            unknown += n;
        } else if !params.is_object() && !params.is_array() {
            return Err(malformed("invalid unknown method params"));
        }
        unknown += o
            .keys()
            .filter(|k| !["jsonrpc", "id", "method", "params"].contains(&k.as_str()))
            .count() as u64;
        if let Some(i) = o.get("id") {
            Envelope::Request {
                id: id(i)?,
                method: name.into(),
                params,
            }
        } else {
            Envelope::Notification {
                method: name.into(),
                params,
            }
        }
    } else {
        let i = o
            .get("id")
            .ok_or_else(|| malformed("response requires id"))?;
        if o.contains_key("result") == o.contains_key("error") {
            return Err(malformed("response requires exactly one result or error"));
        }
        unknown += o
            .keys()
            .filter(|k| !["jsonrpc", "id", "result", "error"].contains(&k.as_str()))
            .count() as u64;
        if let Some(e) = o.get("error") {
            let eo = e
                .as_object()
                .ok_or_else(|| malformed("error must be an object"))?;
            unknown += eo
                .keys()
                .filter(|k| !["code", "message", "data"].contains(&k.as_str()))
                .count() as u64;
            let (data, n) = project(
                "ErrorObject",
                eo.get("data")
                    .cloned()
                    .ok_or_else(|| malformed("error requires data"))?,
            )?;
            unknown += n;
            let mut canonical = e.clone();
            canonical["data"] = data;
            let error: RpcError =
                serde_json::from_value(canonical).map_err(|e| malformed(e.to_string()))?;
            if error.message != error.data.english_detail {
                return Err(malformed("error message must equal English detail"));
            }
            if error.code != constants::APPLICATION_ERROR
                && ![
                    constants::PARSE_ERROR,
                    constants::INVALID_REQUEST,
                    constants::METHOD_NOT_FOUND,
                    constants::INVALID_PARAMS,
                    constants::INTERNAL_ERROR,
                ]
                .contains(&error.code)
            {
                return Err(malformed("unsupported JSON-RPC error mapping"));
            }
            Envelope::Error {
                id: if i.is_null() { None } else { Some(id(i)?) },
                error,
            }
        } else {
            let mut result = o["result"].clone();
            if let Some(method) = response_method {
                let (_, r) =
                    methods::lookup(method).ok_or_else(|| malformed("unknown response method"))?;
                let (c, n) = project(r.ok_or_else(|| malformed("notification response"))?, result)?;
                result = c;
                unknown += n;
            }
            Envelope::Response { id: id(i)?, result }
        }
    };
    Ok(Decoded {
        envelope,
        unknown_fields: unknown,
    })
}
pub fn unknown_request(id: Id) -> Envelope {
    Envelope::Error {
        id: Some(id),
        error: RpcError::protocol(
            constants::METHOD_NOT_FOUND,
            coded(constants::IPC_FRAME_MALFORMED, "unknown request method"),
        ),
    }
}
