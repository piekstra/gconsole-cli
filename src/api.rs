//! The console's internal requests for Google Auth Platform, as the
//! console's own pages make them (docs/api.md records each one and how it
//! was observed), and the records the CLI reads out of their answers.

use pk_cli_core::CliError;
use serde_json::{json, Value};

use crate::console::{Answer, Console};

/// The reason an error carries when test users are asked of an app in
/// production.
pub const IN_PRODUCTION: pk_cli_core::Reason = pk_cli_core::Reason::Provider("in_production");

/// Google's cap on test users while an app is in Testing.
pub const TEST_USER_CAP: usize = 100;

/// The console's OAuth configuration API.
pub const CLIENT_AUTH_CONFIG: &str = "https://clientauthconfig.clients6.google.com";

/// An OAuth client as the CLI shows it. Built only from named fields, so
/// nothing else of the answer (a secret included) can reach the output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    pub client_id: String,
    pub display_name: Option<String>,
    /// `WEB`, `NATIVE_DESKTOP`, `NATIVE_ANDROID`, …, as the console names it.
    pub kind: Option<String>,
    pub creation_time: Option<String>,
    pub origins: Vec<String>,
    pub redirect_uris: Vec<String>,
}

impl Client {
    pub fn from_json(v: &Value) -> Option<Client> {
        Some(Client {
            client_id: v.get("clientId")?.as_str()?.to_string(),
            display_name: str_of(v, "displayName"),
            kind: str_of(v, "type"),
            creation_time: str_of(v, "creationTime"),
            origins: strings(v.get("postMessageOrigins")),
            redirect_uris: strings(v.get("redirectUris")),
        })
    }

    pub fn to_json(&self) -> Value {
        let mut o = json!({ "client_id": self.client_id });
        if let Some(n) = &self.display_name {
            o["name"] = json!(n);
        }
        if let Some(k) = &self.kind {
            o["type"] = json!(k);
        }
        if let Some(t) = &self.creation_time {
            o["created"] = json!(t);
        }
        o["origins"] = json!(self.origins);
        o["redirect_uris"] = json!(self.redirect_uris);
        o
    }
}

/// Who may sign in, and how many test users there are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Audience {
    /// `external` or `internal` (only an organization's accounts).
    pub user_type: String,
    /// In production rather than Testing.
    pub published: bool,
    /// How many test users there are; `None` in production, where Google
    /// keeps no test-user list.
    pub test_users: Option<usize>,
}

impl Audience {
    pub fn status(&self) -> &'static str {
        if self.published {
            "in_production"
        } else {
            "testing"
        }
    }

    pub fn to_json(&self, project: &str) -> Value {
        json!({
            "project": project,
            "user_type": self.user_type,
            "publishing_status": self.status(),
            "test_users": self.test_users,
            "test_user_cap": TEST_USER_CAP,
        })
    }
}

/// A declared OAuth scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub scope: String,
    /// `non_sensitive`, `sensitive` or `restricted`, when the console says.
    pub sensitivity: Option<String>,
    /// What the consent screen tells the user it allows.
    pub description: Option<String>,
}

impl Scope {
    pub fn to_json(&self) -> Value {
        let mut o = json!({ "scope": self.scope });
        if let Some(s) = &self.sensitivity {
            o["sensitivity"] = json!(s);
        }
        if let Some(d) = &self.description {
            o["description"] = json!(d);
        }
        o
    }
}

/// The consent screen's branding.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Branding {
    pub app_name: Option<String>,
    pub support_email: Option<String>,
    pub home_page: Option<String>,
    pub privacy_policy: Option<String>,
    pub terms_of_service: Option<String>,
    pub authorized_domains: Vec<String>,
    /// The developer contact addresses Google writes to about the project.
    pub developer_contacts: Vec<String>,
}

impl Branding {
    pub fn to_json(&self, project: &str) -> Value {
        let mut o = json!({ "project": project });
        for (k, v) in [
            ("app_name", &self.app_name),
            ("support_email", &self.support_email),
            ("home_page", &self.home_page),
            ("privacy_policy", &self.privacy_policy),
            ("terms_of_service", &self.terms_of_service),
        ] {
            if let Some(v) = v {
                o[k] = json!(v);
            }
        }
        o["authorized_domains"] = json!(self.authorized_domains);
        o["developer_contacts"] = json!(self.developer_contacts);
        o
    }
}

fn str_of(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

/// An answer's body when its status is 2xx; otherwise the error the status
/// and Google's message call for.
fn ok(what: &str, a: Answer) -> Result<Value, CliError> {
    if (200..300).contains(&a.status) {
        return Ok(a.body);
    }
    let message = a
        .body
        .pointer("/error/message")
        .or_else(|| a.body.pointer("/0/error/message"))
        .and_then(Value::as_str)
        .unwrap_or("no message")
        .to_string();
    let text = format!("{what}: HTTP {} ({message})", a.status);
    Err(match a.status {
        401 => CliError::Auth(text),
        403 => CliError::Upstream(text).because(pk_cli_core::Reason::Forbidden),
        404 => CliError::NotFound(text),
        400 => CliError::Upstream(text).because(pk_cli_core::Reason::BadRequest),
        _ => CliError::Upstream(text),
    })
}

/// The project's number, which the OAuth configuration API keys on.
pub fn project_number(c: &mut Console, project: &str) -> Result<String, CliError> {
    if let Some(n) = c.numbers.get(project) {
        return Ok(n.clone());
    }
    let url = format!(
        "https://cloudresourcemanager.clients6.google.com/v1/projects/{}",
        crate::console::encode(project)
    );
    let answer = c.call("GET", &url, None)?;
    if answer.status == 403 || answer.status == 404 {
        // Google answers 403 for a project that does not exist, as for one
        // the account cannot see.
        return Err(CliError::NotFound(format!(
            "project {project} does not exist, or {} cannot see it",
            c.account
        ))
        .with_remedy("check the project id (not its name or number) and the signed-in account"));
    }
    let body = ok(&format!("reading project {project}"), answer)?;
    let n = body
        .get("projectNumber")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| CliError::Upstream(format!("project {project}: the answer has no projectNumber")))?;
    c.numbers.insert(project.to_string(), n.clone());
    Ok(n)
}

fn client_list(c: &mut Console, project: &str) -> Result<Value, CliError> {
    let number = project_number(c, project)?;
    let url = format!(
        "{CLIENT_AUTH_CONFIG}/v1/clients?projectNumber={number}&readMask=client_id,redirect_uris,post_message_origins,type,auth_type,creation_time,display_name&returnDisabledClients=false"
    );
    ok(
        &format!("listing {project}'s OAuth clients"),
        c.call("GET", &url, None)?,
    )
}

pub fn clients(c: &mut Console, project: &str) -> Result<Vec<Client>, CliError> {
    let body = client_list(c, project)?;
    Ok(body
        .get("clients")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Client::from_json).collect())
        .unwrap_or_default())
}

/// Creation needs evidence that no matching name was omitted from the list.
pub fn setup_clients(c: &mut Console, project: &str) -> Result<Vec<Client>, CliError> {
    complete_clients(&client_list(c, project)?)
}

fn complete_clients(body: &Value) -> Result<Vec<Client>, CliError> {
    let bad = || CliError::Upstream("cannot establish client uniqueness from an incomplete list".into());
    let object = body.as_object().ok_or_else(bad)?;
    if object.is_empty() {
        return Ok(Vec::new());
    }
    if object.get("nextPageToken").is_some_and(|v| v != "") {
        return Err(bad());
    }
    let rows = body["clients"].as_array().ok_or_else(bad)?;
    rows.iter()
        .map(|v| {
            for field in ["clientId", "displayName", "type"] {
                if v[field].as_str().is_none_or(|s| s.trim().is_empty()) {
                    return Err(bad());
                }
            }
            for field in ["redirectUris", "postMessageOrigins"] {
                if let Some(values) = v.get(field) {
                    if !values.as_array().is_some_and(|a| a.iter().all(Value::is_string)) {
                        return Err(bad());
                    }
                }
            }
            Client::from_json(v).ok_or_else(bad)
        })
        .collect()
}

#[test]
fn creation_requires_a_complete_client_list() {
    for invalid in [
        json!(null),
        json!({"clients":null}),
        json!({"clients":{}}),
        json!({"clients":[{"displayName":"Demo","type":"WEB"}]}),
        json!({"clients":[],"nextPageToken":"more"}),
    ] {
        assert!(complete_clients(&invalid).is_err())
    }
    assert!(complete_clients(&json!({})).unwrap().is_empty());
    let fixture = serde_json::from_str(include_str!("../tests/fixtures/clients_list.json")).unwrap();
    assert_eq!(complete_clients(&fixture).unwrap().len(), 2);
}

pub fn update_client(c: &mut Console, project: &str, client: &Client) -> Result<(), CliError> {
    let url = format!(
        "{CLIENT_AUTH_CONFIG}/v1/clients/{}/mask",
        crate::console::encode(&client.client_id)
    );
    let body = client_mask(client);
    ok(
        &format!("updating OAuth client {} of {project}", client.client_id),
        c.call("PUT", &url, Some(&body))?,
    )?;
    Ok(())
}

/// The body of a client update: the origins and redirect URIs, each
/// replaced as a whole, as the console's client page sends them.
pub fn client_mask(client: &Client) -> Value {
    json!({
        "redirectUriMask": { "operation": "REPLACE", "redirectUris": client.redirect_uris },
        "postMessageOriginMask": { "operation": "REPLACE", "postMessageOrigins": client.origins },
    })
}

// --- The console's GraphQL operations -----------------------------------

/// The console's GraphQL services, by the endpoint each one answers on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Service {
    Oauth,
    Iam,
    Operations,
}

impl Service {
    fn url(self) -> &'static str {
        match self {
            Service::Oauth => "https://cloudconsole-pa.clients6.google.com/v3/entityServices/OauthEntityService/schemas/OAUTH_GRAPHQL:batchGraphql?prettyPrint=false",
            Service::Iam => "https://cloudconsole-pa.clients6.google.com/v3/entityServices/IamEntityService/schemas/IAM_GRAPHQL:batchGraphql?prettyPrint=false",
            Service::Operations => "https://cloudconsole-pa.clients6.google.com/v3/entityServices/OperationsEntityService/schemas/OPERATIONS_GRAPHQL:batchGraphql?prettyPrint=false",
        }
    }
}

/// Every operation the CLI makes, its service, and the query signature it
/// had when last observed (docs/api.md). A signature changes when Google
/// changes the query; [`graphql`] then reads the current one from the
/// console's scripts.
const OPERATIONS: &[(&str, Service, &str)] = &[
    (
        "GetBrandInfo",
        Service::Oauth,
        "2/xSoJGnOUwNDx+ZUIk0tSYLFHOQA0/IiIuV9yrXv4rW4=",
    ),
    (
        "UpdateBrandInfo",
        Service::Oauth,
        "2/MM6ZawoD+IzNDI6fjPdEd+Hfw0gna5CXbTn/GvCy/pQ=",
    ),
    (
        "GetTrustedUserList",
        Service::Oauth,
        "2/MOTEiszs0jB3+r4gNdOqOHc6zxU1rHoLGwOZgzGJWNo=",
    ),
    (
        "SetTrustedUserList",
        Service::Oauth,
        "2/7gA8JWHyqFx3hPWBgvLvbsZAwIBEI2HTpajRUpYPVZM=",
    ),
    (
        "GetScopesInfo",
        Service::Oauth,
        "2/MCHr7hSfp2UDBq/yeuxc87sjvAWcNRoZdyRMATYmWYs=",
    ),
    (
        "PrincipalTypes",
        Service::Iam,
        "2/YrZ+DdJ8bjYlXPKGK590UwagvopMz2+p/m6jRD1bTJM=",
    ),
    (
        "GetOperation",
        Service::Operations,
        "2/Ckt9dpgk/IIsXFYcEEDY7Uxc0OpjWlswYg9/L6Tunxs=",
    ),
];

/// The request body of one GraphQL operation.
pub fn graphql_body(operation: &str, signature: &str, variables: &Value) -> Value {
    json!({
        "querySignature": signature,
        "operationName": operation,
        "variables": variables,
    })
}

/// What one GraphQL answer said: its `data`, or its first error.
#[derive(Debug, Clone, PartialEq)]
pub enum GraphqlResult {
    Data(Value),
    SignatureUnknown,
    Error { code: i64, message: String },
}

/// Read a batchGraphql answer: `[{results: [{data, errors}]}]`.
pub fn graphql_result(body: &Value) -> GraphqlResult {
    let r = body.pointer("/0/results/0").unwrap_or(&Value::Null);
    if let Some(e) = r.get("errors").and_then(Value::as_array).and_then(|a| a.first()) {
        let status = e.pointer("/extensions/status");
        let unknown = status
            .and_then(|s| s.get("details"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|d| d.get("reason").and_then(Value::as_str) == Some("QUERY_SIGNATURE_NOT_FOUND"));
        if unknown {
            return GraphqlResult::SignatureUnknown;
        }
        return GraphqlResult::Error {
            code: status.and_then(|s| s.get("code")).and_then(Value::as_i64).unwrap_or(0),
            message: e
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("no message")
                .to_string(),
        };
    }
    match r.get("data") {
        Some(d) if !d.is_null() => GraphqlResult::Data(d.clone()),
        _ => GraphqlResult::Error {
            code: 0,
            message: "the answer has no data".into(),
        },
    }
}

/// Run `operation` with `variables` and return its `data`.
fn graphql(c: &mut Console, operation: &str, variables: Value, what: &str) -> Result<Value, CliError> {
    let &(_, service, builtin) = OPERATIONS
        .iter()
        .find(|(name, _, _)| *name == operation)
        .expect("every operation the CLI makes is listed");
    let mut looked_up = false;
    loop {
        let signature = c
            .signatures
            .get(operation)
            .cloned()
            .unwrap_or_else(|| builtin.to_string());
        let body = graphql_body(operation, &signature, &variables);
        let answer = ok(what, c.call("POST", service.url(), Some(&body))?)?;
        match graphql_result(&answer) {
            GraphqlResult::Data(d) => return Ok(d),
            GraphqlResult::SignatureUnknown if !looked_up => {
                looked_up = true;
                c.signatures(&[operation])?;
                if c.signatures.get(operation) == Some(&signature) || !c.signatures.contains_key(operation) {
                    return Err(changed(operation));
                }
            }
            GraphqlResult::SignatureUnknown => return Err(changed(operation)),
            GraphqlResult::Error { code, message } => {
                let text = format!("{what}: {message}");
                return Err(match code {
                    16 => CliError::Auth(text),
                    7 => CliError::Upstream(text).because(pk_cli_core::Reason::Forbidden),
                    5 => CliError::NotFound(text),
                    3 => CliError::Upstream(text).because(pk_cli_core::Reason::BadRequest),
                    _ => CliError::Upstream(text),
                });
            }
        }
    }
}

fn changed(operation: &str) -> CliError {
    CliError::Upstream(format!(
        "the console no longer accepts its {operation} request as gconsole knows it, and its scripts do not name the new one"
    ))
    .with_remedy("update gconsole (`gconsole self-update`), or report it if this is the newest version")
}

/// The project's consent screen as `GetBrandInfo` returns it. Not found
/// (exit 4) when the project has no Google Auth Platform configuration.
pub fn brand_info(c: &mut Console, project: &str) -> Result<Value, CliError> {
    let number = project_number(c, project)?;
    let data = graphql(
        c,
        "GetBrandInfo",
        json!({ "projectNumber": number }),
        &format!("reading {project}'s consent screen"),
    )?;
    let info = data.get("getBrandInfo").cloned().unwrap_or(Value::Null);
    if !configured(&info) {
        return Err(CliError::NotFound(format!(
            "{project} has no Google Auth Platform configuration (consent screen) yet"
        ))
        .with_remedy(format!(
            "set it up once in the console: {}",
            crate::console::console_url("/auth/overview", Some(project), &c.account)
        )));
    }
    Ok(info)
}

/// Whether `getBrandInfo` describes a configured consent screen. A project
/// that never ran the console's "Get started" answers with brand id `0`
/// and `isBrandConfigured: false`.
pub fn configured(info: &Value) -> bool {
    info.get("isBrandConfigured").and_then(Value::as_bool) == Some(true)
}

/// The audience as `GetBrandInfo` and `GetTrustedUserList` describe it.
pub fn audience_of(info: &Value, test_users: Option<usize>) -> Audience {
    let policy = info.get("brandPolicy").unwrap_or(&Value::Null);
    Audience {
        user_type: str_of(policy, "visibility")
            .map(|v| v.to_ascii_lowercase())
            .unwrap_or_else(|| "unknown".into()),
        published: policy.get("publishState").and_then(Value::as_str) == Some("PRODUCTION"),
        test_users,
    }
}

pub fn audience(c: &mut Console, project: &str) -> Result<Audience, CliError> {
    let info = brand_info(c, project)?;
    let mut a = audience_of(&info, None);
    if !a.published {
        a.test_users = Some(test_users(c, project)?.len());
    }
    Ok(a)
}

/// The test users in `GetTrustedUserList`'s answer, sorted.
pub fn test_users_of(data: &Value) -> Vec<String> {
    let mut users = strings(data.pointer("/getTrustedUserList/userAccount"));
    users.sort_by_key(|u| u.to_ascii_lowercase());
    users
}

pub fn test_users(c: &mut Console, project: &str) -> Result<Vec<String>, CliError> {
    let info = brand_info(c, project)?;
    if audience_of(&info, None).published {
        return Err(
            CliError::NotFound(format!("{project} is in production, where Google keeps no test users"))
                .because(IN_PRODUCTION)
                .with_remedy(format!(
                    "test users apply only while the app is in Testing (`gconsole audience show --profile {} --project {project}`)",
                    c.running.profile.name
                )),
        );
    }
    let number = project_number(c, project)?;
    let data = graphql(
        c,
        "GetTrustedUserList",
        json!({ "projectNumber": number }),
        &format!("reading {project}'s test users"),
    )?;
    Ok(test_users_of(&data))
}

/// Replace the test-user list with `users`, as the console's Audience page
/// does: the whole list in one request.
pub fn set_test_users(c: &mut Console, project: &str, users: &[String]) -> Result<(), CliError> {
    let number = project_number(c, project)?;
    graphql(
        c,
        "SetTrustedUserList",
        json!({ "projectNumber": number, "trustedUserList": users }),
        &format!("writing {project}'s test users"),
    )?;
    Ok(())
}

/// Of `emails`, those Google does not know as an account: a test user must
/// be a Google Account, Google Workspace or Cloud Identity account, and the
/// console refuses any other address before saving.
pub fn not_accounts(c: &mut Console, emails: &[String]) -> Result<Vec<String>, CliError> {
    if emails.is_empty() {
        return Ok(Vec::new());
    }
    let data = graphql(
        c,
        "PrincipalTypes",
        json!({ "names": emails }),
        "checking that the addresses are Google accounts",
    )?;
    Ok(unknown_principals(&data, emails))
}

/// The addresses `PrincipalTypes` gave `legacyType` 0 (no account), or left
/// out.
pub fn unknown_principals(data: &Value, emails: &[String]) -> Vec<String> {
    let infos = data
        .get("principalInfos")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    emails
        .iter()
        .filter(|e| {
            !infos.iter().any(|i| {
                i.get("principalName")
                    .and_then(Value::as_str)
                    .is_some_and(|n| n.eq_ignore_ascii_case(e))
                    && i.get("legacyType").and_then(Value::as_i64).unwrap_or(0) != 0
            })
        })
        .cloned()
        .collect()
}

/// How long a consent-screen change may take to finish.
const SETTLE: std::time::Duration = std::time::Duration::from_secs(30);

/// Move the app to production (`published`) or back to Testing, as the
/// Audience page's button does, and wait for the change (a long-running
/// operation) to finish.
pub fn set_published(c: &mut Console, project: &str, published: bool) -> Result<(), CliError> {
    let number = project_number(c, project)?;
    let state = if published { "PRODUCTION" } else { "TESTING" };
    let what = format!("changing {project}'s publishing status");
    let data = graphql(
        c,
        "UpdateBrandInfo",
        json!({ "request": {
            "projectNumber": number,
            "updateBrandPolicyRequest": { "projectNumber": number, "publishState": state },
        }}),
        &what,
    )?;
    let op = data.get("updateBrandInfo").cloned().unwrap_or(Value::Null);
    let profile = c.running.profile.name.clone();
    settle(c, &op, &what, &|e: CliError| {
        if published {
            e.with_remedy(format!(
                "the console allows publishing only once Branding is complete; compare `gconsole branding show --profile {profile} --project {project}` with the console's Branding page"
            ))
        } else {
            e
        }
    })
}

/// Wait for the long-running operation a consent-screen mutation started
/// (`op`, as the mutation returned it) to finish, and fail with its error,
/// passed through `refused` (a timeout or a failed request is not).
/// `UpdateBrandInfo` reports `done: false` even for a change Google will
/// refuse, so the outcome is only in `GetOperation`.
fn settle(c: &mut Console, op: &Value, what: &str, refused: &dyn Fn(CliError) -> CliError) -> Result<(), CliError> {
    operation_ok(op, what).map_err(refused)?;
    let Some(name) = str_of(op, "name") else {
        return Ok(());
    };
    let deadline = std::time::Instant::now() + SETTLE;
    loop {
        let d = graphql(c, "GetOperation", json!({ "name": name }), what)?;
        let op = d.get("getOperation").cloned().unwrap_or(Value::Null);
        if op.get("done").and_then(Value::as_bool) == Some(true) {
            return operation_ok(&op, what).map_err(refused);
        }
        if std::time::Instant::now() >= deadline {
            return Err(CliError::Upstream(format!(
                "{what}: Google had not finished after {}s, and the change may still apply",
                SETTLE.as_secs()
            ))
            .with_remedy("read the setting back (its `show` command) before trying again"));
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

/// A long-running operation's own error, if it carries one: `{name, done,
/// result, error: {code, message}}`, as both a mutation and `GetOperation`
/// return it.
pub fn operation_ok(op: &Value, what: &str) -> Result<(), CliError> {
    let e = op.get("error").unwrap_or(&Value::Null);
    let code = e.get("code").and_then(Value::as_i64).unwrap_or(0);
    if code == 0 {
        return Ok(());
    }
    let message = e
        .get("message")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("Google refused it ({})", rpc_code(code)));
    let err = CliError::Upstream(format!("{what}: {message}"));
    Err(match code {
        3 | 9 => err.because(pk_cli_core::Reason::BadRequest),
        7 => err.because(pk_cli_core::Reason::Forbidden),
        _ => err,
    })
}

/// A google.rpc status code's name.
fn rpc_code(code: i64) -> String {
    match code {
        3 => "invalid argument".into(),
        5 => "not found".into(),
        7 => "permission denied".into(),
        9 => "failed precondition".into(),
        n => format!("code {n}"),
    }
}

/// The scope codes the consent screen declares, unreviewed and approved.
pub fn scope_codes(info: &Value) -> Vec<i64> {
    let mut codes: Vec<i64> = Vec::new();
    for key in [
        "/brandPolicy/unreviewedConfig/scopes",
        "/brandPolicy/approvedConfig/scopes",
    ] {
        for c in info.pointer(key).and_then(Value::as_array).into_iter().flatten() {
            if let Some(n) = c.as_i64().or_else(|| c.as_str().and_then(|s| s.parse().ok())) {
                if !codes.contains(&n) {
                    codes.push(n);
                }
            }
        }
    }
    codes
}

/// The scopes `GetScopesInfo` names for `codes`, in the order of `codes`;
/// a code it does not name is shown as `code:<n>`.
pub fn scopes_of(data: &Value, codes: &[i64]) -> Vec<Scope> {
    let matching = data
        .pointer("/getScopesInfo/matchingScopes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    codes
        .iter()
        .map(|code| {
            let m = matching
                .iter()
                .find(|m| m.get("scopeCode").and_then(Value::as_i64) == Some(*code));
            match m {
                Some(m) => Scope {
                    scope: str_of(m, "developerCode").unwrap_or_else(|| format!("code:{code}")),
                    sensitivity: str_of(m, "riskLevel").map(|r| sensitivity(&r)),
                    description: str_of(m, "description"),
                },
                None => Scope {
                    scope: format!("code:{code}"),
                    sensitivity: None,
                    description: None,
                },
            }
        })
        .collect()
}

fn sensitivity(risk: &str) -> String {
    match risk {
        "LOW" => "non_sensitive".into(),
        "SENSITIVE" => "sensitive".into(),
        "RESTRICTED" => "restricted".into(),
        other => other.to_ascii_lowercase(),
    }
}

pub fn scopes(c: &mut Console, project: &str) -> Result<Vec<Scope>, CliError> {
    let info = brand_info(c, project)?;
    let codes = scope_codes(&info);
    if codes.is_empty() {
        return Ok(Vec::new());
    }
    let inputs: Vec<Value> = codes.iter().map(|n| json!({ "scopeCode": n })).collect();
    let data = graphql(
        c,
        "GetScopesInfo",
        json!({ "request": { "scopeInputs": inputs } }),
        &format!("naming {project}'s scopes"),
    )?;
    Ok(scopes_of(&data, &codes))
}

/// The branding in `GetBrandInfo`'s answer.
pub fn branding_of(info: &Value) -> Branding {
    let brand = info.get("brand").unwrap_or(&Value::Null);
    let first = |key: &str| strings(brand.get(key)).into_iter().find(|s| !s.is_empty());
    let mut domains = Vec::new();
    for key in [
        "/brandPolicy/unreviewedConfig/domains",
        "/brandPolicy/approvedConfig/domains",
    ] {
        for d in strings(info.pointer(key)) {
            if !domains.contains(&d) {
                domains.push(d);
            }
        }
    }
    Branding {
        app_name: str_of(brand, "displayName"),
        support_email: str_of(brand, "supportEmail"),
        home_page: str_of(brand, "homePageUrl"),
        privacy_policy: first("privacyPolicyUrls"),
        terms_of_service: first("termsOfServiceUrls"),
        authorized_domains: domains,
        developer_contacts: strings(info.pointer("/brandPolicy/developerEmails")),
    }
}

pub fn branding(c: &mut Console, project: &str) -> Result<Branding, CliError> {
    Ok(branding_of(&brand_info(c, project)?))
}

/// A branding write: each field is `None` to leave it, or the value it
/// becomes. For the three links an empty string clears the link.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BrandingUpdate {
    pub app_name: Option<String>,
    pub support_email: Option<String>,
    pub home_page: Option<String>,
    pub privacy_policy: Option<String>,
    pub terms_of_service: Option<String>,
    /// The whole authorized-domain list after the write.
    pub authorized_domains: Option<Vec<String>>,
}

impl BrandingUpdate {
    /// Only what differs from `current`, so the request names changed
    /// fields alone, as the console's Branding page sends them.
    pub fn against(&self, current: &Branding) -> BrandingUpdate {
        let differs = |want: &Option<String>, have: &Option<String>| -> Option<String> {
            let want = want.as_ref()?;
            (want.as_str() != have.as_deref().unwrap_or("")).then(|| want.clone())
        };
        BrandingUpdate {
            app_name: differs(&self.app_name, &current.app_name),
            support_email: differs(&self.support_email, &current.support_email),
            home_page: differs(&self.home_page, &current.home_page),
            privacy_policy: differs(&self.privacy_policy, &current.privacy_policy),
            terms_of_service: differs(&self.terms_of_service, &current.terms_of_service),
            authorized_domains: self
                .authorized_domains
                .clone()
                .filter(|d| *d != current.authorized_domains),
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == BrandingUpdate::default()
    }

    /// `current` with this update applied.
    pub fn applied_to(&self, current: &Branding) -> Branding {
        let mut b = current.clone();
        let set = |field: &mut Option<String>, v: &Option<String>| {
            if let Some(v) = v {
                *field = Some(v.clone()).filter(|s| !s.is_empty());
            }
        };
        set(&mut b.app_name, &self.app_name);
        set(&mut b.support_email, &self.support_email);
        set(&mut b.home_page, &self.home_page);
        set(&mut b.privacy_policy, &self.privacy_policy);
        set(&mut b.terms_of_service, &self.terms_of_service);
        if let Some(d) = &self.authorized_domains {
            b.authorized_domains = d.clone();
        }
        b
    }
}

/// The `UpdateBrandInfo` request for a branding change, as the console's
/// Branding page builds it on Save: the brand's fields as masks under
/// `updateBrandRequest` (keyed by the project number as brand id), the
/// authorized domains as a whole list under `updateBrandPolicyRequest`, and
/// `isPendingVerification` while a verification case is pending. `info` is
/// `GetBrandInfo`'s answer; `update` names only what changes.
pub fn branding_request(number: &str, info: &Value, update: &BrandingUpdate) -> Value {
    let mut brand = serde_json::Map::new();
    if let Some(name) = &update.app_name {
        brand.insert("nameMask".into(), json!({ "updateName": true, "name": name }));
    }
    if let Some(email) = &update.support_email {
        brand.insert(
            "supportEmailMask".into(),
            json!({ "updateSupportEmail": true, "supportEmail": email }),
        );
    }
    let link = |key: &str, v: &str| {
        if v.is_empty() {
            json!({ "operation": "CLEAR" })
        } else {
            json!({ "operation": "SET", key: v })
        }
    };
    if let Some(v) = &update.home_page {
        brand.insert("homepageUrlMask".into(), link("homepageUrl", v));
    }
    if let Some(v) = &update.privacy_policy {
        brand.insert("privacyPolicyMask".into(), link("privacyPolicyUrl", v));
    }
    if let Some(v) = &update.terms_of_service {
        // The console's own spelling.
        brand.insert("termsOfServiceMask".into(), link("termsOrServiceUrl", v));
    }
    let mut request = json!({ "projectNumber": number });
    if let Some(domains) = &update.authorized_domains {
        request["updateBrandPolicyRequest"] = json!({
            "domains": { "values": domains, "operationType": "SET" },
            "projectNumber": number,
        });
    }
    if !brand.is_empty() {
        brand.insert("brandId".into(), json!(number));
        request["updateBrandRequest"] = Value::Object(brand);
    }
    if info.pointer("/brandPolicy/caseState").and_then(Value::as_str) == Some("PENDING") {
        request["isPendingVerification"] = json!(true);
    }
    json!({ "request": request })
}

/// Write a branding change and wait for Google to finish it. `info` is the
/// `GetBrandInfo` answer the change was planned against.
pub fn set_branding(c: &mut Console, project: &str, info: &Value, update: &BrandingUpdate) -> Result<(), CliError> {
    let number = project_number(c, project)?;
    let what = format!("changing {project}'s branding");
    let data = graphql(c, "UpdateBrandInfo", branding_request(&number, info, update), &what)?;
    let op = data.get("updateBrandInfo").cloned().unwrap_or(Value::Null);
    settle(c, &op, &what, &|e| e)
}
