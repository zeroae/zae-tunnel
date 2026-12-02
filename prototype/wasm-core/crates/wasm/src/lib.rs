//! Thin wasm-bindgen shim. The page owns the WebSocket; this only moves bytes.
use wasm_bindgen::prelude::*;
use zt_core::demo::Tunnel as Inner;

#[wasm_bindgen]
pub struct Tunnel(Inner);
#[wasm_bindgen]
impl Tunnel {
    #[wasm_bindgen(constructor)]
    pub fn new(seed: &[u8], token: &str, inner_host: &str) -> Tunnel {
        Tunnel(Inner::new(seed[..32].try_into().expect("32-byte seed"), token, inner_host))
    }
    pub fn open_frame(&mut self) -> Option<String> { self.0.take_open_frame().map(|b| String::from_utf8(b).unwrap()) }
    pub fn input(&mut self, now_ms: f64, frame: &[u8]) { self.0.input(now_ms as u64, frame) }
    pub fn next_tx(&mut self) -> Option<Vec<u8>> { self.0.poll_transmit() }
    pub fn next_event(&mut self) -> Option<String> { self.0.poll_app_event() }
    pub fn send_text(&mut self, t: &str) { self.0.send_text(t) }
    pub fn close(&mut self) { self.0.close() }
}
