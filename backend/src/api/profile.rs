//! Profile pictures. Each account can upload one picture; it is cropped to a
//! square, resized to 256 px and stored as a JPEG under `<data_dir>/avatars`.
//! The version number changes on every upload so clients can cache by URL.

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{Value, json};

use crate::{
    auth::AuthUser,
    error::{ApiResult, AppError},
    state::AppState,
};

pub const MAX_AVATAR_UPLOAD: usize = 12 * 1024 * 1024;
const SIZE: u32 = 256;

fn avatar_path(state: &AppState, id: i64) -> std::path::PathBuf {
    state.cfg.data_dir.join("avatars").join(format!("{id}.jpg"))
}

/// A read-only link token (media links) may look at pictures but not change them.
fn require_writer(user: &AuthUser) -> ApiResult<()> {
    if user.token_scopes.as_ref().is_some_and(|s| s.iter().all(|x| x == "read")) {
        return Err(AppError::Forbidden("this sign-in can't change the profile".into()));
    }
    Ok(())
}

/// `GET /api/auth/profile`
pub async fn profile(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let (version, display): (i64, Option<String>) = sqlx::query_as("SELECT avatar_version, display_name FROM users WHERE id = ?")
        .bind(user.id)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(json!({ "id": user.id, "username": user.username, "displayName": display, "avatarVersion": version })))
}

/// Square crop from the middle, 256 px, JPEG.
pub fn make_avatar(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(bytes).map_err(|_| "that file isn't a picture Feather can read (use JPEG, PNG, WebP or GIF)".to_owned())?;
    let square = img.resize_to_fill(SIZE, SIZE, image::imageops::FilterType::Lanczos3).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
        .encode_image(&square)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// `PUT /api/auth/avatar` with the picture as the request body.
pub async fn upload(user: AuthUser, State(state): State<AppState>, body: Bytes) -> ApiResult<Json<Value>> {
    require_writer(&user)?;
    if body.is_empty() {
        return Err(AppError::BadRequest("choose a picture first".into()));
    }
    let jpeg = tokio::task::spawn_blocking(move || make_avatar(&body))
        .await
        .map_err(|e| AppError::Internal(e.into()))?
        .map_err(AppError::BadRequest)?;
    let path = avatar_path(&state, user.id);
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let tmp = path.with_extension("jpg.tmp");
    tokio::fs::write(&tmp, &jpeg).await?;
    tokio::fs::rename(&tmp, &path).await?;
    let (version,): (i64,) = sqlx::query_as("UPDATE users SET avatar_version = avatar_version + 1 WHERE id = ? RETURNING avatar_version")
        .bind(user.id)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(json!({ "avatarVersion": version })))
}

/// `DELETE /api/auth/avatar`
pub async fn remove(user: AuthUser, State(state): State<AppState>) -> ApiResult<StatusCode> {
    require_writer(&user)?;
    let _ = tokio::fs::remove_file(avatar_path(&state, user.id)).await;
    sqlx::query("UPDATE users SET avatar_version = 0 WHERE id = ?").bind(user.id).execute(&state.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/auth/avatar/{id}`: any signed-in account may see others' pictures.
pub async fn picture(_user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Response> {
    let bytes = tokio::fs::read(avatar_path(&state, id)).await.map_err(|_| AppError::NotFound)?;
    let mut r = bytes.into_response();
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=31536000, immutable"));
    Ok(r)
}

#[cfg(test)]
mod tests {
    #[test]
    fn avatar_is_square_256() {
        let img = image::RgbImage::from_pixel(400, 200, image::Rgb([200, 30, 30]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(img).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let out = super::make_avatar(&png).unwrap();
        let back = image::load_from_memory(&out).unwrap();
        assert_eq!((back.width(), back.height()), (256, 256));
        assert!(super::make_avatar(b"not an image").is_err());
    }
}
