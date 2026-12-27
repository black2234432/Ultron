//! The dashboard's single door into ultron.exe: Tauri's `call` command with a method name and its arguments
//! (`Ultron::call` in ultron-core). Opened in a normal browser there is no Tauri: a demo with made-up data answers.
use crate::demo::Demo;
use crate::util::win;
use serde_json::{json, Value};
use std::cell::RefCell;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

pub enum Api {
    Tauri,
    Demo(Box<RefCell<Demo>>),
}

/// Tauri's invoke function, when the page runs inside ultron.exe.
fn tauri() -> Option<(JsValue, js_sys::Function)> {
    let internals = js_sys::Reflect::get(&win(), &JsValue::from_str("__TAURI_INTERNALS__")).ok()?;
    if internals.is_undefined() || internals.is_null() {
        return None;
    }
    let invoke = js_sys::Reflect::get(&internals, &JsValue::from_str("invoke")).ok()?.dyn_into().ok()?;
    Some((internals, invoke))
}

pub fn in_tauri() -> bool {
    tauri().is_some()
}

fn to_js(v: &Value) -> JsValue {
    js_sys::JSON::parse(&v.to_string()).unwrap_or(JsValue::NULL)
}

fn from_js(v: &JsValue) -> Value {
    if v.is_undefined() {
        return Value::Null;
    }
    js_sys::JSON::stringify(v).ok().and_then(|s| s.as_string()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)
}

fn js_error(e: JsValue) -> String {
    e.as_string().unwrap_or_else(|| from_js(&e).to_string())
}

impl Api {
    /// `api.method(args…)`: what Rust answered, or why it failed.
    pub async fn try_call(&self, method: &str, args: Vec<Value>) -> Result<Value, String> {
        match self {
            Api::Demo(d) => {
                if method == "send_message" {
                    // it thinks for a moment, as a real AI does (?think=ms)
                    d.borrow_mut().stop = false;
                    let ms = crate::util::param("think").and_then(|v| v.parse::<u32>().ok()).unwrap_or(1200);
                    for _ in 0..ms / 50 {
                        crate::util::sleep(50).await;
                        if d.borrow().stop { break }
                    }
                }
                let r = d.borrow_mut().call(method, &args);
                Ok(r)
            }
            Api::Tauri => {
                let (internals, invoke) = tauri().ok_or("Tauri is gone")?;
                let payload = to_js(&json!({ "method": method, "args": args }));
                let promise = invoke.call2(&internals, &JsValue::from_str("call"), &payload).map_err(js_error)?;
                let answer = JsFuture::from(js_sys::Promise::from(promise)).await.map_err(js_error)?;
                Ok(from_js(&answer))
            }
        }
    }

    pub fn is_demo(&self) -> bool {
        matches!(self, Api::Demo(_))
    }
}
