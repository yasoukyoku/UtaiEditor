// SPDX-License-Identifier: MIT OR Apache-2.0
use crate::{coded, malformed};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeMap};
use serde_json::{Map, Value, json};
use utai_protocol::{
    constants,
    methods::{self, Method},
    runtime,
    types::ErrorObject,
};
/// The longest string id of a request, in UTF-8 bytes.
///
/// An endpoint keeps the id of every request until it is answered, so its size must not be the peer's choice. The
/// runner and the window's client number their requests; string ids in common use, such as a UUID of 36 characters
/// or a counter with a prefix, stay far below this. A received request with a longer id is refused with -32600, a null
/// id and IPC_FRAME_MALFORMED naming the peer; an outbound request with one is refused with IPC_FRAME_MALFORMED naming
/// the local role, because its peer would refuse it.
pub const MAX_REQUEST_ID_BYTES: usize = 256;
/// The most containers that serde_json reads nested in one message. A deeper message is refused by the decoder, so
/// the encoder does not write one either.
const MAX_NESTING: usize = 127;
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
fn project(name: &str, v: Value, component: &str) -> Result<(Value, u64), ErrorObject> {
    runtime::project(name, v).map_err(|e| malformed(component, e.detail))
}
fn value<T: Serialize>(v: &T, component: &str) -> Result<Value, ErrorObject> {
    serde_json::to_value(v).map_err(|e| malformed(component, e.to_string()))
}
fn id(v: &Value, component: &str) -> Result<Id, ErrorObject> {
    match v {
        Value::String(s) => Ok(Id::String(s.clone())),
        Value::Number(n) => n
            .as_i64()
            .filter(|n| (-9007199254740991..=9007199254740991).contains(n))
            .map(Id::Number)
            .ok_or_else(|| malformed(component, "unsafe request identifier")),
        _ => Err(malformed(component, "invalid request identifier")),
    }
}
fn check_request_id(id: &Id, component: &str) -> Result<(), ErrorObject> {
    match id {
        Id::String(s) if s.len() > MAX_REQUEST_ID_BYTES => Err(malformed(
            component,
            format!("request identifier exceeds {MAX_REQUEST_ID_BYTES} bytes"),
        )),
        _ => Ok(()),
    }
}
fn request_id(v: &Value, component: &str) -> Result<Id, ErrorObject> {
    let id = id(v, component)?;
    check_request_id(&id, component)?;
    Ok(id)
}
/// The id of a request that could not be decoded, when an error response can name it: a safe integer or a string of
/// at most MAX_REQUEST_ID_BYTES bytes.
pub(crate) fn usable_request_id(v: &Value) -> Option<Id> {
    if v.as_str().is_some_and(|s| s.len() > MAX_REQUEST_ID_BYTES) {
        return None;
    }
    serde_json::from_value::<Id>(v.clone())
        .ok()
        .filter(|id| match id {
            Id::Number(n) => (-9007199254740991..=9007199254740991).contains(n),
            Id::String(_) => true,
        })
}
pub fn request<M: Method>(
    id: Id,
    params: &M::Params,
    component: &str,
) -> Result<Envelope, ErrorObject> {
    if M::NOTIFICATION {
        return Err(malformed(component, "notification method used as request"));
    }
    let (p, _) =
        methods::lookup(M::NAME).ok_or_else(|| malformed(component, "method is not generated"))?;
    let (params, _) = project(p, value(params, component)?, component)?;
    Ok(Envelope::Request {
        id,
        method: M::NAME.into(),
        params,
    })
}
pub fn notification<M: Method>(
    params: &M::Params,
    component: &str,
) -> Result<Envelope, ErrorObject> {
    if !M::NOTIFICATION {
        return Err(malformed(component, "request method used as notification"));
    }
    let (p, _) =
        methods::lookup(M::NAME).ok_or_else(|| malformed(component, "method is not generated"))?;
    let (params, _) = project(p, value(params, component)?, component)?;
    Ok(Envelope::Notification {
        method: M::NAME.into(),
        params,
    })
}
pub fn response<M: Method>(
    id: Id,
    result: &M::Result,
    component: &str,
) -> Result<Envelope, ErrorObject> {
    let (_, r) =
        methods::lookup(M::NAME).ok_or_else(|| malformed(component, "method is not generated"))?;
    let (result, _) = project(
        r.ok_or_else(|| malformed(component, "notification has no response"))?,
        value(result, component)?,
        component,
    )?;
    Ok(Envelope::Response { id, result })
}
pub fn typed_params<M: Method>(
    envelope: &Envelope,
    component: &str,
) -> Result<M::Params, ErrorObject> {
    match envelope {
        Envelope::Request { method, params, .. } | Envelope::Notification { method, params }
            if method == M::NAME =>
        {
            serde_json::from_value(params.clone()).map_err(|e| malformed(component, e.to_string()))
        }
        _ => Err(malformed(component, "method mismatch")),
    }
}
pub fn typed_result<M: Method>(
    envelope: &Envelope,
    component: &str,
) -> Result<M::Result, ErrorObject> {
    if let Envelope::Response { result, .. } = envelope {
        let (_, r) = methods::lookup(M::NAME)
            .ok_or_else(|| malformed(component, "method is not generated"))?;
        let (v, _) = project(
            r.ok_or_else(|| malformed(component, "notification result"))?,
            result.clone(),
            component,
        )?;
        serde_json::from_value(v).map_err(|e| malformed(component, e.to_string()))
    } else {
        Err(malformed(component, "expected result"))
    }
}
/// The members of an envelope object in the order of the map that `json!` would build, written as serde_json writes
/// that map, but with the payload serialized where it is instead of copied into the map.
struct Members<'a> {
    order: &'a Map<String, Value>,
    key: &'a str,
    payload: &'a Value,
}
impl Serialize for Members<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.order.len()))?;
        for (name, value) in self.order {
            if name == self.key {
                map.serialize_entry(name, self.payload)?;
            } else {
                map.serialize_entry(name, value)?;
            }
        }
        map.end()
    }
}
fn write(
    order: &Map<String, Value>,
    key: &str,
    payload: &Value,
    component: &str,
) -> Result<Vec<u8>, ErrorObject> {
    serde_json::to_vec(&Members {
        order,
        key,
        payload,
    })
    .map_err(|e| malformed(component, e.to_string()))
}
/// The number rule of the generated JsonValue type, applied where the value is: every number is finite, and an
/// integral one is a safe integer.
fn safe_numbers(v: &Value) -> bool {
    match v {
        Value::Number(n) => n
            .as_f64()
            .is_some_and(|x| x.is_finite() && (x.fract() != 0.0 || x.abs() <= 9007199254740991.0)),
        Value::Array(items) => items.iter().all(safe_numbers),
        Value::Object(members) => members.values().all(safe_numbers),
        _ => true,
    }
}
/// Containers nested in `v`, counted up to `limit`.
fn nesting(v: &Value, limit: usize) -> usize {
    if limit == 0 {
        return 0;
    }
    let deepest = match v {
        Value::Array(items) => items.iter().map(|x| nesting(x, limit - 1)).max(),
        Value::Object(members) => members.values().map(|x| nesting(x, limit - 1)).max(),
        _ => return 0,
    };
    1 + deepest.unwrap_or(0)
}
/// Replaces each float by what serde_json reads back from the text it writes for it. Without serde_json's
/// float_roundtrip feature its reader can land one unit in the last place away from the value written, for about one
/// in ten values of full precision. The params of requests and notifications have always been sent read back like
/// this, so they keep their bytes; results and errors are sent exactly as given.
fn read_back(v: &mut Value, component: &str) -> Result<(), ErrorObject> {
    match v {
        Value::Number(n) if n.is_f64() => {
            let text = serde_json::to_vec(n).map_err(|e| malformed(component, e.to_string()))?;
            *v = serde_json::from_slice(&text)
                .map_err(|e| malformed(component, format!("JSON parse error: {e}")))?;
        }
        Value::Array(items) => {
            for x in items {
                read_back(x, component)?;
            }
        }
        Value::Object(members) => {
            for x in members.values_mut() {
                read_back(x, component)?;
            }
        }
        _ => {}
    }
    Ok(())
}
/// The JSON-RPC rules of an error response: a code of the mapping and the English detail as message.
fn mapped(error: &RpcError, component: &str) -> Result<(), ErrorObject> {
    if error.message != error.data.english_detail {
        return Err(malformed(
            component,
            "error message must equal English detail",
        ));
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
        return Err(malformed(component, "unsupported JSON-RPC error mapping"));
    }
    Ok(())
}
/// Encodes an envelope as the body of a frame.
///
/// The envelope is checked as the peer's decoder will check it, on the value as it is, and every failure is an
/// IPC_FRAME_MALFORMED naming `component`: every number is finite and every integral one a safe integer; at most 127
/// containers are nested, the envelope included; a request or notification names a generated method of its
/// direction and has valid params, which are projected, so that optional nulls and unknown fields never leave; a
/// request id has at most MAX_REQUEST_ID_BYTES bytes; an error uses a code of the JSON-RPC mapping and its English
/// detail as message. The body is serialized once, with the member order of serde_json's map. The floats of params
/// go out as serde_json reads back the text it writes for them, which can be one unit in the last place away from
/// the value given; results and errors go out exactly.
pub fn encode(envelope: &Envelope, component: &str) -> Result<Vec<u8>, ErrorObject> {
    let jsonrpc = ("jsonrpc", Value::from("2.0"));
    let error;
    let (head, key, payload) = match envelope {
        Envelope::Request { id, method, params } => (
            vec![
                jsonrpc,
                ("id", value(id, component)?),
                ("method", method.as_str().into()),
            ],
            "params",
            params,
        ),
        Envelope::Notification { method, params } => (
            vec![jsonrpc, ("method", method.as_str().into())],
            "params",
            params,
        ),
        Envelope::Response { id, result } => (
            vec![jsonrpc, ("id", value(id, component)?)],
            "result",
            result,
        ),
        Envelope::Error { id, error: e } => {
            error = value(e, component)?;
            (
                vec![jsonrpc, ("id", value(id, component)?)],
                "error",
                &error,
            )
        }
    };
    if !head.iter().all(|(_, v)| safe_numbers(v)) || !safe_numbers(payload) {
        return Err(malformed(component, "integer outside safe JSON range"));
    }
    let mut order = Map::new();
    for (name, v) in head {
        order.insert(name.into(), v);
    }
    order.insert(key.into(), Value::Null);
    if 1 + nesting(payload, MAX_NESTING) > MAX_NESTING {
        // Refused with the diagnostic that the peer's decoder would give.
        let bytes = write(&order, key, payload, component)?;
        return Err(decode(&bytes, None, component)
            .err()
            .unwrap_or_else(|| malformed(component, "message nests too deeply")));
    }
    let projected;
    let payload = match envelope {
        Envelope::Request { method, params, .. } | Envelope::Notification { method, params } => {
            let Some((p, r)) = methods::lookup(method) else {
                if !params.is_object() && !params.is_array() {
                    return Err(malformed(component, "invalid unknown method params"));
                }
                return Err(malformed(component, "outbound method is not generated"));
            };
            if r.is_some() != matches!(envelope, Envelope::Request { .. }) {
                return Err(malformed(component, "method direction mismatch"));
            }
            let mut params = params.clone();
            read_back(&mut params, component)?;
            projected = project(p, params, component)?.0;
            if let Envelope::Request { id, .. } = envelope {
                check_request_id(id, component)?;
            }
            &projected
        }
        Envelope::Response { .. } => payload,
        Envelope::Error { error, .. } => {
            mapped(error, component)?;
            payload
        }
    };
    write(&order, key, payload, component)
}
/// Decodes a frame body. With `response_method`, a result is projected to that method's result type.
pub fn decode(
    body: &[u8],
    response_method: Option<&str>,
    component: &str,
) -> Result<Decoded, ErrorObject> {
    let mut v: Value = serde_json::from_slice(body)
        .map_err(|e| malformed(component, format!("JSON parse error: {e}")))?;
    decode_value(&mut v, response_method, component)
}
/// Decodes a parsed body without copying it: params, result and error are taken out of `v`. Every other member stays
/// as it is, also when decoding fails, so that the caller can still tell what kind of message it was and which id
/// and method it named.
pub(crate) fn decode_value(
    v: &mut Value,
    response_method: Option<&str>,
    component: &str,
) -> Result<Decoded, ErrorObject> {
    let o = v
        .as_object_mut()
        .ok_or_else(|| malformed(component, "JSON-RPC must be an object"))?;
    if o.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(malformed(component, "JSON-RPC version must be 2.0"));
    }
    let mut unknown = 0;
    let envelope = if let Some(method) = o.get("method") {
        if o.contains_key("result") || o.contains_key("error") {
            return Err(malformed(component, "ambiguous request envelope"));
        }
        let name = method
            .as_str()
            .ok_or_else(|| malformed(component, "method must be a string"))?
            .to_owned();
        let mut params = o
            .get_mut("params")
            .map(Value::take)
            .unwrap_or_else(|| json!({}));
        if let Some((p, r)) = methods::lookup(&name) {
            if r.is_some() != o.contains_key("id") {
                return Err(malformed(component, "method direction mismatch"));
            }
            let (c, n) = project(p, params, component)?;
            params = c;
            unknown += n;
        } else if !params.is_object() && !params.is_array() {
            return Err(malformed(component, "invalid unknown method params"));
        }
        unknown += o
            .keys()
            .filter(|k| !["jsonrpc", "id", "method", "params"].contains(&k.as_str()))
            .count() as u64;
        if let Some(i) = o.get("id") {
            Envelope::Request {
                id: request_id(i, component)?,
                method: name,
                params,
            }
        } else {
            Envelope::Notification {
                method: name,
                params,
            }
        }
    } else {
        if !o.contains_key("id") {
            return Err(malformed(component, "response requires id"));
        }
        if o.contains_key("result") == o.contains_key("error") {
            return Err(malformed(
                component,
                "response requires exactly one result or error",
            ));
        }
        unknown += o
            .keys()
            .filter(|k| !["jsonrpc", "id", "result", "error"].contains(&k.as_str()))
            .count() as u64;
        if let Some(e) = o.get_mut("error") {
            let mut e = e.take();
            let eo = e
                .as_object()
                .ok_or_else(|| malformed(component, "error must be an object"))?;
            unknown += eo
                .keys()
                .filter(|k| !["code", "message", "data"].contains(&k.as_str()))
                .count() as u64;
            let data = e
                .get_mut("data")
                .map(Value::take)
                .ok_or_else(|| malformed(component, "error requires data"))?;
            let (data, n) = project("ErrorObject", data, component)?;
            unknown += n;
            e["data"] = data;
            let error: RpcError =
                serde_json::from_value(e).map_err(|e| malformed(component, e.to_string()))?;
            mapped(&error, component)?;
            let i = &o["id"];
            Envelope::Error {
                id: if i.is_null() {
                    None
                } else {
                    Some(id(i, component)?)
                },
                error,
            }
        } else {
            let mut result = o.get_mut("result").map(Value::take).unwrap_or_default();
            if let Some(method) = response_method {
                let (_, r) = methods::lookup(method)
                    .ok_or_else(|| malformed(component, "unknown response method"))?;
                let (c, n) = project(
                    r.ok_or_else(|| malformed(component, "notification response"))?,
                    result,
                    component,
                )?;
                result = c;
                unknown += n;
            }
            Envelope::Response {
                id: id(&o["id"], component)?,
                result,
            }
        }
    };
    Ok(Decoded {
        envelope,
        unknown_fields: unknown,
    })
}
pub fn unknown_request(id: Id, method: &str, component: &str) -> Envelope {
    Envelope::Error {
        id: Some(id),
        error: RpcError::protocol(
            constants::METHOD_NOT_FOUND,
            coded(
                constants::IPC_METHOD_NOT_FOUND,
                "unknown request method",
                [("component", component.into()), ("method", method.into())],
            ),
        ),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_number_rule_is_the_one_of_the_generated_json_value() {
        let numbers = [
            json!(0),
            json!(-0.0),
            json!(1.5),
            json!(-1e-300),
            json!(9007199254740991u64),
            json!(9007199254740992u64),
            json!(-9007199254740991i64),
            json!(-9007199254740992i64),
            json!(u64::MAX),
            json!(i64::MIN),
            json!(9007199254740991.0),
            json!(9007199254740992.0),
            json!(1e300),
            json!(f64::MAX),
            json!(4503599627370495.5),
        ];
        for n in numbers {
            for v in [
                n.clone(),
                json!([n.clone()]),
                json!({"a": {"b": [1, n.clone()]}}),
            ] {
                let generated = runtime::project("JsonValue", v.clone()).is_ok();
                assert_eq!(safe_numbers(&v), generated, "{v}");
            }
        }
    }

    #[test]
    fn nesting_stops_where_serde_json_stops_reading() {
        for levels in 120..=130 {
            let payload = (0..levels).fold(Value::Null, |inner, _| json!([inner]));
            assert_eq!(nesting(&payload, MAX_NESTING), levels.min(MAX_NESTING));
            // The envelope object holds the payload: one container more.
            let text = format!(
                r#"{{"result":{}}}"#,
                "[".repeat(levels) + &"]".repeat(levels)
            );
            let readable = serde_json::from_str::<Value>(&text).is_ok();
            assert_eq!(
                nesting(&payload, MAX_NESTING) < MAX_NESTING,
                readable,
                "{levels}"
            );
        }
    }

    #[test]
    fn members_are_written_in_the_order_of_json_macro() {
        let result = json!({"b": [1, 2.5, "x"], "a": null});
        let id = Id::String("z".into());
        let expected =
            serde_json::to_vec(&json!({"jsonrpc":"2.0","id":id,"result":result})).unwrap();
        let mut order = Map::new();
        order.insert("jsonrpc".into(), "2.0".into());
        order.insert("id".into(), value(&id, "test").unwrap());
        order.insert("result".into(), Value::Null);
        assert_eq!(write(&order, "result", &result, "test").unwrap(), expected);
    }
}
