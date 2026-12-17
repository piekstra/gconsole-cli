# The console's requests

Google publishes no API for these settings. gconsole makes the requests the Cloud console's own
pages make, from a console tab in the profile's Chrome. Each was observed on 2026-11-28 by
recording the console's traffic while doing the same thing by hand on a project made for testing,
except the branding write, read on 2026-12-14 from the Branding page's own script (below).
Values below are invented.

## How a request is made

`src/call.js` runs inside the console tab and makes one request with the page's session:

| Part | Value |
|---|---|
| Cookies | the browser's own (`credentials: "include"`) |
| `Authorization` | `SAPISIDHASH <ts>_<sha1("<ts> <SAPISID> https://console.cloud.google.com")>`, repeated as `SAPISID1PHASH` and `SAPISID3PHASH` with the same hash |
| `X-Goog-AuthUser` | the page's `authuser` (the console rewrites an address there to the account's index) |
| `key` query parameter | the console's public API key, read from the page's own earlier requests to `*.clients6.google.com` |

Only the status and the parsed body come back, with every key matching `/secret/i` removed and any
value shaped like a client secret replaced.

**Trap:** an `X-Origin` header makes Google answer 400 "Origin doesn't match Host for XD3". The
console sends none.

## REST

| What | Request |
|---|---|
| Project number | `GET https://cloudresourcemanager.clients6.google.com/v1/projects/<id>` → `projectNumber`. A project that does not exist answers 403, like one the account cannot see. |
| OAuth clients | `GET https://clientauthconfig.clients6.google.com/v1/clients?projectNumber=<n>&readMask=client_id,redirect_uris,post_message_origins,type,auth_type,creation_time,display_name&returnDisabledClients=false` → `{clients: [...]}`, `{}` when there are none |
| One client | `GET .../v1/clients/lookup_key/client/<client id>?readMask=...` |
| Origins and redirect URIs | `PUT .../v1/clients/<client id>/mask` with `{"redirectUriMask": {"operation": "REPLACE", "redirectUris": [...]}, "postMessageOriginMask": {"operation": "REPLACE", "postMessageOrigins": [...]}}`; answers the whole client |

JavaScript origins are `postMessageOrigins`. A client's answers carry `clientSecrets` even under a
`readMask` that does not name it; `call.js` removes it, and `Client` reads named fields only.
Client creation uses the console form. The POST response stays in Chrome. The helper
dismisses the dialog and Rust checks the client list for a unique name, type, origins and redirects.

## Setup forms

Rust registers a new tab for cleanup in the selected profile. The embedded Node helper
attaches to that target and navigates with `authuser` and the project when applicable.
It follows the English controls observed by oauth-app.mjs.
Project creation checks the resource manager for the exact name and proposed ID. API enablement
requires the service metrics route and a visible Disable API button. If this run enabled a service
before a later failure, exit 5 lists verified services and the failed service with reason
`partial_application`. Previews and failures after only unchanged services preserve the
original error. Consent setup waits for the owner to submit, then checks
GetBrandInfo for the name, support email, developer contact and audience. Scope additions skip existing entries
and check GetScopesInfo. The contact field is filled with the support address.
Offline fixtures exercise these paths. Live setup has not been tested in this version.

## GraphQL

The consent screen goes through persisted GraphQL queries:

```
POST https://cloudconsole-pa.clients6.google.com/v3/entityServices/<Service>/schemas/<SCHEMA>:batchGraphql?prettyPrint=false
{"querySignature": "2/...", "operationName": "<Name>", "variables": {...}}
→ [{"results": [{"data": {...}, "errors": [...]}], "responseContext": {...}}]
```

The page also sends a `requestContext`; Google answers the same without it. Errors come with HTTP
200, in `results[0].errors[0].extensions.status.code` (a google.rpc code).

| Operation | Service | Variables | Answer |
|---|---|---|---|
| `GetBrandInfo` | OAuth | `projectNumber` (string) | `getBrandInfo`: `isBrandConfigured`, `brand {displayName, supportEmail, homePageUrl, privacyPolicyUrls, termsOfServiceUrls}`, `brandPolicy {publishState: TESTING\|PRODUCTION, visibility: EXTERNAL\|INTERNAL, developerEmails, unreviewedConfig {scopes, domains}, approvedConfig {scopes, domains}}` |
| `GetTrustedUserList` | OAuth | `projectNumber` | `getTrustedUserList.userAccount: [email]` |
| `SetTrustedUserList` | OAuth | `projectNumber`, `trustedUserList: [email]` (the whole list) | the stored list |
| `PrincipalTypes` | IAM | `names: [email]` | `principalInfos [{principalName, legacyType}]`; `legacyType` 0 is no Google account |
| `GetScopesInfo` | OAuth | `request.scopeInputs: [{scopeCode}]` | `getScopesInfo.matchingScopes [{scopeCode, developerCode, riskLevel: LOW\|SENSITIVE\|RESTRICTED, description}]` |
| `UpdateBrandInfo` (publishing) | OAuth | `request {projectNumber, updateBrandPolicyRequest {projectNumber, publishState}}` | a long-running operation `{name, done, error}` |
| `UpdateBrandInfo` (branding) | OAuth | `request {projectNumber, updateBrandRequest {brandId, …masks}, updateBrandPolicyRequest {projectNumber, domains}, isPendingVerification}`, each part only when it changes (below) | a long-running operation `{name, done, error}` |
| `GetOperation` | Operations | `name` | `getOperation {done, result: response\|error, error {code, message}}` |

### The branding write

The Branding page's Save compares the form with `GetBrandInfo`'s answer and sends one
`UpdateBrandInfo` naming only what differs (read from its script, the `updateBrandRequest` builder
in the `OauthMicroUi` module, on 2026-12-14):

| Field | Part of `request` |
|---|---|
| App name | `updateBrandRequest.nameMask {updateName: true, name}` |
| Support email | `updateBrandRequest.supportEmailMask {updateSupportEmail: true, supportEmail}` |
| Home page | `updateBrandRequest.homepageUrlMask {operation: "SET", homepageUrl}` or `{operation: "CLEAR"}` |
| Privacy policy | `updateBrandRequest.privacyPolicyMask {operation: "SET", privacyPolicyUrl}` or `CLEAR` |
| Terms of service | `updateBrandRequest.termsOfServiceMask {operation: "SET", termsOrServiceUrl}` or `CLEAR` (Google's spelling) |
| Authorized domains | `updateBrandPolicyRequest.domains {values: [...], operationType: "SET"}`: the whole list, compared with `unreviewedConfig.domains` and `approvedConfig.domains` together |

The domain list the page compares and sends is `unreviewedConfig.domains` and
`approvedConfig.domains` merged; gconsole plans against the same merged list and sends the same
SET. Only a link write has been sent live (below); how Google splits a SET across the two configs
was not observed. A removed domain that Google keeps in `approvedConfig` still reads back, and the
command exits 5 saying so.

The SET replaces the whole list, so the last writer wins. gconsole reads the branding again after
the confirmation and writes nothing if it changed since the diff was shown. After the operation
finishes it reads the branding back up to three times, 2 s apart, before it reports a mismatch.

`updateBrandRequest.brandId` and both `projectNumber`s are the project number as a string. The
page adds `isPendingVerification: true` while `brandPolicy.caseState` is `PENDING`, and uploads a
logo as `updateIconRequest` (gconsole does not change the logo). A one-field write
(`homepageUrlMask` set to the value already there) was sent on 2026-12-14 through
`api::set_branding`: its operation finished without error in about 2 s and the read-back was
unchanged.

Services: OAuth is `OauthEntityService/schemas/OAUTH_GRAPHQL`, IAM is
`IamEntityService/schemas/IAM_GRAPHQL`, Operations is
`OperationsEntityService/schemas/OPERATIONS_GRAPHQL`. `src/api.rs` holds each operation's signature.

### Signatures

A signature is the hash of the operation's query text and changes when Google changes the query.
An unknown one is answered with reason `QUERY_SIGNATURE_NOT_FOUND`; a request with no signature
needs a query whose signature Google already knows, so query text alone is refused ("Signature is
not valid"). The console's scripts on `www.gstatic.com/_/mss/` (the `OauthMicroUi` module) carry
every query as `query Name(...) @Signature(bytes: "2/...") {...}`. On `QUERY_SIGNATURE_NOT_FOUND`,
gconsole reads the current signature from the scripts the tab loaded (`src/signatures.js`) and
retries once.

## Traps

- **Test users must be Google accounts.** The console checks each address with `PrincipalTypes`
  before saving and refuses `legacyType` 0: plus-addresses and addresses at domains without Google
  accounts are refused. gconsole makes the same check before writing (exit 2).
- **In production there are no test users.** `GetTrustedUserList` answers code 3 (invalid
  argument). The list comes back unchanged on returning to Testing.
- **Links belong on authorized domains.** Google requires the home page, privacy policy and terms
  on an authorized domain to publish or verify; `branding set` warns about a link that is not.
- **Publishing is refused until Branding is complete.** The page disables the button; the request
  itself starts an operation that ends with code 3 and no message. `UpdateBrandInfo` reports
  `done: false` either way, so the outcome is only in `GetOperation`.
- **The consent screen may not exist.** A project that never ran the console's "Get started"
  answers `isBrandConfigured: false` and brand id `0`; gconsole reports not found (exit 4).
- **Authorized domains follow the clients.** Adding an origin on a new domain adds that domain to
  `unreviewedConfig.domains`.
- **Client changes take time.** The console says a client change can take 5 minutes to a few hours
  to apply.

### console-setup/v1

All five commands return `command`, `project` (ID), `dry_run`, `options` and `items`.
The command selects the following fields. Items is empty except for APIs and scopes.

| command | options | other fields |
|---|---|---|
| projectCreate | name | project is the proposed ID during preview |
| apiEnable | empty | items lists services. apis reports service and enabled, with already or would_enable when applicable |
| consentCreate | app_name, support_email, internal | existing when checking a configured screen or after submission |
| scopesAdd | empty | items lists missing scopes from before the write |
| clientCreate | name, type, origin and redirect lists | client_id after verification |

When checking an uncertain creation, a matching preview returns the project or client ID
with `pending: true` and `reconciled: false`. Confirmed reconciliation reverses those flags.
