//! Contract tests over the console's answers (tests/fixtures, invented
//! values in the observed shapes), read through the functions the commands
//! use, so a renamed field fails here rather than emptying a column.

use gconsole::api::{self, Client, GraphqlResult};
use serde_json::{json, Value};

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

fn data(name: &str) -> Value {
    match api::graphql_result(&fixture(name)) {
        GraphqlResult::Data(d) => d,
        other => panic!("{name}: {other:?}"),
    }
}

fn brand() -> Value {
    data("get_brand_info.json")["getBrandInfo"].clone()
}

#[test]
fn brand_info_configured_or_not() {
    assert!(api::configured(&brand()));
    let unconfigured = data("get_brand_info_unconfigured.json")["getBrandInfo"].clone();
    assert!(!api::configured(&unconfigured));
}

#[test]
fn audience() {
    let a = api::audience_of(&brand(), Some(2));
    assert_eq!(a.user_type, "external");
    assert!(!a.published);
    assert_eq!(a.status(), "testing");
    let mut published = brand();
    published["brandPolicy"]["publishState"] = json!("PRODUCTION");
    let a = api::audience_of(&published, None);
    assert!(a.published);
    assert_eq!(a.to_json("demo-project")["test_users"], Value::Null);
}

#[test]
fn test_users_sorted_case_insensitively() {
    assert_eq!(
        api::test_users_of(&data("get_trusted_user_list.json")),
        ["Tester.One@example.com", "tester.two@example.com"]
    );
    // The write answers with the list it stored, in the same field.
    let set = data("set_trusted_user_list.json");
    assert_eq!(
        set.pointer("/setTrustedUserList/trustedUserList/userAccount")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(2)
    );
}

#[test]
fn test_users_in_production_is_an_error() {
    match api::graphql_result(&fixture("get_trusted_user_list_in_production.json")) {
        GraphqlResult::Error { code, message } => {
            assert_eq!(code, 3);
            assert!(message.contains("invalid argument"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn principals_that_are_not_accounts() {
    let emails = [
        "TESTER.ONE@example.com".to_string(),
        "nobody@example.net".to_string(),
        "missing@example.org".to_string(),
    ];
    assert_eq!(
        api::unknown_principals(&data("principal_types.json"), &emails),
        ["nobody@example.net", "missing@example.org"]
    );
}

#[test]
fn scopes() {
    let codes = api::scope_codes(&brand());
    assert_eq!(codes, [202, 9315]);
    let mut with_unknown = codes.clone();
    with_unknown.push(1);
    let scopes = api::scopes_of(&data("get_scopes_info.json"), &with_unknown);
    assert_eq!(scopes[0].scope, "https://www.googleapis.com/auth/userinfo.email");
    assert_eq!(scopes[0].sensitivity.as_deref(), Some("non_sensitive"));
    assert_eq!(scopes[1].scope, "openid");
    assert_eq!(scopes[2].scope, "code:1");
    assert_eq!(scopes[2].sensitivity, None);
}

#[test]
fn branding() {
    let b = api::branding_of(&brand());
    assert_eq!(b.app_name.as_deref(), Some("Demo App"));
    assert_eq!(b.support_email.as_deref(), Some("support@example.com"));
    assert_eq!(b.home_page.as_deref(), Some("https://demo.example.org"));
    assert_eq!(b.privacy_policy.as_deref(), Some("https://demo.example.org/privacy"));
    assert_eq!(b.terms_of_service, None);
    assert_eq!(b.authorized_domains, ["example.org"]);
    assert_eq!(b.developer_contacts, ["owner@example.com"]);
}

#[test]
fn operations() {
    let started = data("update_brand_info.json");
    assert!(api::operation_ok(&started["updateBrandInfo"], "publishing").is_ok());
    let refused = data("get_operation_refused.json");
    let err = api::operation_ok(&refused["getOperation"], "publishing").unwrap_err();
    assert_eq!(err.message(), "publishing: Google refused it (invalid argument)");
}

#[test]
fn unknown_signature() {
    assert_eq!(
        api::graphql_result(&fixture("signature_not_found.json")),
        GraphqlResult::SignatureUnknown
    );
}

#[test]
fn clients_and_their_update() {
    let list = fixture("clients_list.json");
    let clients: Vec<Client> = list["clients"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Client::from_json)
        .collect();
    assert_eq!(clients.len(), 2);
    let web = &clients[0];
    assert_eq!(web.kind.as_deref(), Some("WEB"));
    assert_eq!(web.origins, ["https://demo.example.org"]);
    assert_eq!(web.redirect_uris, ["https://demo.example.org/callback"]);
    // A desktop client has neither list; both read as empty.
    assert!(clients[1].origins.is_empty() && clients[1].redirect_uris.is_empty());

    // The output carries only named fields.
    let out = web.to_json();
    let keys: Vec<&String> = out.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        ["client_id", "name", "type", "created", "origins", "redirect_uris"]
    );

    let mut changed = web.clone();
    changed.origins.push("https://www.demo.example.org".into());
    assert_eq!(
        api::client_mask(&changed),
        json!({
            "redirectUriMask": {"operation": "REPLACE", "redirectUris": ["https://demo.example.org/callback"]},
            "postMessageOriginMask": {"operation": "REPLACE", "postMessageOrigins": ["https://demo.example.org", "https://www.demo.example.org"]},
        })
    );
    let answer = Client::from_json(&fixture("client_mask_answer.json")).unwrap();
    assert_eq!(answer.origins, changed.origins);
}

#[test]
fn graphql_request_body() {
    assert_eq!(
        api::graphql_body("GetTrustedUserList", "2/invented", &json!({"projectNumber": "123456"})),
        json!({
            "querySignature": "2/invented",
            "operationName": "GetTrustedUserList",
            "variables": {"projectNumber": "123456"},
        })
    );
}

#[test]
fn branding_update_request() {
    // Every field: the request the console's Branding page sends on Save.
    let update = api::BrandingUpdate {
        app_name: Some("Demo App II".into()),
        support_email: Some("help@example.com".into()),
        home_page: Some("https://app.example.com/".into()),
        privacy_policy: Some("https://app.example.com/privacy.html".into()),
        terms_of_service: Some(String::new()),
        authorized_domains: Some(vec!["example.org".into(), "example.com".into()]),
    };
    let body = api::branding_request("123456", &brand(), &update);
    assert_eq!(body, fixture("update_brand_info_branding_request.json"));

    // One link: no policy request, and only that mask.
    let one = api::BrandingUpdate {
        home_page: Some("https://app.example.com/".into()),
        ..Default::default()
    };
    assert_eq!(
        api::branding_request("123456", &brand(), &one),
        json!({"request": {
            "projectNumber": "123456",
            "updateBrandRequest": {
                "homepageUrlMask": {"operation": "SET", "homepageUrl": "https://app.example.com/"},
                "brandId": "123456",
            },
        }})
    );

    // Domains alone, while a verification case is pending.
    let mut pending = brand();
    pending["brandPolicy"]["caseState"] = json!("PENDING");
    let domains = api::BrandingUpdate {
        authorized_domains: Some(vec!["example.org".into()]),
        ..Default::default()
    };
    let body = api::branding_request("123456", &pending, &domains);
    assert_eq!(body["request"]["isPendingVerification"], json!(true));
    assert_eq!(body["request"].get("updateBrandRequest"), None);
    assert_eq!(
        body["request"]["updateBrandPolicyRequest"]["domains"],
        json!({"values": ["example.org"], "operationType": "SET"})
    );
}

#[test]
fn branding_update_against_the_current_branding() {
    let current = api::branding_of(&brand());
    let asked = api::BrandingUpdate {
        home_page: Some("https://demo.example.org".into()),
        terms_of_service: Some(String::new()),
        privacy_policy: Some("https://demo.example.org/privacy.html".into()),
        ..Default::default()
    };
    let send = asked.against(&current);
    assert_eq!(send.home_page, None, "already the home page");
    assert_eq!(send.terms_of_service, None, "already no terms");
    assert_eq!(
        send.privacy_policy.as_deref(),
        Some("https://demo.example.org/privacy.html")
    );
    let after = asked.applied_to(&current);
    assert_eq!(after.terms_of_service, None);
    assert_eq!(
        after.privacy_policy.as_deref(),
        Some("https://demo.example.org/privacy.html")
    );
}
