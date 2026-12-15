//! 严格 JSON 读取：收集全部问题（JSON Pointer 定位），未知字段是错误而非警告
//! （交付格式不允许静默忽略内容）；以 `x-` 开头的键视为显式扩展。

use serde::Serialize;
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Issue {
    pub code: String,
    pub pointer: String,
    pub message: String,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct Issues {
    pub errors: Vec<Issue>,
    pub warnings: Vec<Issue>,
}

impl Issues {
    pub fn err(&mut self, code: &str, pointer: impl Into<String>, message: impl Into<String>) {
        self.errors.push(Issue { code: code.into(), pointer: pointer.into(), message: message.into() });
    }
    pub fn warn(&mut self, code: &str, pointer: impl Into<String>, message: impl Into<String>) {
        self.warnings.push(Issue { code: code.into(), pointer: pointer.into(), message: message.into() });
    }
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
    pub fn extend(&mut self, other: Issues) {
        self.errors.extend(other.errors);
        self.warnings.extend(other.warnings);
    }
}

pub fn ptr(base: &str, key: &str) -> String {
    format!("{base}/{}", key.replace('~', "~0").replace('/', "~1"))
}
pub fn ptr_i(base: &str, i: usize) -> String {
    format!("{base}/{i}")
}

pub struct Obj<'a> {
    pub map: &'a Map<String, Value>,
    pub ptr: String,
    used: Vec<&'a str>,
}

pub fn obj<'a>(v: &'a Value, p: &str, iss: &mut Issues) -> Option<Obj<'a>> {
    match v {
        Value::Object(map) => Some(Obj { map, ptr: p.to_string(), used: Vec::new() }),
        _ => {
            iss.err("wrong_type", p, "应为对象");
            None
        }
    }
}

impl<'a> Obj<'a> {
    pub fn p(&self, key: &str) -> String {
        ptr(&self.ptr, key)
    }
    pub fn has(&self, key: &str) -> bool {
        self.map.contains_key(key)
    }
    pub fn get(&mut self, key: &str) -> Option<&'a Value> {
        let (k, v) = self.map.get_key_value(key)?;
        self.used.push(k.as_str());
        Some(v)
    }
    pub fn req(&mut self, key: &str, iss: &mut Issues) -> Option<&'a Value> {
        let v = self.get(key);
        if v.is_none() {
            iss.err("missing_field", self.p(key), format!("缺少必填字段 `{key}`"));
        }
        v
    }
    /// 把指定键标记为已识别（例如能力检查单独处理的高级字段）。
    pub fn mark(&mut self, key: &str) {
        if let Some((k, _)) = self.map.get_key_value(key) {
            self.used.push(k.as_str());
        }
    }
    pub fn finish(self, iss: &mut Issues) {
        for k in self.map.keys() {
            if !k.starts_with("x-") && !self.used.contains(&k.as_str()) {
                iss.err("unknown_field", ptr(&self.ptr, k), format!("未知字段 `{k}`（交付格式不忽略未知内容；扩展请用 `x-` 前缀）"));
            }
        }
    }

    pub fn req_str(&mut self, key: &str, iss: &mut Issues) -> Option<&'a str> {
        let p = self.p(key);
        self.req(key, iss).and_then(|v| as_str(v, &p, iss))
    }
    pub fn opt_str(&mut self, key: &str, iss: &mut Issues) -> Option<&'a str> {
        let p = self.p(key);
        self.get(key).and_then(|v| as_str(v, &p, iss))
    }
    pub fn req_int(&mut self, key: &str, min: i64, max: i64, iss: &mut Issues) -> Option<i64> {
        let p = self.p(key);
        self.req(key, iss).and_then(|v| as_int(v, &p, min, max, iss))
    }
    pub fn opt_int(&mut self, key: &str, min: i64, max: i64, iss: &mut Issues) -> Option<Option<i64>> {
        let p = self.p(key);
        match self.get(key) {
            None => Some(None),
            Some(v) => as_int(v, &p, min, max, iss).map(Some),
        }
    }
    pub fn req_num(&mut self, key: &str, min: f64, max: f64, iss: &mut Issues) -> Option<f64> {
        let p = self.p(key);
        self.req(key, iss).and_then(|v| as_num(v, &p, min, max, iss))
    }
    pub fn opt_num(&mut self, key: &str, min: f64, max: f64, iss: &mut Issues) -> Option<Option<f64>> {
        let p = self.p(key);
        match self.get(key) {
            None => Some(None),
            Some(v) => as_num(v, &p, min, max, iss).map(Some),
        }
    }
    pub fn opt_bool(&mut self, key: &str, iss: &mut Issues) -> Option<Option<bool>> {
        let p = self.p(key);
        match self.get(key) {
            None => Some(None),
            Some(Value::Bool(b)) => Some(Some(*b)),
            Some(_) => {
                iss.err("wrong_type", p, "应为布尔值");
                None
            }
        }
    }
    pub fn req_vec3(&mut self, key: &str, min: f64, max: f64, iss: &mut Issues) -> Option<[f64; 3]> {
        let p = self.p(key);
        self.req(key, iss).and_then(|v| as_vec(v, &p, min, max, iss))
    }
    pub fn opt_vec3(&mut self, key: &str, min: f64, max: f64, iss: &mut Issues) -> Option<Option<[f64; 3]>> {
        let p = self.p(key);
        match self.get(key) {
            None => Some(None),
            Some(v) => as_vec(v, &p, min, max, iss).map(Some),
        }
    }
    pub fn req_arr(&mut self, key: &str, max: usize, iss: &mut Issues) -> Option<&'a Vec<Value>> {
        let p = self.p(key);
        self.req(key, iss).and_then(|v| as_arr(v, &p, max, iss))
    }
    pub fn opt_arr(&mut self, key: &str, max: usize, iss: &mut Issues) -> Option<&'a Vec<Value>> {
        let p = self.p(key);
        self.get(key).and_then(|v| as_arr(v, &p, max, iss))
    }
}

pub fn as_str<'a>(v: &'a Value, p: &str, iss: &mut Issues) -> Option<&'a str> {
    match v {
        Value::String(s) => Some(s),
        _ => {
            iss.err("wrong_type", p, "应为字符串");
            None
        }
    }
}

pub fn as_num(v: &Value, p: &str, min: f64, max: f64, iss: &mut Issues) -> Option<f64> {
    let Some(x) = v.as_f64().filter(|_| v.is_number()) else {
        iss.err("wrong_type", p, "应为数字");
        return None;
    };
    if !x.is_finite() || x < min || x > max {
        iss.err("out_of_range", p, format!("{x} 超出范围 [{min}, {max}]"));
        return None;
    }
    Some(x)
}

pub fn as_int(v: &Value, p: &str, min: i64, max: i64, iss: &mut Issues) -> Option<i64> {
    if !v.is_number() {
        iss.err("wrong_type", p, "应为整数");
        return None;
    }
    let x = match v.as_i64() {
        Some(x) => x,
        None => {
            let f = v.as_f64().unwrap_or(f64::NAN);
            if f.fract() != 0.0 || !f.is_finite() {
                iss.err("not_integer", p, format!("{f} 不是整数"));
                return None;
            }
            if f.abs() > 9.0e15 {
                iss.err("out_of_range", p, format!("{f} 超出范围 [{min}, {max}]"));
                return None;
            }
            f as i64
        }
    };
    if x < min || x > max {
        iss.err("out_of_range", p, format!("{x} 超出范围 [{min}, {max}]"));
        return None;
    }
    Some(x)
}

pub fn as_arr<'a>(v: &'a Value, p: &str, max: usize, iss: &mut Issues) -> Option<&'a Vec<Value>> {
    match v {
        Value::Array(a) if a.len() <= max => Some(a),
        Value::Array(a) => {
            iss.err("limit_exceeded", p, format!("数组长度 {} 超过上限 {max}", a.len()));
            None
        }
        _ => {
            iss.err("wrong_type", p, "应为数组");
            None
        }
    }
}

pub fn as_vec<const N: usize>(v: &Value, p: &str, min: f64, max: f64, iss: &mut Issues) -> Option<[f64; N]> {
    let Some(a) = v.as_array() else {
        iss.err("wrong_type", p, format!("应为 {N} 个数字的数组"));
        return None;
    };
    if a.len() != N {
        iss.err("wrong_type", p, format!("应为 {N} 个数字的数组，实际 {} 个", a.len()));
        return None;
    }
    let mut out = [0.0; N];
    let mut ok = true;
    for (i, x) in a.iter().enumerate() {
        match as_num(x, &ptr_i(p, i), min, max, iss) {
            Some(x) => out[i] = x,
            None => ok = false,
        }
    }
    ok.then_some(out)
}

/// `[A-Za-z0-9_]`… 等字符集校验。
pub fn charset_ok(s: &str, extra: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || extra.contains(c))
}

/// Minecraft 资源位置：命名空间 `[a-z0-9_.-]`，路径 `[a-z0-9_./-]`。
pub fn is_resource_location(s: &str) -> bool {
    match s.split_once(':') {
        Some((ns, path)) => {
            charset_ok(ns, "_.-")
                && charset_ok(path, "_./-")
                && !path.starts_with('/')
                && !path.ends_with('/')
                && !path.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..")
        }
        None => false,
    }
}

pub fn round6(x: f64) -> f64 {
    let r = (x * 1e6).round() / 1e6;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

pub fn num(x: f64) -> Value {
    let r = round6(x);
    if r.fract() == 0.0 && r.abs() < 1e15 {
        Value::from(r as i64)
    } else {
        Value::from(r)
    }
}

pub fn vec_json(v: &[f64]) -> Value {
    Value::Array(v.iter().map(|x| num(*x)).collect())
}
