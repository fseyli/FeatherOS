//! Embedded frontend assets for `feather-installer` (serves `installer.html` as the root SPA).

use axum::{
    http::{StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../../../frontend/dist"]
struct Assets;

pub async fn serve(uri: Uri) -> Response {
    let raw = uri.path().trim_start_matches('/');
    let path = if raw.is_empty() || raw == "index.html" { "installer.html" } else { raw };

    if let Some(file) = Assets::get(path) {
        return asset_response(path, file.data.into_owned());
    }
    if !path.contains('.')
        && let Some(index) = Assets::get("installer.html")
    {
        return asset_response("installer.html", index.data.into_owned());
    }
    (StatusCode::NOT_FOUND, "not found").into_response()
}

fn asset_response(path: &str, bytes: Vec<u8>) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, mime.as_ref()), (header::CACHE_CONTROL, cache)],
        bytes,
    )
        .into_response()
}
