//! Account, security and privacy pages.

use super::errors::contract_gap;
use super::{AccessLevel, RouteEntry};

pub(crate) const ROUTES: &[RouteEntry] = &[
    RouteEntry {
        path: "/account/settings",
        title: "Account Settings",
        access: AccessLevel::Authenticated,
        nav_section: Some("account"),
        nav_order: 130,
    },
    RouteEntry {
        path: "/account/security",
        title: "Security Dashboard",
        access: AccessLevel::Authenticated,
        nav_section: Some("account"),
        nav_order: 140,
    },
    RouteEntry {
        path: "/account/2fa",
        title: "2FA Setup",
        access: AccessLevel::Authenticated,
        nav_section: Some("account"),
        nav_order: 150,
    },
    RouteEntry {
        path: "/account/email",
        title: "Email Verification",
        access: AccessLevel::Authenticated,
        nav_section: Some("account"),
        nav_order: 160,
    },
    RouteEntry {
        path: "/account/password",
        title: "Password Recovery",
        access: AccessLevel::Authenticated,
        nav_section: Some("account"),
        nav_order: 170,
    },
    RouteEntry {
        path: "/account/privacy",
        title: "Privacy and Data Management",
        access: AccessLevel::Authenticated,
        nav_section: Some("account"),
        nav_order: 180,
    },
    RouteEntry {
        path: "/account/transfer",
        title: "Account Transfer",
        access: AccessLevel::Authenticated,
        nav_section: Some("account"),
        nav_order: 190,
    },
];

pub(crate) fn body_for(title: &str) -> Option<String> {
    let body = match title {
        "Account Settings" => r#"<div id="account-form" data-view="account"><div class="loading-state"><span class="spinner" aria-hidden="true"></span>Loading account profile…</div></div>"#.to_string(),
        "Security Dashboard" => contract_gap("Session security", "Session listing and revocation endpoints are not yet present in the game gateway.", "/account/settings", "Review account profile"),
        "2FA Setup" => contract_gap("Two-factor authentication", "A 2FA enrollment and recovery-code contract is required before this control can safely be activated.", "/account/security", "Return to security"),
        "Email Verification" => contract_gap("Email verification", "The current account API exposes profile data but does not expose verification delivery or confirmation endpoints.", "/account/settings", "Return to account"),
        "Password Recovery" => contract_gap("Password change", "The gateway does not yet publish an authenticated password-change contract.", "/account/security", "Return to security"),
        "Privacy and Data Management" => r#"<div id="privacy-center" data-view="privacy"><div class="loading-state"><span class="spinner" aria-hidden="true"></span>Loading privacy and communication controls…</div></div>"#.to_string(),
        "Account Transfer" => contract_gap("Account transfer", "Universe transfer eligibility and confirmation endpoints are not yet available.", "/account/settings", "Return to account"),
        _ => return None,
    };
    Some(body)
}

#[cfg(test)]
mod tests {
    use crate::client::CLIENT_JS;
    use crate::pages::page_body_for;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    #[tokio::test]
    async fn account_settings_page() {
        let app = test_router();
        let token = user_token();
        let resp = app
            .oneshot(
                Request::get("/account/settings")
                    .header("Authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("account-form"));
    }

    #[test]
    fn privacy_view_is_progressive_accessible_and_contract_complete() {
        let body = page_body_for("Privacy and Data Management");
        assert!(body.contains("data-view=\"privacy\""));
        assert!(!body.contains("contract-gap"));

        for endpoint in [
            "/api/privacy/requests?limit=50",
            "/api/privacy/requests/${encodeURIComponent(button.dataset.requestDetail)}",
            "/api/privacy/requests/${encodeURIComponent(cancelForm.dataset.requestId)}/cancel",
            "/api/privacy/requests/${encodeURIComponent(requestId)}/delivery",
            "/api/privacy/requests/${encodeURIComponent(requestId)}/download",
            "/api/privacy/consents",
            "/api/privacy/consents/${encodeURIComponent(control.dataset.privacyConsent)}",
            "/api/privacy/communications",
            "/api/privacy/communications/${encodeURIComponent(control.dataset.channel)}/${encodeURIComponent(control.dataset.category)}",
        ] {
            assert!(CLIENT_JS.contains(endpoint), "missing privacy UI contract {endpoint}");
        }
        for contract in [
            "RESTRICT MY ACCOUNT",
            "ERASE MY ACCOUNT",
            "APPLY MY CORRECTIONS",
            "CANCEL REQUEST",
            "expectedVersion",
            "idempotencyKey",
            "aria-live=\"polite\"",
            "role=\"switch\"",
            "x-privacy-delivery-token",
            "Download JSON export",
            "Remove my phone number",
            "changes",
            "Required for account operation",
            "disabled aria-disabled=\"true\"",
            "privacy_version_conflict",
            "Inherited account-wide",
            "specific?.version || 0",
            "privacy_request_active",
        ] {
            assert!(
                CLIENT_JS.contains(contract),
                "missing privacy interaction contract {contract}"
            );
        }
        assert_eq!(CLIENT_JS.matches("PRIVACY_CHANNELS =").count(), 1);
        assert!(CLIENT_JS.contains("['email', 'in_app', 'push', 'sms']"));
        assert!(CLIENT_JS.contains(
            "['marketing', 'product_updates', 'gameplay_digest', 'security', 'transactional']"
        ));
    }

    /// The gateway refuses an erasure without the password, and refuses the
    /// password on every other request.
    #[test]
    fn only_the_erasure_form_asks_for_the_password_and_sends_it() {
        let form = |kind: &str| {
            let start = CLIENT_JS
                .find(&format!("data-privacy-request=\"{kind}\""))
                .unwrap_or_else(|| panic!("no {kind} form"));
            let form = &CLIENT_JS[start..];
            &form[..form.find("</form>").unwrap()]
        };
        let field = "<input name=\"password\" type=\"password\" autocomplete=\"current-password\"";
        assert!(form("erasure").contains(field));
        for kind in ["export", "correction", "restriction"] {
            assert!(!form(kind).contains("name=\"password\""), "{kind}");
        }
        assert!(CLIENT_JS.contains(
            "...(requestType === 'erasure' ? { password: form.elements.password.value } : {})"
        ));
    }

    #[test]
    fn account_view_is_progressive() {
        let body = page_body_for("Account Settings");
        assert!(body.contains("data-view=\"account\""));
        assert!(!body.contains("Content for"));
    }
}
