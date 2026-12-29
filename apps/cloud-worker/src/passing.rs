//! Bodies the front only passes on. What a till sends and what its business answers go through
//! the front untouched, however large they are: copying them through here would cost most of
//! the 10 ms of processing a request has on the free plan.
//!
//! A body travels in a [`Slot`] beside the request or answer. Whoever reads it takes it out;
//! if it is still there at the end, Cloudflare moves it on by itself.

use axum::body::Body;
use axum::http::{HeaderMap, Request as ApiRequest, Response as ApiResponse};
use cloud_api::front::HostNote;
use futures_util::stream::{self, StreamExt};
use std::sync::{Arc, Mutex, PoisonError};
use worker::send::SendWrapper;
use worker::web_sys::ReadableStream;
use worker::{Headers, Request, RequestInit, Response, ResponseBody};

#[derive(Clone)]
struct Slot(Arc<Mutex<Option<SendWrapper<ReadableStream>>>>);

impl Slot {
    fn with(stream: ReadableStream) -> Self {
        Self(Arc::new(Mutex::new(Some(SendWrapper(stream)))))
    }

    fn take(&self) -> Option<ReadableStream> {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.take().map(|s| s.0)
    }

    /// The body, taken out when it is first read.
    fn body(&self) -> Body {
        let slot = self.clone();
        let taken = async move { slot.take().map_or_else(worker::Body::empty, worker::Body::new) };
        Body::from_stream(stream::once(taken).flatten())
    }
}

/// A request as Cloudflare hands it to the Worker, for the front's router.
pub fn arrived(req: &Request) -> worker::Result<ApiRequest<Body>> {
    let mut parts = ApiRequest::builder()
        .method(req.method().as_ref())
        .uri(req.inner().url())
        .body(())?
        .into_parts()
        .0;
    parts.headers = HeaderMap::from(req.headers());
    let body = match req.inner().body() {
        None => Body::empty(),
        Some(stream) => {
            let slot = Slot::with(stream);
            let body = slot.body();
            parts.extensions.insert(HostNote(Arc::new(slot)));
            body
        }
    };
    Ok(ApiRequest::from_parts(parts, body))
}

/// The front's request to a business, with the body as it arrived if nobody has read it.
pub fn request(mut req: ApiRequest<Body>) -> worker::Result<Request> {
    let untouched = req
        .extensions_mut()
        .remove::<HostNote>()
        .and_then(|note| note.0.downcast::<Slot>().ok())
        .and_then(|slot| slot.take());
    let Some(stream) = untouched else {
        return Request::try_from(req);
    };
    let mut init = RequestInit::new();
    init.with_method(req.method().as_str().to_owned().into())
        .with_headers(Headers::from(req.headers()))
        .with_body(Some(stream.into()));
    Request::new_with_init(&req.uri().to_string(), &init)
}

/// A business's answer, for the front.
pub fn received(res: Response) -> worker::Result<ApiResponse<Body>> {
    let slot = match res.body() {
        ResponseBody::Stream(stream) => Some(Slot::with(stream.clone())),
        _ => None,
    };
    let mut answer = ApiResponse::new(slot.as_ref().map_or_else(Body::empty, Slot::body));
    *answer.status_mut() = axum::http::StatusCode::from_u16(res.status_code())?;
    *answer.headers_mut() = HeaderMap::from(res.headers());
    if let Some(slot) = slot {
        answer.extensions_mut().insert(slot);
    }
    Ok(answer)
}

/// The front's answer to the caller.
pub fn response(mut res: ApiResponse<Body>) -> worker::Result<Response> {
    let untouched = res.extensions_mut().remove::<Slot>().and_then(|slot| slot.take());
    let Some(stream) = untouched else {
        return Response::try_from(res);
    };
    Ok(Response::from_body(ResponseBody::Stream(stream))?
        .with_status(res.status().as_u16())
        .with_headers(Headers::from(res.headers())))
}
