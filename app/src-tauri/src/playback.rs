use super::{AppState, RANGE_LIMIT, VaultError, edit_vault, hex_decode};
use crate::vault::store::MediaInfo;
use tauri::{
    State,
    http::{Method, Request, Response, header},
    ipc,
};

#[tauri::command(async)]
pub fn vault_open_media(
    state: State<AppState>,
    id_hex: String,
    thumbnail: bool,
) -> Result<MediaInfo, VaultError> {
    let id = hex_decode(&id_hex)?;
    edit_vault(&state, |vault| vault.open_media(&id, thumbnail))
}

#[tauri::command(async)]
pub fn vault_close_media(state: State<AppState>, token: String) {
    let _ = edit_vault(&state, |vault| Ok(vault.close_media(&token)));
}

pub(crate) fn read(
    state: &AppState,
    token: &str,
    start: u64,
    end: u64,
) -> Result<Vec<u8>, VaultError> {
    loop {
        if let Some(bytes) = edit_vault(state, |vault| vault.media_step(token, start, end))? {
            return Ok(bytes);
        }
        std::thread::yield_now();
    }
}

#[tauri::command(async)]
pub fn vault_image_part(
    state: State<AppState>,
    token: String,
    offset: u64,
) -> Result<ipc::Response, VaultError> {
    let info = edit_vault(&state, |vault| vault.media_info(&token))?;
    if !info.mime.starts_with("image/") {
        return Err(VaultError::PreviewUnavailable);
    }
    let end = offset.saturating_add(RANGE_LIMIT).min(info.size);
    read(&state, &token, offset, end).map(ipc::Response::new)
}

// HTTP end offsets are inclusive. Internally use a half-open byte range.
fn range(value: &str, size: u64) -> Option<(u64, u64)> {
    let (from, to) = value.strip_prefix("bytes=")?.split_once('-')?;
    let (start, end) = if from.is_empty() {
        (size.saturating_sub(to.parse().ok()?), size)
    } else {
        let end = if to.is_empty() {
            size
        } else {
            to.parse::<u64>().ok()?.saturating_add(1).min(size)
        };
        (from.parse().ok()?, end)
    };
    (start < end).then(|| (start, end.min(start.saturating_add(RANGE_LIMIT))))
}

pub fn respond(state: &AppState, main: bool, request: Request<Vec<u8>>) -> Response<Vec<u8>> {
    let error = |code| {
        Response::builder()
            .status(code)
            .header(header::CACHE_CONTROL, "no-store")
            .body(Vec::new())
            .unwrap()
    };
    if !main || !matches!(*request.method(), Method::GET | Method::HEAD) {
        return error(403);
    }
    let token = request.uri().path().trim_start_matches('/');
    let Ok(info) = edit_vault(state, |vault| vault.media_info(token)) else {
        return error(404);
    };
    if !info.mime.starts_with("video/") {
        return error(404);
    }
    let mut response = Response::builder()
        .header(header::CACHE_CONTROL, "private, no-store")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, info.mime)
        .header("X-Content-Type-Options", "nosniff");
    if let Some(origin) = request.headers().get(header::ORIGIN) {
        let allowed = matches!(
            origin.as_bytes(),
            b"http://tauri.localhost" | b"https://tauri.localhost" | b"tauri://localhost"
        ) || (cfg!(debug_assertions) && origin == "http://localhost:1420");
        if !allowed {
            return error(403);
        }
        response = response.header(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    }
    if request.method() == Method::HEAD {
        return response
            .header(header::CONTENT_LENGTH, info.size)
            .body(Vec::new())
            .unwrap();
    }
    let (start, end) = if let Some(value) = request.headers().get(header::RANGE) {
        let Some(interval) = value.to_str().ok().and_then(|raw| range(raw, info.size)) else {
            return response
                .status(416)
                .header(header::CONTENT_RANGE, format!("bytes */{}", info.size))
                .body(Vec::new())
                .unwrap();
        };
        interval
    } else {
        (0, info.size.min(RANGE_LIMIT))
    };
    if request.headers().contains_key(header::RANGE) || end != info.size {
        response = response.status(206).header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{}/{}", end - 1, info.size),
        );
    }
    match read(state, token, start, end) {
        Ok(body) => response
            .header(header::CONTENT_LENGTH, body.len())
            .body(body)
            .unwrap(),
        Err(_) => error(404),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_open_closed_suffix_and_invalid_ranges() {
        assert_eq!(range("bytes=0-", RANGE_LIMIT * 3), Some((0, RANGE_LIMIT)));
        assert_eq!(range("bytes=4-7", 11), Some((4, 8)));
        assert_eq!(range("bytes=4-22", 11), Some((4, 11)));
        assert_eq!(range("bytes=-3", 11), Some((8, 11)));
        for raw in [
            "bytes=4-2",
            "bytes=11-",
            "bytes=-0",
            "bytes=0-1,4-5",
            "other",
        ] {
            assert_eq!(range(raw, 11), None);
        }
    }
}
