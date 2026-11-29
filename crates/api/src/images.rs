use axum::Json;
use axum::body::{Body, to_bytes};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use nullradix_app::AppError;
use nullradix_domain::IMAGE_MAX_BYTES;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::themes::ASSET_CSP;
use crate::{API_PREFIX, ApiError, ApiPath, ApiState, Problem};

/// A stored image and the address to link it with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImageDto {
    /// File name: the SHA-256 of the bytes and the ending of the kind.
    pub name: String,
    /// Address below this origin, ready for a Markdown image.
    pub url: String,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Path)]
pub(crate) struct ImagePath {
    /// File name as the upload returned it.
    name: String,
}

#[utoipa::path(
    post,
    path = "/images",
    tag = "images",
    request_body(
        content = Vec<u8>,
        content_type = "application/octet-stream",
        description = "A PNG, JPEG or WebP image of at most 5 MiB; the kind is read from the bytes"
    ),
    responses(
        (status = 201, description = "Stored, or already there with the same bytes", body = ImageDto,
            headers(("Location" = String, description = "URL of the image"))),
        (status = 401, body = Problem),
        (status = 422, description = "`image-invalid` (empty or not a PNG, JPEG or WebP) or `image-too-large` above 5 MiB", body = Problem),
        (status = 503, description = "`image-store-full`: the store holds 20000 files or 1 GiB", body = Problem),
    )
)]
pub(crate) async fn upload_image(
    State(state): State<ApiState>,
    body: Body,
) -> Result<(StatusCode, HeaderMap, Json<ImageDto>), ApiError> {
    // one byte above the limit tells an image at the limit from a larger one
    let bytes = to_bytes(body, IMAGE_MAX_BYTES + 1)
        .await
        .map_err(|_| too_large())?;
    let name = state.images.upload(bytes.to_vec()).await?;
    let dto = ImageDto {
        url: format!("{API_PREFIX}/images/{name}"),
        name: name.file_name(),
    };
    let mut headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(&dto.url) {
        headers.insert(header::LOCATION, value);
    }
    Ok((StatusCode::CREATED, headers, Json(dto)))
}

fn too_large() -> AppError {
    AppError::invalid(
        "image-too-large",
        format!("the image is larger than {IMAGE_MAX_BYTES} bytes"),
    )
}

#[utoipa::path(
    get,
    path = "/images/{name}",
    tag = "images",
    params(ImagePath),
    responses(
        (status = 200, description = "The image; a page of this origin loads it with the session cookie alone", content_type = "image/*", body = Vec<u8>),
        (status = 401, body = Problem),
        (status = 404, description = "`image-not-found`", body = Problem),
        (status = 422, description = "`image-name-invalid`", body = Problem),
    )
)]
pub(crate) async fn image(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<ImagePath>,
) -> Result<Response, ApiError> {
    let image = state.images.get(&path.name).await?;
    Ok((
        [
            (header::CONTENT_TYPE, image.name.kind().content_type()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_SECURITY_POLICY, ASSET_CSP),
            // the name is the checksum: the bytes never change
            (
                header::CACHE_CONTROL,
                "private, max-age=31536000, immutable",
            ),
        ],
        image.data,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode, header};
    use tower::ServiceExt;

    use crate::tests::{as_person, bearer, open_session, send, test_api, without_key};

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

    #[tokio::test]
    async fn a_pasted_image_is_stored_once_and_served_by_its_name() {
        let api = test_api().await;
        let cookie = open_session(&api).await;
        let upload = || {
            as_person(Request::post("/api/v1/images"), &cookie)
                .header(header::CONTENT_TYPE, "image/png")
                .body(Body::from(PNG))
                .unwrap()
        };
        let (status, _, json) = send(&api.router, upload()).await;
        assert_eq!(status, StatusCode::CREATED);
        let url = json["url"].as_str().unwrap().to_owned();
        assert_eq!(
            url,
            format!("/api/v1/images/{}", json["name"].as_str().unwrap())
        );
        let (status, _, again) = send(&api.router, upload()).await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(again["url"], url.as_str());

        let read = as_person(Request::get(&url), &without_key(&cookie))
            .body(Body::empty())
            .unwrap();
        let response = api.router.clone().oneshot(read).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers().clone();
        assert_eq!(headers[header::CONTENT_TYPE], "image/png");
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert!(
            headers[header::CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap()
                .starts_with("sandbox; default-src 'none'")
        );
        assert!(
            headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("immutable")
        );
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(body.as_ref(), PNG);
    }

    #[tokio::test]
    async fn svg_html_and_oversized_uploads_are_refused() {
        let api = test_api().await;
        let post = |body: Vec<u8>| {
            bearer(Request::post("/api/v1/images"), &api.token)
                .body(Body::from(body))
                .unwrap()
        };
        for (body, code) in [
            (
                b"<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"/>".to_vec(),
                "image-invalid",
            ),
            (
                b"<!doctype html><script>alert(1)</script>".to_vec(),
                "image-invalid",
            ),
            (Vec::new(), "image-invalid"),
        ] {
            let (status, _, json) = send(&api.router, post(body)).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(json["code"], code);
        }
        let mut big = PNG.to_vec();
        big.resize(nullradix_domain::IMAGE_MAX_BYTES + 1, 0);
        let (status, _, json) = send(&api.router, post(big)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(json["code"], "image-too-large");
    }

    #[tokio::test]
    async fn names_outside_the_pattern_never_reach_the_store() {
        let api = test_api().await;
        for (path, status) in [
            (
                "/api/v1/images/..%2Fdaemon.json",
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            ("/api/v1/images/abc.svg", StatusCode::UNPROCESSABLE_ENTITY),
            (
                &*format!("/api/v1/images/{}.png", "0".repeat(64)),
                StatusCode::NOT_FOUND,
            ),
        ] {
            let request = bearer(Request::get(path), &api.token)
                .body(Body::empty())
                .unwrap();
            assert_eq!(send(&api.router, request).await.0, status, "{path}");
        }
    }
}
