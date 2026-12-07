use std::borrow::Cow;

use wry::http::{Request, Response, StatusCode, header};

include!(concat!(env!("OUT_DIR"), "/embedded_assets.rs"));

pub fn handle_protocol(request: Request<Vec<u8>>, default_html: &str) -> Response<Cow<'static, [u8]>> {
    let raw_path = request.uri().path();
    let req_path = if raw_path == "/" || raw_path.is_empty() {
        default_html
    } else {
        raw_path
    };

    if let Some((bytes, mime)) = lookup_asset(req_path).or_else(|| lookup_asset(default_html)) {
        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, mime)
            .body(Cow::Borrowed(bytes))
            .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[])))
    } else {
        Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Cow::Borrowed(b"Not found".as_slice()))
            .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[])))
    }
}
