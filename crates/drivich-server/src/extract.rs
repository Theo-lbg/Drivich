// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Theo-lbg

use crate::error::ApiError;
use crate::state::AppState;
use axum::extract::{FromRequestParts, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, request::Parts};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::CookieJar;
use drivich_core::CoreError;
use drivich_core::auth;
use drivich_core::models::User;

pub const COOKIE: &str = "drivich_session";

/// The authenticated user, resolved from the session cookie.
pub struct AuthUser(pub User);

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar
            .get(COOKIE)
            .map(|c| c.value().to_string())
            .ok_or(CoreError::Unauthorized)?;
        let user = auth::user_for_token(&state.pool, &token).await?;
        Ok(AuthUser(user))
    }
}

/// An authenticated administrator.
pub struct AdminUser(pub User);

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let AuthUser(u) = AuthUser::from_request_parts(parts, state).await?;
        if !u.is_admin {
            return Err(CoreError::Forbidden.into());
        }
        Ok(AdminUser(u))
    }
}

/// Best-effort client address (only trusts proxy headers when configured).
pub fn client_ip(headers: &HeaderMap, trust_proxy: bool) -> String {
    if trust_proxy {
        if let Some(v) = headers.get("x-real-ip").and_then(|v| v.to_str().ok()) {
            return v.trim().to_string();
        }
        if let Some(v) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            if let Some(first) = v.split(',').next() {
                return first.trim().to_string();
            }
        }
    }
    "direct".to_string()
}

/// CSRF defence for cookie authentication, in two layers:
/// - every state-changing request must carry a custom header, which browsers
///   cannot add cross-site without a CORS preflight (never granted here);
/// - a state-changing request a browser marks as coming from another origin is
///   refused even with that header (`Sec-Fetch-Site`, or `Origin` against `Host`
///   for browsers that do not send it). Scripts send neither and are unaffected.
pub async fn require_csrf_header(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let safe = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    // The Document Server calls back without cookies; it authenticates with a signed token.
    // Paths are relative to /api/v1 here (nested router).
    let callback = req.uri().path().starts_with("/office/callback/");
    if !safe && !callback {
        if !req.headers().contains_key("x-drivich-csrf") {
            return csrf_refusal("Missing X-Drivich-CSRF header");
        }
        if is_cross_origin(req.headers(), st.cfg.trust_proxy) {
            return csrf_refusal("Cross-origin request refused");
        }
    }
    next.run(req).await
}

fn csrf_refusal(message: &str) -> Response {
    let body = serde_json::json!({ "error": { "code": "csrf", "message": message } });
    (StatusCode::FORBIDDEN, axum::Json(body)).into_response()
}

/// Whether the browser says this request comes from another origin.
pub fn is_cross_origin(headers: &HeaderMap, trust_proxy: bool) -> bool {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    if let Some(site) = header("sec-fetch-site") {
        // `none` = typed by the user (address bar, bookmark): not a forged request.
        return !matches!(site, "same-origin" | "none");
    }
    let Some(origin) = header("origin") else {
        return false;
    };
    // Sandboxed frames and some redirects send `Origin: null`.
    let Some(origin_host) = origin.split_once("://").map(|(_, rest)| host_name(rest)) else {
        return true;
    };
    let forwarded = trust_proxy
        .then(|| header("x-forwarded-host"))
        .flatten()
        .and_then(|v| v.split(',').next());
    let Some(host) = forwarded.or_else(|| header("host")) else {
        return true;
    };
    // Ports are ignored: proxies often drop them from `Host`, and cookies are not
    // isolated by port anyway.
    !origin_host.eq_ignore_ascii_case(host_name(host.trim()))
}

/// `example.org:8443` → `example.org`, `[::1]:2283` → `[::1]`.
fn host_name(authority: &str) -> &str {
    let authority = authority.split('/').next().unwrap_or(authority);
    if authority.starts_with('[') {
        return authority
            .split_once(']')
            .map_or(authority, |(h, _)| &authority[..=h.len()]);
    }
    authority.split(':').next().unwrap_or(authority)
}

/// Baseline security headers on every response (handlers may override).
pub async fn security_headers(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    for (k, v) in [
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "same-origin"),
        ("x-frame-options", "SAMEORIGIN"),
        ("cross-origin-resource-policy", "same-origin"),
    ] {
        if !h.contains_key(k) {
            h.insert(k, axum::http::HeaderValue::from_static(v));
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::{host_name, is_cross_origin};
    use axum::http::HeaderMap;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, v.parse().unwrap());
        }
        h
    }

    #[test]
    fn fetch_metadata_decides_when_present() {
        assert!(!is_cross_origin(
            &headers(&[("sec-fetch-site", "same-origin")]),
            false
        ));
        assert!(!is_cross_origin(
            &headers(&[("sec-fetch-site", "none")]),
            false
        ));
        assert!(is_cross_origin(
            &headers(&[("sec-fetch-site", "cross-site")]),
            false
        ));
        assert!(is_cross_origin(
            &headers(&[("sec-fetch-site", "same-site")]),
            false
        ));
        // Fetch metadata wins over a matching Origin.
        let h = headers(&[
            ("sec-fetch-site", "cross-site"),
            ("origin", "http://drive.example"),
            ("host", "drive.example"),
        ]);
        assert!(is_cross_origin(&h, false));
    }

    #[test]
    fn origin_is_compared_with_host_otherwise() {
        assert!(
            !is_cross_origin(&headers(&[]), false),
            "scripts send neither header"
        );
        let same = headers(&[
            ("origin", "https://Drive.example:8443"),
            ("host", "drive.example"),
        ]);
        assert!(!is_cross_origin(&same, false));
        let other = headers(&[
            ("origin", "https://evil.example"),
            ("host", "drive.example"),
        ]);
        assert!(is_cross_origin(&other, false));
        assert!(is_cross_origin(
            &headers(&[("origin", "null"), ("host", "drive.example")]),
            false
        ));
        assert!(is_cross_origin(
            &headers(&[("origin", "https://drive.example")]),
            false
        ));
    }

    #[test]
    fn forwarded_host_only_counts_behind_a_trusted_proxy() {
        let h = headers(&[
            ("origin", "https://drive.example"),
            ("host", "server:2283"),
            ("x-forwarded-host", "drive.example"),
        ]);
        assert!(!is_cross_origin(&h, true));
        assert!(is_cross_origin(&h, false));
    }

    #[test]
    fn host_names_drop_the_port() {
        assert_eq!(host_name("example.org:8443"), "example.org");
        assert_eq!(host_name("example.org"), "example.org");
        assert_eq!(host_name("[::1]:2283"), "[::1]");
        assert_eq!(host_name("[::1]"), "[::1]");
        assert_eq!(host_name("example.org/path"), "example.org");
    }
}
