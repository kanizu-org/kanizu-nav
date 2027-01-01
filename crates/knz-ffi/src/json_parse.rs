//! Compact raw-JSON request parsers shared by `api`, `position` and `map`.
//!
//! Uses a single private value representation that preserves member order and
//! duplicate keys so known-field duplicates (including JSON-escaped equivalents)
//! are rejected with `invalid_request` before any field lookup or state mutation,
//! without per-struct `serde::Deserialize` monomorphization bloat.

use std::fmt;

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

use crate::api::ApiError;

pub(crate) enum JVal {
    Null,
    Bool(bool),
    I64(i64),
    U64(u64),
    F64(f64),
    Str(String),
    Arr(Vec<JVal>),
    Obj(Obj),
}

pub(crate) struct Obj(Vec<(String, JVal)>);

impl Obj {
    fn new() -> Self {
        Self(Vec::new())
    }

    pub(crate) fn get(&self, key: &str) -> Option<&JVal> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
}

impl JVal {
    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub(crate) fn as_bool(&self) -> Option<bool> {
        match *self {
            Self::Bool(b) => Some(b),
            _ => None,
        }
    }

    fn as_i64(&self) -> Option<i64> {
        match *self {
            Self::I64(n) => Some(n),
            Self::U64(n) => i64::try_from(n).ok(),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match *self {
            Self::U64(n) => Some(n),
            Self::I64(n) => u64::try_from(n).ok(),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match *self {
            Self::F64(v) => Some(v),
            Self::I64(n) => Some(n as f64),
            Self::U64(n) => Some(n as f64),
            _ => None,
        }
    }

    fn as_f32(&self) -> Option<f32> {
        match *self {
            Self::F64(v) => Some(v as f32),
            Self::I64(n) => Some(n as f32),
            Self::U64(n) => Some(n as f32),
            _ => None,
        }
    }

    fn as_obj(&self) -> Option<&Obj> {
        match self {
            Self::Obj(m) => Some(m),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[JVal]> {
        match self {
            Self::Arr(a) => Some(a.as_slice()),
            _ => None,
        }
    }
}

impl<'de> Deserialize<'de> for JVal {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct JValVisitor;

        impl<'de> Visitor<'de> for JValVisitor {
            type Value = JVal;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any valid JSON value")
            }

            fn visit_bool<E>(self, v: bool) -> Result<JVal, E> {
                Ok(JVal::Bool(v))
            }

            fn visit_i64<E>(self, v: i64) -> Result<JVal, E> {
                Ok(JVal::I64(v))
            }

            fn visit_u64<E>(self, v: u64) -> Result<JVal, E> {
                Ok(JVal::U64(v))
            }

            fn visit_f64<E>(self, v: f64) -> Result<JVal, E> {
                Ok(JVal::F64(v))
            }

            fn visit_str<E>(self, v: &str) -> Result<JVal, E> {
                Ok(JVal::Str(v.to_owned()))
            }

            fn visit_string<E>(self, v: String) -> Result<JVal, E> {
                Ok(JVal::Str(v))
            }

            fn visit_none<E>(self) -> Result<JVal, E> {
                Ok(JVal::Null)
            }

            fn visit_unit<E>(self) -> Result<JVal, E> {
                Ok(JVal::Null)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<JVal, A::Error> {
                let mut out = Vec::new();
                while let Some(v) = seq.next_element()? {
                    out.push(v);
                }
                Ok(JVal::Arr(out))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<JVal, A::Error> {
                let mut entries = Vec::new();
                while let Some((k, v)) = map.next_entry::<String, JVal>()? {
                    entries.push((k, v));
                }
                Ok(JVal::Obj(Obj(entries)))
            }
        }

        deserializer.deserialize_any(JValVisitor)
    }
}

#[inline(never)]
pub(crate) fn invalid(msg: &str) -> ApiError {
    ApiError::new("invalid_request", msg)
}

#[inline(never)]
fn duplicate_field(k: &str) -> ApiError {
    ApiError::new("invalid_request", format!("duplicate field `{k}`"))
}

#[inline(never)]
fn parse_obj_raw(payload: &[u8]) -> Result<Obj, ApiError> {
    match serde_json::from_slice::<JVal>(payload).map_err(|e| ApiError::new("invalid_request", e.to_string()))? {
        JVal::Obj(m) => Ok(m),
        _ => Err(invalid("expected object")),
    }
}

#[inline(never)]
fn check_fields(obj: &Obj, fields: &[&str], deny_unknown: bool) -> Result<(), ApiError> {
    debug_assert!(fields.len() <= 64);
    let mut seen = 0u64;
    for (k, _) in &obj.0 {
        if let Some(idx) = fields.iter().position(|f| *f == k.as_str()) {
            let bit = 1u64 << idx;
            if seen & bit != 0 {
                return Err(duplicate_field(k));
            }
            seen |= bit;
        } else if deny_unknown {
            return Err(invalid("unknown field"));
        }
    }
    Ok(())
}

#[inline(never)]
pub(crate) fn parse_obj(payload: &[u8], allowed: &[&str]) -> Result<Obj, ApiError> {
    let obj = parse_obj_raw(payload)?;
    check_fields(&obj, allowed, true)?;
    Ok(obj)
}

#[inline(never)]
pub(crate) fn parse_obj_known(payload: &[u8], known: &[&str]) -> Result<Obj, ApiError> {
    let obj = parse_obj_raw(payload)?;
    check_fields(&obj, known, false)?;
    Ok(obj)
}

#[inline(never)]
pub(crate) fn parse_obj_or_empty(payload: &[u8], allowed: &[&str]) -> Result<Obj, ApiError> {
    if payload.iter().all(u8::is_ascii_whitespace) {
        Ok(Obj::new())
    } else {
        parse_obj(payload, allowed)
    }
}

#[inline(never)]
pub(crate) fn check_obj<'a>(v: &'a JVal, allowed: &[&str], k: &str) -> Result<&'a Obj, ApiError> {
    let obj = v.as_obj().ok_or_else(|| invalid(k))?;
    check_fields(obj, allowed, true)?;
    Ok(obj)
}

#[inline(never)]
pub(crate) fn check_obj_known<'a>(v: &'a JVal, known: &[&str], k: &str) -> Result<&'a Obj, ApiError> {
    let obj = v.as_obj().ok_or_else(|| invalid(k))?;
    check_fields(obj, known, false)?;
    Ok(obj)
}

#[inline(never)]
pub(crate) fn req_obj<'a>(obj: &'a Obj, k: &str, allowed: &[&str]) -> Result<&'a Obj, ApiError> {
    let v = obj.get(k).ok_or_else(|| invalid(k))?;
    check_obj(v, allowed, k)
}

#[inline(never)]
pub(crate) fn opt_obj<'a>(obj: &'a Obj, k: &str, allowed: &[&str]) -> Result<Option<&'a Obj>, ApiError> {
    match obj.get(k) {
        None | Some(JVal::Null) => Ok(None),
        Some(v) => check_obj(v, allowed, k).map(Some),
    }
}

#[inline(never)]
pub(crate) fn opt_obj_known<'a>(obj: &'a Obj, k: &str, known: &[&str]) -> Result<Option<&'a Obj>, ApiError> {
    match obj.get(k) {
        None | Some(JVal::Null) => Ok(None),
        Some(v) => check_obj_known(v, known, k).map(Some),
    }
}

#[inline(never)]
pub(crate) fn req_str<'a>(obj: &'a Obj, k: &str) -> Result<&'a str, ApiError> {
    obj.get(k).and_then(JVal::as_str).ok_or_else(|| invalid(k))
}

#[inline(never)]
pub(crate) fn opt_str<'a>(obj: &'a Obj, k: &str) -> Result<Option<&'a str>, ApiError> {
    match obj.get(k) {
        None | Some(JVal::Null) => Ok(None),
        Some(JVal::Str(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(invalid(k)),
    }
}

#[inline(never)]
pub(crate) fn default_str<'a>(obj: &'a Obj, k: &str) -> Result<&'a str, ApiError> {
    match obj.get(k) {
        None => Ok(""),
        Some(JVal::Str(s)) => Ok(s.as_str()),
        Some(_) => Err(invalid(k)),
    }
}

#[inline(never)]
#[cfg(feature = "map")]
pub(crate) fn req_bool(obj: &Obj, k: &str) -> Result<bool, ApiError> {
    obj.get(k).and_then(JVal::as_bool).ok_or_else(|| invalid(k))
}

#[inline(never)]
pub(crate) fn opt_bool(obj: &Obj, k: &str) -> Result<Option<bool>, ApiError> {
    match obj.get(k) {
        None | Some(JVal::Null) => Ok(None),
        Some(JVal::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(invalid(k)),
    }
}

#[inline(never)]
pub(crate) fn default_bool(obj: &Obj, k: &str, default: bool) -> Result<bool, ApiError> {
    match obj.get(k) {
        None => Ok(default),
        Some(JVal::Bool(b)) => Ok(*b),
        Some(_) => Err(invalid(k)),
    }
}

#[inline(never)]
pub(crate) fn req_i64(obj: &Obj, k: &str) -> Result<i64, ApiError> {
    obj.get(k).and_then(JVal::as_i64).ok_or_else(|| invalid(k))
}

#[inline(never)]
pub(crate) fn default_i64(obj: &Obj, k: &str, default: i64) -> Result<i64, ApiError> {
    match obj.get(k) {
        None => Ok(default),
        Some(v) => v.as_i64().ok_or_else(|| invalid(k)),
    }
}

#[inline(never)]
#[cfg(feature = "map")]
pub(crate) fn req_u32(obj: &Obj, k: &str) -> Result<u32, ApiError> {
    obj.get(k).and_then(JVal::as_u64).and_then(|n| u32::try_from(n).ok()).ok_or_else(|| invalid(k))
}

#[inline(never)]
pub(crate) fn opt_u64(obj: &Obj, k: &str) -> Result<Option<u64>, ApiError> {
    match obj.get(k) {
        None | Some(JVal::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| invalid(k)),
    }
}

#[inline(never)]
pub(crate) fn opt_u32(obj: &Obj, k: &str) -> Result<Option<u32>, ApiError> {
    match opt_u64(obj, k)? {
        None => Ok(None),
        Some(n) => u32::try_from(n).map(Some).map_err(|_| invalid(k)),
    }
}

#[inline(never)]
pub(crate) fn opt_usize(obj: &Obj, k: &str) -> Result<Option<usize>, ApiError> {
    match opt_u64(obj, k)? {
        None => Ok(None),
        Some(n) => usize::try_from(n).map(Some).map_err(|_| invalid(k)),
    }
}

#[inline(never)]
#[cfg(feature = "map")]
pub(crate) fn req_f32(obj: &Obj, k: &str) -> Result<f32, ApiError> {
    obj.get(k).and_then(JVal::as_f32).ok_or_else(|| invalid(k))
}

#[inline(never)]
pub(crate) fn opt_f64(obj: &Obj, k: &str) -> Result<Option<f64>, ApiError> {
    match obj.get(k) {
        None | Some(JVal::Null) => Ok(None),
        Some(v) => v.as_f64().map(Some).ok_or_else(|| invalid(k)),
    }
}

#[inline(never)]
pub(crate) fn opt_f32(obj: &Obj, k: &str) -> Result<Option<f32>, ApiError> {
    match obj.get(k) {
        None | Some(JVal::Null) => Ok(None),
        Some(v) => v.as_f32().map(Some).ok_or_else(|| invalid(k)),
    }
}

#[inline(never)]
pub(crate) fn req_arr<'a>(obj: &'a Obj, k: &str) -> Result<&'a [JVal], ApiError> {
    obj.get(k).and_then(JVal::as_array).ok_or_else(|| invalid(k))
}

/// `obj[k]`: an array of objects, each with only `allowed` fields.
#[inline(never)]
pub(crate) fn req_obj_arr<'a>(obj: &'a Obj, k: &str, allowed: &[&str]) -> Result<Vec<&'a Obj>, ApiError> {
    req_arr(obj, k)?.iter().map(|v| check_obj(v, allowed, k)).collect()
}

#[inline(never)]
pub(crate) fn parse_vec_str(arr: &[JVal], k: &str) -> Result<Vec<String>, ApiError> {
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        out.push(item.as_str().ok_or_else(|| invalid(k))?.to_owned());
    }
    Ok(out)
}

#[inline(never)]
#[cfg(feature = "map")]
pub(crate) fn req_vec_str(obj: &Obj, k: &str) -> Result<Vec<String>, ApiError> {
    parse_vec_str(req_arr(obj, k)?, k)
}

#[inline(never)]
pub(crate) fn default_vec_str(obj: &Obj, k: &str) -> Result<Vec<String>, ApiError> {
    match obj.get(k) {
        None => Ok(Vec::new()),
        Some(JVal::Arr(a)) => parse_vec_str(a, k),
        Some(_) => Err(invalid(k)),
    }
}
