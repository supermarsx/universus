//! Who is behind a request, as the admin API sees it right now, and the cookie
//! that carries the session.

use axum::http::header::COOKIE;
use axum::http::{HeaderMap, HeaderValue};
use platform_auth::{cookie_value, validate_token, Permission, FORWARDED_FOR_HEADER, STAFF_COOKIE};
use platform_observability::http::{request_id, REQUEST_ID_HEADER};
use serde::Deserialize;

use crate::site::{Inner, Visit};

const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

pub(crate) enum Visitor {
    SignedOut,
    /// Signed in, but one step is missing before the admin session is open.
    Between {
        step: Step,
        username: String,
    },
    Refused(Refusal),
    /// The admin API gave no answer.
    Unknown,
    Staff(Staff),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    EnrolSecondFactor,
    ApproveSecondFactor,
    /// Password and code again: never given in this session, or too long ago.
    Confirm,
    /// The same after the time of the admin session ran out.
    Locked,
    Resume,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    NotStaff,
    Address,
}

/// A person with an open admin session.
#[derive(Debug, Clone)]
pub(crate) struct Staff {
    pub(crate) username: String,
    pub(crate) roles: Vec<String>,
    pub(crate) permissions: Vec<String>,
    pub(crate) times: Times,
}

/// When the admin session ends: so long after its last use, and at the latest
/// then. The script warns before that (A11-012).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Times {
    pub(crate) idle_seconds: i64,
    pub(crate) ends_in_seconds: i64,
}

impl Staff {
    pub(crate) fn holds(&self, permission: Permission) -> bool {
        permission.granted_by(&self.permissions)
    }
}

/// The token of the admin site. Nothing else counts: not the cookie of the
/// player site, nor an `Authorization` header.
pub(crate) fn token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find_map(|cookies| cookie_value(cookies, STAFF_COOKIE))
}

/// The cookie for a new session. Browsers send it to the secret address only,
/// never along with a request from another site, and forget it when they close.
pub(crate) fn cookie(base: &str, token: &str, https: bool) -> Option<HeaderValue> {
    let secure = if https { "; Secure" } else { "" };
    let mut value = HeaderValue::from_str(&format!(
        "{STAFF_COOKIE}={token}; Path={base}; HttpOnly; SameSite=Strict{secure}"
    ))
    .ok()?;
    value.set_sensitive(true);
    Some(value)
}

pub(crate) fn expired_cookie(base: &str, https: bool) -> Option<HeaderValue> {
    let secure = if https { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{STAFF_COOKIE}=; Path={base}; HttpOnly; SameSite=Strict; Max-Age=0{secure}"
    ))
    .ok()
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    error: String,
    data: Option<State>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    next_step: Option<String>,
    #[serde(default)]
    may_resume: bool,
    roles: Vec<String>,
    permissions: Vec<String>,
    /// Missing until the session is open.
    #[serde(default)]
    idle_seconds: Option<i64>,
    #[serde(default)]
    ends_in_seconds: Option<i64>,
}

pub(crate) async fn visitor(site: &Inner, visit: &Visit) -> Visitor {
    let Some(token) = token(&visit.headers) else {
        return Visitor::SignedOut;
    };
    let Ok(claims) = validate_token(&site.config.auth, token) else {
        return Visitor::SignedOut;
    };
    let mut request = site
        .client
        .get(format!("{}/api/admin/session", site.config.admin_api_url))
        .timeout(TIMEOUT)
        .bearer_auth(token);
    if let Some(id) = request_id() {
        request = request.header(REQUEST_ID_HEADER, id);
    }
    if let Some(address) = &visit.client_address {
        request = request.header(FORWARDED_FOR_HEADER, address);
    }
    let answer = async {
        let response = request.send().await?;
        let status = response.status().as_u16();
        Ok::<_, reqwest::Error>((status, response.json::<Answer>().await?))
    };
    match answer.await {
        Ok((status, answer)) => read(status, answer, claims.username),
        Err(error) => {
            tracing::error!(error = %error.without_url(), "the admin API did not answer");
            Visitor::Unknown
        }
    }
}

fn read(status: u16, answer: Answer, username: String) -> Visitor {
    let state = match (status, answer.data) {
        (200, Some(state)) => state,
        (401, _) => return Visitor::SignedOut,
        (403, _) if answer.error == "address_not_allowed" => {
            return Visitor::Refused(Refusal::Address)
        }
        (403, _) => return Visitor::Refused(Refusal::NotStaff),
        (status, _) => {
            tracing::error!(status, "the admin API did not tell the state of a session");
            return Visitor::Unknown;
        }
    };
    let step = match state.next_step.as_deref() {
        None => {
            return Visitor::Staff(Staff {
                username,
                roles: state.roles,
                permissions: state.permissions,
                times: Times {
                    idle_seconds: state.idle_seconds.unwrap_or_default(),
                    ends_in_seconds: state.ends_in_seconds.unwrap_or_default(),
                },
            })
        }
        Some("second_factor_enrolment_required") => Step::EnrolSecondFactor,
        Some("activation_code_required") => Step::ApproveSecondFactor,
        Some("admin_session_expired" | "admin_session_required") if state.may_resume => {
            Step::Resume
        }
        Some("admin_session_expired") => Step::Locked,
        // Also for a step that this version does not know: it opens nothing.
        Some(_) => Step::Confirm,
    };
    Visitor::Between { step, username }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visitor(status: u16, body: serde_json::Value) -> Visitor {
        read(status, serde_json::from_value(body).unwrap(), "Ada".into())
    }

    fn state(step: serde_json::Value) -> serde_json::Value {
        serde_json::json!({"status": "ok", "data": {
            "open": step.is_null(), "nextStep": step, "stepUpNeeded": false,
            "roles": ["support"], "permissions": ["user:read"],
            "idleSeconds": 900, "endsInSeconds": 28_000
        }})
    }

    #[test]
    fn only_an_open_admin_session_is_staff() {
        let Visitor::Staff(staff) = visitor(200, state(serde_json::Value::Null)) else {
            panic!("not staff");
        };
        assert!(staff.holds(Permission::UserRead) && !staff.holds(Permission::UserBan));
        assert_eq!(
            (staff.times.idle_seconds, staff.times.ends_in_seconds),
            (900, 28_000)
        );
        for (step, expected) in [
            ("second_factor_enrolment_required", Step::EnrolSecondFactor),
            ("activation_code_required", Step::ApproveSecondFactor),
            ("second_factor_required", Step::Confirm),
            ("admin_session_required", Step::Confirm),
            ("admin_session_expired", Step::Locked),
            ("something_new", Step::Confirm),
        ] {
            assert!(
                matches!(visitor(200, state(step.into())), Visitor::Between { step, .. } if step == expected),
                "{step}"
            );
        }
    }

    #[test]
    fn refusals_and_outages_open_nothing() {
        let error = |code: &str| serde_json::json!({"status": "error", "error": code});
        assert!(matches!(
            visitor(403, error("permission_denied")),
            Visitor::Refused(Refusal::NotStaff)
        ));
        assert!(matches!(
            visitor(403, error("address_not_allowed")),
            Visitor::Refused(Refusal::Address)
        ));
        assert!(matches!(
            visitor(401, error("Unauthorized")),
            Visitor::SignedOut
        ));
        for status in [500, 503] {
            assert!(matches!(visitor(status, error("x")), Visitor::Unknown));
        }
        assert!(matches!(visitor(200, error("x")), Visitor::Unknown));
    }

    #[test]
    fn the_player_cookie_and_the_authorization_header_do_not_count() {
        let mut headers = HeaderMap::new();
        headers.insert(COOKIE, "universus_token=player".parse().unwrap());
        headers.insert("authorization", "Bearer player".parse().unwrap());
        assert_eq!(token(&headers), None);
        headers.append(COOKIE, "a=b; universus_staff=staff".parse().unwrap());
        assert_eq!(token(&headers), Some("staff"));
    }

    #[test]
    fn the_cookie_is_bound_to_the_address() {
        let text = |value: Option<HeaderValue>| value.unwrap().to_str().unwrap().to_string();
        assert_eq!(
            text(cookie("/slug", "t", true)),
            "universus_staff=t; Path=/slug; HttpOnly; SameSite=Strict; Secure"
        );
        assert!(!text(cookie("/slug", "t", false)).contains("Secure"));
        assert!(text(expired_cookie("/slug", true)).contains("Max-Age=0"));
    }
}
