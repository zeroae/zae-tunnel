//! What a caller may ask for, and what goes out for it.

mod common;

use common::{builder, request};
use zae_tunnel_http::{
    Error, Exchange, RequestBody,
    http::{Method, Request},
};

/// What goes out for a request with this body.
fn sent(request: &Request<()>, body: RequestBody) -> Result<String, Error> {
    let exchange = Exchange::new(request, body)?;
    Ok(String::from_utf8(exchange.to_send().to_vec()).unwrap())
}

#[test]
fn a_request_goes_out_with_its_path_host_and_headers() {
    let get = builder("GET", "/a/b?c=d%20e")
        .header("X-Twice", "1")
        .header("X-Twice", "2")
        .body(())
        .unwrap();
    assert_eq!(
        sent(&get, RequestBody::None).unwrap(),
        "GET /a/b?c=d%20e HTTP/1.1\r\nhost: device:8080\r\nconnection: close\r\n\
         x-twice: 1\r\nx-twice: 2\r\n\r\n",
    );

    let bare = Request::get("http://device").body(()).unwrap();
    assert_eq!(
        sent(&bare, RequestBody::None).unwrap(),
        "GET / HTTP/1.1\r\nhost: device\r\nconnection: close\r\n\r\n",
    );
}

#[test]
fn a_host_header_goes_out_in_place_of_the_hosts_name() {
    let get = builder("GET", "/").header("host", "app").body(()).unwrap();
    assert_eq!(
        sent(&get, RequestBody::None).unwrap(),
        "GET / HTTP/1.1\r\nhost: app\r\nconnection: close\r\n\r\n",
    );
    let path = Request::get("/").header("host", "app").body(()).unwrap();
    assert_eq!(
        sent(&path, RequestBody::None).unwrap(),
        "GET / HTTP/1.1\r\nhost: app\r\nconnection: close\r\n\r\n",
    );
}

#[test]
fn a_method_that_expects_a_body_says_when_it_has_none() {
    for (method, says) in [("POST", true), ("PUT", true), ("GET", false)] {
        let head = sent(&request(method, "/"), RequestBody::None).unwrap();
        assert_eq!(head.contains("content-length: 0\r\n"), says, "{head}");
    }
}

#[test]
fn a_request_http_cannot_carry_is_refused() {
    let mut requests = vec![
        Request::get("/no-host").body(()).unwrap(),
        Request::builder()
            .method(Method::CONNECT)
            .uri("device:8080")
            .body(())
            .unwrap(),
        Request::get("http://name:password@device/")
            .body(())
            .unwrap(),
        builder("GET", "/")
            .header("host", "a")
            .header("host", "b")
            .body(())
            .unwrap(),
    ];
    for name in [
        "connection",
        "content-length",
        "expect",
        "transfer-encoding",
        "upgrade",
    ] {
        requests.push(builder("POST", "/").header(name, "1").body(()).unwrap());
    }
    for request in requests {
        let refused = sent(&request, RequestBody::None);
        assert!(
            matches!(refused, Err(Error::Invalid(_))),
            "{request:?} gave {refused:?}"
        );
    }
}

#[test]
fn a_body_goes_out_as_it_fits_and_as_long_as_it_said() {
    let post = request("POST", "/");
    let mut exchange = Exchange::new(&post, RequestBody::Length(3)).unwrap();
    exchange.sent(exchange.to_send().len());

    assert_eq!(exchange.write_body(b"ab"), Ok(2));
    assert!(matches!(exchange.finish_body(), Err(Error::Invalid(_))));
    assert!(matches!(exchange.write_body(b"cd"), Err(Error::Invalid(_))));
    assert_eq!(exchange.write_body(b"c"), Ok(1));
    assert_eq!(exchange.finish_body(), Ok(()));
    assert_eq!(exchange.finish_body(), Ok(()));
    assert_eq!(exchange.to_send(), b"abc");
}

#[test]
fn a_chunked_body_goes_out_in_chunks_and_ends_once() {
    let post = request("POST", "/");
    let mut exchange = Exchange::new(&post, RequestBody::Chunked).unwrap();
    exchange.sent(exchange.to_send().len());

    assert_eq!(exchange.write_body(b"0123456789"), Ok(10));
    assert_eq!(exchange.write_body(b""), Ok(0));
    assert_eq!(exchange.write_body(b"b"), Ok(1));
    assert_eq!(exchange.finish_body(), Ok(()));
    assert_eq!(exchange.finish_body(), Ok(()));
    assert!(matches!(exchange.write_body(b"c"), Err(Error::Invalid(_))));
    assert_eq!(
        exchange.to_send(),
        b"a\r\n0123456789\r\n1\r\nb\r\n0\r\n\r\n"
    );
}

#[test]
fn a_request_with_no_body_takes_none() {
    let mut exchange = Exchange::new(&request("GET", "/"), RequestBody::None).unwrap();
    assert_eq!(exchange.write_body(b""), Ok(0));
    assert!(matches!(exchange.write_body(b"a"), Err(Error::Invalid(_))));
    assert_eq!(exchange.finish_body(), Ok(()));
}
