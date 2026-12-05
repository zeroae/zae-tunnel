//! HTTP/1.1 and WebSocket in the client's role, over a stream that the driver moves
//! the bytes of (`zae-tunnel-http`): one request and its response, or one WebSocket.
//!
//! A header's value is text whose every character is one byte, as a JavaScript
//! `ByteString` is, in both directions.

use serde_json::{Value, json};
use zae_tunnel_http::{
    Error, Event, Exchange, Message, RequestBody, SendError, WebSocket, WebSocketEvent,
    http::{HeaderName, HeaderValue, Request},
};

use super::{input, json_input, output, output_json, random};

/// A WebSocket whose masks come from the binding's randomness.
pub type Socket = WebSocket<fn(&mut [u8])>;

/// A request's head, as the driver describes it: `{"method", "url", "headers": [[name,
/// value]]}`. `url` is absolute; the request line has its path and query, and its
/// authority is the `host` where the headers name none.
fn request(head: &Value) -> Result<Request<()>, String> {
    let text = |name: &str| head.get(name).and_then(Value::as_str);
    let mut request = Request::builder()
        .method(text("method").ok_or("no method")?)
        .uri(text("url").ok_or("no URL")?);
    let headers = head.get("headers").and_then(Value::as_array);
    for pair in headers.into_iter().flatten() {
        let (Some(name), Some(value)) = (pair.get(0).and_then(Value::as_str), pair.get(1)) else {
            return Err("a header that is not a name and a value".into());
        };
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| "a header's name")?;
        let bytes = value
            .as_str()
            .and_then(byte_string)
            .ok_or("a header's value")?;
        let value = HeaderValue::from_bytes(&bytes).map_err(|_| "a header's value")?;
        request = request.header(name, value);
    }
    request
        .body(())
        .map_err(|error| format!("not valid: {error}"))
}

/// The bytes of text whose every character is one byte.
fn byte_string(text: &str) -> Option<Vec<u8>> {
    text.chars().map(|c| u8::try_from(c).ok()).collect()
}

/// Bytes as text whose every character is one byte.
fn text_of(bytes: &[u8]) -> String {
    bytes.iter().map(|&byte| char::from(byte)).collect()
}

/// Says why, and that it failed.
fn why(error: impl std::fmt::Display) -> i32 {
    output(error.to_string().as_bytes());
    -1
}

/// # Safety
///
/// `exchange` is one that [`zt_exchange`] made and [`zt_exchange_free`] did not free,
/// as for every function that takes one.
unsafe fn exchange<'a>(exchange: *mut Exchange) -> &'a mut Exchange {
    // SAFETY: as the caller promises.
    unsafe { &mut *exchange }
}

/// A request, with its head as JSON in the input buffer (see [`request`]) and its body
/// in `"body"`: null for none, `"chunked"`, or its length. Null where it cannot be
/// sent, and why in the output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn zt_exchange(length: usize) -> *mut Exchange {
    let made = json_input(length).ok_or_else(|| "no request".to_owned());
    let made = made.and_then(|head| {
        let body = match head.get("body") {
            None | Some(Value::Null) => RequestBody::None,
            Some(Value::String(chunked)) if chunked == "chunked" => RequestBody::Chunked,
            Some(length) => RequestBody::Length(length.as_u64().ok_or("a body's length")?),
        };
        Exchange::new(&request(&head)?, body).map_err(|error| error.to_string())
    });
    match made {
        Ok(exchange) => Box::into_raw(Box::new(exchange)),
        Err(error) => {
            why(error);
            std::ptr::null_mut()
        }
    }
}

/// Frees an exchange.
///
/// # Safety
///
/// See [`exchange`]; it is not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_exchange_free(exchange: *mut Exchange) {
    // SAFETY: as the caller promises.
    drop(unsafe { Box::from_raw(exchange) });
}

/// Takes what fits of the body in the input buffer, and says how much that was. -1
/// where it cannot, and why in the output buffer.
///
/// # Safety
///
/// See [`exchange`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_exchange_write(exchange: *mut Exchange, length: usize) -> i32 {
    // SAFETY: as the caller promises.
    let exchange = unsafe { self::exchange(exchange) };
    match exchange.write_body(&input(length)) {
        Ok(taken) => i32::try_from(taken).unwrap_or(i32::MAX),
        Err(error) => why(error),
    }
}

/// The body is whole. -1 where it is not as it said, and why in the output buffer.
///
/// # Safety
///
/// See [`exchange`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_exchange_finish(exchange: *mut Exchange) -> i32 {
    // SAFETY: as the caller promises.
    match unsafe { self::exchange(exchange) }.finish_body() {
        Ok(()) => 0,
        Err(error) => why(error),
    }
}

/// Puts the bytes to write to the stream in the output buffer, and says how many.
///
/// # Safety
///
/// See [`exchange`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_exchange_to_send(exchange: *mut Exchange) -> usize {
    // SAFETY: as the caller promises.
    let to_send = unsafe { self::exchange(exchange) }.to_send();
    output(to_send);
    to_send.len()
}

/// The stream took so many of the bytes to send.
///
/// # Safety
///
/// See [`exchange`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_exchange_sent(exchange: *mut Exchange, count: usize) {
    // SAFETY: as the caller promises.
    unsafe { self::exchange(exchange) }.sent(count);
}

/// Takes what fits of the bytes in the input buffer, read from the stream, and says
/// how many.
///
/// # Safety
///
/// See [`exchange`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_exchange_receive(exchange: *mut Exchange, length: usize) -> usize {
    // SAFETY: as the caller promises.
    unsafe { self::exchange(exchange) }.receive(&input(length))
}

/// The stream has ended.
///
/// # Safety
///
/// See [`exchange`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_exchange_receive_end(exchange: *mut Exchange) {
    // SAFETY: as the caller promises.
    unsafe { self::exchange(exchange) }.receive_end();
}

/// What came back next: 0 nothing until more is received; 1 the response's head, as
/// JSON in the output buffer, `{"status", "reason", "headers": [[name, value]]}`; 2
/// bytes of its body, in the output buffer; 3 its end. -1 where it failed, and why in
/// the output buffer; it fails the same from then on.
///
/// # Safety
///
/// See [`exchange`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_exchange_next(exchange: *mut Exchange) -> i32 {
    // SAFETY: as the caller promises.
    match unsafe { self::exchange(exchange) }.next_event() {
        Ok(None) => 0,
        Ok(Some(Event::Response(response))) => {
            let headers = response.headers.iter();
            let headers =
                headers.map(|(name, value)| json!([name.as_str(), text_of(value.as_bytes())]));
            output_json(&json!({
                "status": response.status.as_u16(),
                "reason": text_of(response.reason.as_bytes()),
                "headers": headers.collect::<Vec<_>>(),
            }));
            1
        }
        Ok(Some(Event::Body(bytes))) => {
            output(&bytes);
            2
        }
        Ok(Some(Event::End)) => 3,
        Err(error) => why(error),
    }
}

/// # Safety
///
/// `socket` is one that [`zt_websocket`] made and [`zt_websocket_free`] did not free,
/// as for every function that takes one.
unsafe fn socket<'a>(socket: *mut Socket) -> &'a mut Socket {
    // SAFETY: as the caller promises.
    unsafe { &mut *socket }
}

/// A WebSocket, with its request's head as JSON in the input buffer (see [`request`],
/// with the method `GET`) and the subprotocols the app speaks in `"protocols"`. Null
/// where it cannot be asked for, and why in the output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn zt_websocket(length: usize) -> *mut Socket {
    let made = json_input(length).ok_or_else(|| "no request".to_owned());
    let made = made.and_then(|head| {
        let protocols = head.get("protocols").and_then(Value::as_array);
        let protocols: Option<Vec<&str>> =
            protocols.into_iter().flatten().map(Value::as_str).collect();
        let protocols = protocols.ok_or("a subprotocol that is no text")?;
        let random: fn(&mut [u8]) = random;
        Socket::new(&request(&head)?, &protocols, random).map_err(|error| error.to_string())
    });
    match made {
        Ok(socket) => Box::into_raw(Box::new(socket)),
        Err(error) => {
            why(error);
            std::ptr::null_mut()
        }
    }
}

/// Frees a WebSocket.
///
/// # Safety
///
/// See [`socket`]; it is not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_websocket_free(socket: *mut Socket) {
    // SAFETY: as the caller promises.
    drop(unsafe { Box::from_raw(socket) });
}

/// Puts the bytes to write to the stream in the output buffer, and says how many.
///
/// # Safety
///
/// See [`socket`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_websocket_to_send(socket: *mut Socket) -> usize {
    // SAFETY: as the caller promises.
    let to_send = unsafe { self::socket(socket) }.to_send();
    output(to_send);
    to_send.len()
}

/// The stream took so many of the bytes to send.
///
/// # Safety
///
/// See [`socket`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_websocket_sent(socket: *mut Socket, count: usize) {
    // SAFETY: as the caller promises.
    unsafe { self::socket(socket) }.sent(count);
}

/// Takes what fits of the bytes in the input buffer, read from the stream, and says
/// how many.
///
/// # Safety
///
/// See [`socket`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_websocket_receive(socket: *mut Socket, length: usize) -> usize {
    // SAFETY: as the caller promises.
    unsafe { self::socket(socket) }.receive(&input(length))
}

/// The stream has ended.
///
/// # Safety
///
/// See [`socket`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_websocket_receive_end(socket: *mut Socket) {
    // SAFETY: as the caller promises.
    unsafe { self::socket(socket) }.receive_end();
}

/// Takes the message in the input buffer, text where `binary` is 0: 0 where it was
/// taken, 1 where what waits to go out leaves no room for it yet, and 2 where the
/// WebSocket is not open.
///
/// # Safety
///
/// See [`socket`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_websocket_send(socket: *mut Socket, binary: u32, length: usize) -> i32 {
    // SAFETY: as the caller promises.
    let socket = unsafe { self::socket(socket) };
    let bytes = input(length);
    let message = if binary == 0 {
        match String::from_utf8(bytes) {
            Ok(text) => Message::Text(text),
            Err(_) => return 2,
        }
    } else {
        Message::Binary(bytes)
    };
    match socket.send(message) {
        Ok(()) => 0,
        Err(SendError::Full(_)) => 1,
        Err(SendError::NotOpen) => 2,
    }
}

/// How many bytes of messages were taken and have not all gone out.
///
/// # Safety
///
/// See [`socket`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_websocket_buffered(socket: *mut Socket) -> f64 {
    // SAFETY: as the caller promises.
    unsafe { self::socket(socket) }.buffered_amount() as f64
}

/// Closes the WebSocket, with a code, or none where it is negative, and the reason in
/// the input buffer. -1 where it cannot, and why in the output buffer.
///
/// # Safety
///
/// See [`socket`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_websocket_close(socket: *mut Socket, code: i32, length: usize) -> i32 {
    // SAFETY: as the caller promises.
    let socket = unsafe { self::socket(socket) };
    let reason = String::from_utf8(input(length)).unwrap_or_default();
    let close = u16::try_from(code).ok().map(|code| (code, reason.as_str()));
    match socket.close(close) {
        Ok(()) => 0,
        Err(error) => why(error),
    }
}

/// 1 where nothing more comes in or goes out, so that the stream may be closed.
///
/// # Safety
///
/// See [`socket`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_websocket_finished(socket: *mut Socket) -> i32 {
    // SAFETY: as the caller promises.
    i32::from(unsafe { self::socket(socket) }.is_finished())
}

/// What came in next: 0 nothing until more is received; 1 the WebSocket opened, with
/// `{"protocol"}` as JSON in the output buffer; 2 a text message and 3 a binary one, in
/// the output buffer; 4 a pong; 5 the peer closed it, with `{"code", "reason"}` as JSON
/// in the output buffer. -1 where it failed, with `{"why", "status"}` as JSON in the
/// output buffer, the status where the app answered with a response of its own; it
/// fails the same from then on.
///
/// # Safety
///
/// See [`socket`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_websocket_next(socket: *mut Socket) -> i32 {
    // SAFETY: as the caller promises.
    match unsafe { self::socket(socket) }.next_event() {
        Ok(None) => 0,
        Ok(Some(WebSocketEvent::Open { protocol })) => {
            output_json(&json!({ "protocol": protocol }));
            1
        }
        Ok(Some(WebSocketEvent::Message(Message::Text(text)))) => {
            output(text.as_bytes());
            2
        }
        Ok(Some(WebSocketEvent::Message(Message::Binary(bytes)))) => {
            output(&bytes);
            3
        }
        Ok(Some(WebSocketEvent::Pong(_))) => 4,
        Ok(Some(WebSocketEvent::Closed { code, reason })) => {
            output_json(&json!({ "code": code, "reason": reason }));
            5
        }
        Err(error) => {
            let status = match &error {
                Error::NotUpgraded(response) => Some(response.status.as_u16()),
                _ => None,
            };
            output_json(&json!({ "why": error.to_string(), "status": status }));
            -1
        }
    }
}
