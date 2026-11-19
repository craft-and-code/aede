use super::*;

#[test]
fn temporary_capacity_has_a_machine_code_before_the_response_body() {
    for code in [
        "authentication_busy",
        "inspection_busy",
        "personal_busy",
        "playback_busy",
    ] {
        for status in [
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::SERVICE_UNAVAILABLE,
        ] {
            let response = error(status, code, "fixture").into_response();
            assert_eq!(response.headers()["aede-error-code"], code);
        }
    }
    for (status, code) in [
        (StatusCode::SERVICE_UNAVAILABLE, "accounts_unavailable"),
        (StatusCode::FORBIDDEN, "playback_busy"),
        (StatusCode::TOO_MANY_REQUESTS, "login_limited"),
    ] {
        let response = error(status, code, "fixture").into_response();
        assert!(!response.headers().contains_key("aede-error-code"));
    }
}
