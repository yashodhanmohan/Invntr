//! The platform's own gzip and SHA-256, instead of doing them in WebAssembly.
//!
//! A Worker on the free plan has 10 ms of CPU per request. Unpacking and hashing a package in
//! WebAssembly cost far more than that; the runtime's `DecompressionStream` and `crypto.subtle`
//! do the same work natively. The results are byte-for-byte what `invntr-registry-core` computes
//! (the e2e test checks the registry's fingerprints against the kernel's).

use invntr_registry_core::{archive, fingerprint::Digests, Files, Refusal};
use worker::js_sys::{Array, Function, Reflect, Uint8Array};
use worker::wasm_bindgen::{JsCast, JsValue};
use worker::wasm_bindgen_futures::JsFuture;
use worker::{Error, Result};

fn js(e: JsValue) -> Error {
    Error::RustError(format!("{e:?}"))
}

fn get(o: &JsValue, k: &str) -> Result<JsValue> {
    Reflect::get(o, &JsValue::from_str(k)).map_err(js)
}

fn call(o: &JsValue, method: &str, args: &[JsValue]) -> Result<JsValue> {
    let f: Function = get(o, method)?.dyn_into().map_err(js)?;
    f.apply(o, &args.iter().collect::<Array>()).map_err(js)
}

fn construct(class: &str, args: &[JsValue]) -> Result<JsValue> {
    let c: Function = get(&worker::js_sys::global().into(), class)?.dyn_into().map_err(js)?;
    Reflect::construct(&c, &args.iter().collect::<Array>()).map_err(js)
}

/// Hex SHA-256 with `crypto.subtle`.
pub async fn sha256_hex(bytes: &[u8]) -> Result<String> {
    let subtle = get(&get(&worker::js_sys::global().into(), "crypto")?, "subtle")?;
    let data = Uint8Array::from(bytes);
    let p = call(&subtle, "digest", &[JsValue::from_str("SHA-256"), data.into()])?;
    let buf = JsFuture::from(worker::js_sys::Promise::from(p)).await.map_err(js)?;
    let out = Uint8Array::new(&buf).to_vec();
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

/// Each file's digest.
pub async fn digests(files: &Files) -> Result<Digests> {
    let mut out = Digests::new();
    for (k, v) in files {
        out.insert(k.clone(), sha256_hex(v).await?);
    }
    Ok(out)
}

/// Gunzip with `DecompressionStream`, stopping as soon as the output passes the unpacked limit.
pub async fn gunzip(data: &[u8]) -> Result<std::result::Result<Vec<u8>, Refusal>> {
    if let Err(r) = archive::check_size(data) {
        return Ok(Err(r));
    }
    let input = construct("Response", &[Uint8Array::from(data).into()])?;
    let ds = construct("DecompressionStream", &[JsValue::from_str("gzip")])?;
    let reader = call(&call(&get(&input, "body")?, "pipeThrough", &[ds])?, "getReader", &[])?;
    let mut out = Vec::new();
    loop {
        let step = match JsFuture::from(worker::js_sys::Promise::from(call(&reader, "read", &[])?)).await {
            Ok(s) => s,
            Err(_) => return Ok(Err(Refusal::new("the archive is not valid gzip"))),
        };
        if get(&step, "done")?.as_bool() == Some(true) {
            break;
        }
        let chunk: Uint8Array = get(&step, "value")?.dyn_into().map_err(js)?;
        if out.len() + chunk.length() as usize > archive::MAX_UNPACKED_BYTES {
            let _ = call(&reader, "cancel", &[]);
            return Ok(Err(Refusal::new(format!("the archive unpacks to more than {} bytes", archive::MAX_UNPACKED_BYTES))));
        }
        let at = out.len();
        out.resize(at + chunk.length() as usize, 0);
        chunk.copy_to(&mut out[at..]);
    }
    Ok(Ok(out))
}

/// A package unpacked natively: `(instrument name, files)`, or a refusal.
pub async fn read_package(data: &[u8]) -> Result<std::result::Result<(String, Files), Refusal>> {
    Ok(match gunzip(data).await? {
        Ok(tar) => archive::read_tar(&tar),
        Err(r) => Err(r),
    })
}
