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

fn b64url_decode(s: &str) -> std::result::Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in s.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            b'=' => continue,
            _ => return Err("invalid base64url".into()),
        };
        buf = (buf << 6) | (v as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}

/// Verify a GitHub Actions OIDC JWT (RS256) using WebCrypto `crypto.subtle` against a configured JWKS JSON string.
/// Returns `Ok(true)` only when signature, issuer, audience, repository, and expiry all verify cleanly.
pub async fn verify_github_oidc_jwt(token: &str, jwks_json: &str, allowed_repo: &str, expected_aud: &str, now_s: u64) -> Result<bool> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return Ok(false);
    }
    let (Ok(hdr_bytes), Ok(pay_bytes), Ok(sig_bytes)) = (b64url_decode(parts[0]), b64url_decode(parts[1]), b64url_decode(parts[2])) else {
        return Ok(false);
    };
    let (Ok(hdr), Ok(pay), Ok(jwks)) = (
        serde_json::from_slice::<serde_json::Value>(&hdr_bytes),
        serde_json::from_slice::<serde_json::Value>(&pay_bytes),
        serde_json::from_str::<serde_json::Value>(jwks_json),
    ) else {
        return Ok(false);
    };
    if hdr["alg"].as_str() != Some("RS256") {
        return Ok(false);
    }
    let Some(kid) = hdr["kid"].as_str() else { return Ok(false) };
    if pay["iss"].as_str() != Some("https://token.actions.githubusercontent.com") {
        return Ok(false);
    }
    let aud_ok = match &pay["aud"] {
        serde_json::Value::String(a) => a == expected_aud,
        serde_json::Value::Array(arr) => arr.iter().any(|x| x.as_str() == Some(expected_aud)),
        _ => false,
    };
    if !aud_ok || pay["repository"].as_str() != Some(allowed_repo) {
        return Ok(false);
    }
    let exp = pay["exp"].as_u64().unwrap_or(0);
    let nbf = pay["nbf"].as_u64().unwrap_or(0);
    if now_s > exp || (nbf > 0 && now_s + 60 < nbf) {
        return Ok(false);
    }
    let Some(jwk) = jwks["keys"].as_array().and_then(|ks| ks.iter().find(|k| k["kid"].as_str() == Some(kid))) else {
        return Ok(false);
    };
    let subtle = get(&get(&worker::js_sys::global().into(), "crypto")?, "subtle")?;
    let jwk_js = worker::js_sys::JSON::parse(&jwk.to_string()).map_err(js)?;
    let alg_js = worker::js_sys::JSON::parse(r#"{"name":"RSASSA-PKCS1-v1_5","hash":{"name":"SHA-256"}}"#).map_err(js)?;
    let usages = Array::of1(&JsValue::from_str("verify"));
    let key_p = call(&subtle, "importKey", &[JsValue::from_str("jwk"), jwk_js, alg_js.clone(), JsValue::from_bool(false), usages.into()])?;
    let key = match JsFuture::from(worker::js_sys::Promise::from(key_p)).await {
        Ok(k) => k,
        Err(_) => return Ok(false),
    };
    let signing_input = format!("{}.{}", parts[0], parts[1]);
    let ver_p = call(&subtle, "verify", &[alg_js, key, Uint8Array::from(sig_bytes.as_slice()).into(), Uint8Array::from(signing_input.as_bytes()).into()])?;
    match JsFuture::from(worker::js_sys::Promise::from(ver_p)).await {
        Ok(v) => Ok(v.as_bool() == Some(true)),
        Err(_) => Ok(false),
    }
}
