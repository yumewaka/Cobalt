//! Reading a keystroke without trusting that there was one.
//!
//! `KeyboardEvent.key` is described as always present, and `web_sys` types it
//! as `String` accordingly. **It is not always present.** A browser filling a
//! field from its own store — autocomplete, a password manager — raises a
//! `keydown` that carries no `key`, and asking for it then tears the whole
//! application down with 「Cannot read properties of undefined」.
//!
//! Every keyboard handler in cobalt reads through here, so a keystroke that
//! nobody typed is simply a keystroke that matches nothing.

/// The key of a keystroke, or an empty string when the event carries none.
///
/// An empty string is the right answer rather than an error: a handler asks
/// 「is this Escape?」, and the answer for an event with no key is 「no」.
#[cfg(feature = "hydrate")]
#[must_use]
pub fn key_of(event: &web_sys::KeyboardEvent) -> String {
    use wasm_bindgen::JsCast;

    // `event.key()` is what panics, so the property is read directly and the
    // absent case is handled instead of being assumed away.
    js_sys::Reflect::get(
        event.unchecked_ref::<wasm_bindgen::JsValue>(),
        &wasm_bindgen::JsValue::from_str("key"),
    )
    .ok()
    .and_then(|value| value.as_string())
    .unwrap_or_default()
}

/// The server build never sees a keystroke.
#[cfg(not(feature = "hydrate"))]
#[must_use]
pub fn key_of(_event: &web_sys::KeyboardEvent) -> String {
    String::new()
}
