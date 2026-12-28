//! What a vendor's refusal says of the key that the call went out on.
//!
//! A vendor turns a call down for what it asks, for the state the vendor is in, or for the account it came on: the key is
//! wrong, the account can't pay or may not use the model, or it was sent all it takes for now. Only of the last kind can
//! another key of the provider's serve the same call, and this one is better left alone for a while.
//!
//! The status alone doesn't tell them apart. An account without credit gets a 429 at OpenAI and at Kling, and a 400 at
//! Recraft; a wrong key gets a 400 at Google; and a 403 is a refused picture at Meshy, and a locked account at fal. So a
//! vendor's own codes are read first, and a 403 is the key's only where that vendor's documents say so. A call that a
//! vendor won't answer for what it shows is never tried on one account after another.

use std::time::Duration;

use serde_json::Value;

use super::vendor_call::vendor_words;
use super::ProviderError;

/// What is wrong with the account that a call went out on. Where several keys were asked, the caller hears the last of
/// these that one of them met: the one that passes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeyTrouble {
    /// The account may not use this model, or the key may not do this. Others it may.
    NotAllowed,
    /// The vendor doesn't take the key: it is wrong, revoked, expired or blocked.
    Refused,
    /// The account can't pay: no credit is left, a bill is overdue, or a spending limit is reached.
    NoCredit,
    /// The account was sent all it takes for now.
    Busy,
}

impl KeyTrouble {
    /// What `error`, which ended a call to `provider`, says of the key it went out on, if it says anything of that.
    pub fn of(provider: &str, error: &ProviderError) -> Option<Self> {
        let (status, body) = match error {
            ProviderError::RateLimited { provider_error, .. } => (429, provider_error),
            // A success whose body is a refusal comes without a status.
            ProviderError::RequestFailed { status_code, provider_error, .. } => (status_code.unwrap_or(200), provider_error),
            // The adapter's own word, the vendor's on a job it had taken, or nobody's.
            _ => return None,
        };
        body.as_ref().and_then(|body| by_its_code(provider, status, body)).or(match status {
            401 => Some(Self::Refused),
            402 => Some(Self::NoCredit),
            429 => Some(Self::Busy),
            _ => None,
        })
    }

    /// Whether it passes by itself, so that the same call may go out on the same key again.
    pub fn passes(self) -> bool {
        self == Self::Busy
    }

    /// How long a key that met this with `error` is left alone while another will do: as long as its vendor asked, half a
    /// minute where that only says that it is too much, and five minutes for what a person has to see to.
    pub fn rest(self, error: &ProviderError) -> Duration {
        match (self, error) {
            (Self::Busy, ProviderError::RateLimited { retry_after_ms, .. }) => Duration::from_millis(*retry_after_ms).min(LONGEST_REST),
            (Self::Busy, _) => Duration::from_secs(30),
            _ => Duration::from_secs(300),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotAllowed => "not_allowed",
            Self::Refused => "refused",
            Self::NoCredit => "no_credit",
            Self::Busy => "busy",
        }
    }

    /// The one that [`as_str`](Self::as_str) names so.
    pub fn named(name: &str) -> Option<Self> {
        [Self::NotAllowed, Self::Refused, Self::NoCredit, Self::Busy].into_iter().find(|trouble| trouble.as_str() == name)
    }
}

/// The longest a vendor's word keeps a key at rest: a key that asks for a day is tried now and then all the same.
const LONGEST_REST: Duration = Duration::from_secs(3600);

/// What `provider`'s own codes in `body`, which came with `status`, say of the key. `None` where they say no more than the
/// status does.
fn by_its_code(provider: &str, status: u16, body: &Value) -> Option<KeyTrouble> {
    use KeyTrouble::*;
    let text = |at: &str| body.pointer(at).and_then(Value::as_str).unwrap_or_default();
    let says = |words: &str| vendor_words(body).is_some_and(|said| said.contains(words));
    match provider {
        // Each a 429: "`credit_balance_exhausted`", "`organization_spend_limit_exceeded`", … "The broader `error.type` can
        // still be `insufficient_quota`." Its pictures answer "billing_hard_limit_reached" with a 400. "Country, region, or
        // territory not supported" is about where the server stands, whatever the key; its other 403s are about what the
        // organization may use ("Your organization must be verified to use the model"), and so is a 404 for a model.
        // @see <https://developers.openai.com/api/docs/guides/error-codes.md> (2026-12-27)
        // @see <https://community.openai.com/t/572481> (`billing_hard_limit_reached`), <https://community.openai.com/t/1369211>
        //   (an organization that isn't verified), <https://community.openai.com/t/1378804> ("Missing scopes") (2026-12-27)
        "openai" => match (status, text("/error/code")) {
            (
                _,
                "credit_balance_exhausted"
                | "organization_spend_limit_exceeded"
                | "project_spend_limit_exceeded"
                | "api_key_spend_limit_exceeded"
                | "organization_usage_limit_exceeded"
                | "insufficient_quota"
                | "billing_hard_limit_reached",
            ) => Some(NoCredit),
            _ if text("/error/type") == "insufficient_quota" => Some(NoCredit),
            (403, "unsupported_country_region_territory") => None,
            (403, _) | (404, "model_not_found") => Some(NotAllowed),
            (401, _) if says("Missing scopes") => Some(NotAllowed),
            _ => None,
        },
        // A wrong key is a 400 that says so in a `reason`: `API_KEY_INVALID`, or another restriction of the key's. A 403:
        // "Your API key lacks permission for this resource, or your project is restricted or requires verification or
        // billing changes." A 400 `FAILED_PRECONDITION` can be a project without billing, and a country Google doesn't serve.
        // @see <https://aistudio.google.com/docs/api-errors.md> (2026-12-27)
        // @see <https://raw.githubusercontent.com/googleapis/googleapis/master/google/api/error_reason.proto> (2026-12-23)
        "google" => {
            let mut reasons = body["error"]["details"].as_array().into_iter().flatten().filter_map(|detail| detail["reason"].as_str());
            if status == 403 || reasons.any(|reason| reason.starts_with("API_KEY_")) {
                return Some(Refused);
            }
            (text("/error/status") == "FAILED_PRECONDITION" && says("billing")).then_some(NoCredit)
        }
        // "400 | … An incorrect API key was supplied."; "403 | Your API key or team doesn't have permission to perform the
        // action. Your API key or team is blocked." And "Your API requests will be automatically rejected once your prepaid
        // credits are depleted", with no word on the status. (Its 403 for what a picture shows is charged, and ends the
        // request before anybody asks this.)
        // @see <https://docs.grok.com/developers/debugging.md>, <https://docs.grok.com/console/billing.md> (2026-12-27)
        "xai" => match status {
            400 if says("Incorrect API key") => Some(Refused),
            403 | 429 if says("credits") => Some(NoCredit),
            403 if says("blocked") => Some(Refused),
            403 => Some(NotAllowed),
            _ => None,
        },
        // 403: "The key cannot use this model. Reasons include missing permissions, a model restriction on the key, a locked
        // account, or a spending limit." An account is locked "When your credit balance drops below your account's lock
        // threshold".
        // @see <https://fal.ai/docs/api-reference/inference-api/sync/run.md>, <https://fal.ai/docs/documentation/model-apis/faq.md> (2026-12-27)
        "fal" if status == 403 => Some(if ["locked", "balance", "spending limit"].into_iter().any(says) { NoCredit } else { NotAllowed }),
        // "403 - `Forbidden`: Your API key does not have permission to access the specified resource", which is what a wrong
        // one gets, at Luma too ("Not authenticated").
        // @see <https://docs.bfl.ml/api_integration/errors.md> (2026-12-27)
        "bfl" | "luma" => (status == 403).then_some(Refused),
        // "No access to the endpoint, model or custom model | `403`"
        // @see <https://developer.ideogram.ai/v2/ideogram-api/errors.md> (2026-12-27)
        "ideogram" => (status == 403).then_some(NotAllowed),
        // "'403': Needs a Tier 1+ plan"; "'529': Rate limit exceeded".
        // @see <https://api.pixellab.ai/v2/openapi.json> (2026-12-27)
        "pixellab" => match status {
            403 => Some(NotAllowed),
            529 => Some(Busy),
            _ => None,
        },
        // "`400` | Not enough API units | `{"code": "not_enough_credits", "message": ""}`"
        // @see <https://www.recraft.ai/docs/api-reference/error-handling.md> (2026-12-27)
        "recraft" => (text("/code") == "not_enough_credits").then_some(NoCredit),
        // "403 | You do not have permission to access the resource, or your credits are insufficient", which is code 2010.
        // @see <https://developers.tripo3d.ai/en/docs/error-handling.md> (2026-12-27)
        "tripo" if status == 403 => Some(if body["code"] == 2010 { NoCredit } else { NotAllowed }),
        // Its 403 for what is asked (`moderation_blocked`, `input_task_unsupported`) is an `invalid_input`. Of the others,
        // "`ip_not_authorized` | The request came from an address outside the API key's IP allowlist."
        // @see <https://docs.meshy.ai/api/v2/errors.md> (2026-12-27)
        "meshy" if text("/type") == "permission_denied" => Some(if text("/code") == "ip_not_authorized" { Refused } else { NotAllowed }),
        // "Invalid response from authorization hook", "Authentication hook unauthorized this request": with no word on the status.
        // @see <https://docs.leonardo.ai/docs/api-error-messages.md> (2026-12-27)
        "leonardo" => ["authorization hook", "Authentication hook"].into_iter().any(says).then_some(Refused),
        // Named in `reason`: "CreditInsufficient", "Forbidden: The request lacks permission", "QuotaExceeded: Concurrency
        // limit exceeded", "TooManyRequests", "SystemThrottling".
        // @see <https://platform.vidu.com/docs/api-reference/other-documentation/error-codes.md> (2026-12-27)
        "vidu" => match text("/reason") {
            "Unauthorized" => Some(Refused),
            "CreditInsufficient" => Some(NoCredit),
            "Forbidden" => Some(NotAllowed),
            "QuotaExceeded" | "TooManyRequests" | "SystemThrottling" => Some(Busy),
            _ => None,
        },
        // Of its 403s these are the account's; "OperationDenied.InvalidState" and the like are about the request. A 404 is a
        // model that "Your account … has not activated", and two of its 429s a model's own limit: "exhausted its free trial
        // quota for the … model", "reached the set inference limit for the … model".
        // @see <https://docs.byteplus.com/en/docs/modelark/error-codes> (2026-12-27)
        "bytedance" => match text("/error/code") {
            "AccountOverdueError" | "OperationDenied.ServiceOverdue" => Some(NoCredit),
            "AccessDenied" | "OperationDenied.PermissionDenied" | "OperationDenied.ServiceNotOpen" | "ModelNotOpen" | "QuotaExceeded" | "SetLimitExceeded" => {
                Some(NotAllowed)
            }
            code if code.starts_with("InvalidEndpointOrModel") => Some(NotAllowed),
            _ => None,
        },
        // "Arrearage: … the API Key has an overdue payment"; "AllocationQuota.FreeTierOnly: The free tier of the model has been
        // exhausted". Its `insufficient_quota` is a limit by the minute.
        // @see <https://www.alibabacloud.com/help/en/model-studio/error-code> (2026-12-27)
        "alibaba" => match text("/code") {
            "Arrearage" | "PrepaidBillOverdue" | "PostpaidBillOverdue" | "CommodityNotPurchased" | "BudgetLimitExceeded" => Some(NoCredit),
            "AllocationQuota.FreeTierOnly" => Some(NotAllowed),
            code if code.contains("AccessDenied") || code == "access_denied" => Some(NotAllowed),
            _ => None,
        },
        // 403 `AccessDeniedException`: "you do not have sufficient permissions", or no access to the model. A key AWS doesn't
        // know, or a signature that doesn't fit, is a 403 too, which its words tell apart: "The security token included in the
        // request is invalid." One "expired: date is now earlier than date" is about this server's clock. A 400
        // `ServiceQuotaExceededException`: "Your request exceeds the service quota for your account."
        // @see <https://docs.aws.amazon.com/bedrock/latest/userguide/troubleshooting-api-error-codes.html> (2026-12-27)
        // @see <https://docs.aws.amazon.com/IAM/latest/UserGuide/reference_sigv-troubleshooting.html> (2026-12-23)
        "bedrock" => match status {
            403 if says("Signature expired") || says("Signature not yet current") => None,
            403 if says("security token") || says("signature") => Some(Refused),
            403 => Some(NotAllowed),
            400 if says("service quota") => Some(Busy),
            _ => None,
        },
        "kling" => kling(body),
        "minimax" => minimax(body),
        "pixverse" => pixverse(body),
        // HTTP 200 and `Response.Error`: "AuthFailure.SecretIdNotFound", "UnauthorizedOperation", "ResourcesSoldOut.ChargeStatusException |
        // 账号已欠费" (in arrears), "RequestLimitExceeded". "AuthFailure.SignatureExpire" is about this server's clock.
        // @see <https://cloud.tencent.com/document/api/1616/107794> (2026-12-27)
        "hunyuan" => match text("/Response/Error/Code") {
            "AuthFailure.SignatureExpire" => None,
            "ResourcesSoldOut.ChargeStatusException" => Some(NoCredit),
            code if code.contains("UnauthorizedOperation") => Some(NotAllowed),
            code if ["AuthFailure", "IpInBlacklist", "IpNotInWhitelist"].into_iter().any(|kind| code.starts_with(kind)) => Some(Refused),
            code if code.starts_with("RequestLimitExceeded") => Some(Busy),
            _ => None,
        },
        // Its own codes: "403001 | … you do not have invocation permission", "403002 | The current API Key is not authorized to
        // access model", "403003 | The account associated with the API Key has been disabled", "403005 | Source IP … is not in
        // the API Key allowlist"; a 402 can't pay. What it resells answers in the words of whoever made it.
        // @see <https://cloud.tencent.com/document/product/1823/131595> (2026-12-27)
        "tokenhub" => match text("/error/code") {
            "" => kling(body).or_else(|| minimax(body)).or_else(|| pixverse(body)),
            "403001" | "403002" | "403006" => Some(NotAllowed),
            "403003" | "403005" => Some(Refused),
            _ => None,
        },
        _ => None,
    }
}

/// "401 | 1000 | Authentication failed", … "429 | 1100 | Abnormal account status", "429 | 1101 | Account in arrears", "429 | 1102
/// | Resource pack exhausted or expired", "403 | 1103 | Unauthorized access to requested resource, such as API/model", "429 |
/// 1302 | Too many requests", "429 | 1303 | Concurrency or QPS exceeds the prepaid resource package limit", "403 | 1305 | The
/// request IP address is not in the whitelist … for the corresponding key".
/// @see <https://kling.ai/document-api/api/get-started/error-codes.md> (2026-12-27)
fn kling(body: &Value) -> Option<KeyTrouble> {
    match body["code"].as_i64()? {
        1000..=1004 | 1100 | 1305 => Some(KeyTrouble::Refused),
        1101 | 1102 => Some(KeyTrouble::NoCredit),
        1103 => Some(KeyTrouble::NotAllowed),
        1302 | 1303 => Some(KeyTrouble::Busy),
        _ => None,
    }
}

/// "1004 | not authorized / token not match group", "2049 | invalid API Key", "2057 | not token plan token"; "1008 | insufficient
/// balance", "2053 | insufficient credit", "2056 | usage limit exceeded", "2067 | usage limit reached and credit auto consumption
/// is off"; "2022 | model is not exist … make sure you have access to this model", "2061", "2068 | The current plan tier does
/// not support this model"; and its limits: "1002 | rate limit", "1041 | conn limit", "1045", "2045" to "2047", "2062".
/// @see <https://platform.minimax.io/docs/api-reference/errorcode.md> (2026-12-27)
fn minimax(body: &Value) -> Option<KeyTrouble> {
    match body["base_resp"]["status_code"].as_i64()? {
        1004 | 2049 | 2057 => Some(KeyTrouble::Refused),
        1008 | 2053 | 2056 | 2067 => Some(KeyTrouble::NoCredit),
        2022 | 2061 | 2068 => Some(KeyTrouble::NotAllowed),
        1002 | 1041 | 1045 | 2045..=2047 | 2062 => Some(KeyTrouble::Busy),
        _ => None,
    }
}

/// "`10001` | Invalid authentication token", … "`10005` | API key is unregistered", "`400009` | Token is missing", "`400012` |
/// Invalid account"; "`500090` | Insufficient balance"; "`500020` | User does not have permission for this operation";
/// "`500044` | Reached the limit for concurrent generations", "`712008` | Request too fast".
/// @see <https://docs.platform.pixverse.ai/error-codes-2394992m0.md> (2026-12-27)
fn pixverse(body: &Value) -> Option<KeyTrouble> {
    match body["ErrCode"].as_i64()? {
        10001..=10005 | 400009 | 400012 => Some(KeyTrouble::Refused),
        500090 => Some(KeyTrouble::NoCredit),
        500020 => Some(KeyTrouble::NotAllowed),
        500044 | 712008 => Some(KeyTrouble::Busy),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use KeyTrouble::*;

    fn failed(status: u16, body: Value) -> ProviderError {
        let status_code = (status != 200).then_some(status);
        ProviderError::RequestFailed { message: "no".into(), status_code, provider_error: (!body.is_null()).then_some(body), retryable: false }
    }

    /// Each vendor's own words for a key, an account or a limit, from its documents, beside its words for a request that no
    /// other key would help.
    #[test]
    fn each_vendor_says_in_its_own_way_that_the_key_is_the_trouble() {
        let openai = |code: Value, kind: &str| json!({ "error": { "message": "m", "type": kind, "param": null, "code": code } });
        let google = |status: &str, message: &str, reason: &str| json!({ "error": { "code": 400, "message": message, "status": status, "details": [{ "reason": reason }] } });
        let error = |code: &str| json!({ "error": { "code": code, "message": "m" } });
        let code = |code: &str| json!({ "code": code, "message": "m" });
        let kling = |code: u32| json!({ "code": code, "message": "m", "request_id": "r" });
        let minimax = |code: u32| json!({ "base_resp": { "status_code": code, "status_msg": "m" } });
        let pixverse = |code: u32| json!({ "ErrCode": code, "ErrMsg": "m", "Resp": null });
        let tencent = |code: &str| json!({ "Response": { "Error": { "Code": code, "Message": "m" }, "RequestId": "r" } });
        let meshy = |kind: &str, code: &str| json!({ "type": kind, "code": code, "message": "m" });
        let fal = |detail: &str| json!({ "detail": detail });
        for (provider, status, body, says) in [
            ("openai", 401, openai(json!("invalid_api_key"), "invalid_request_error"), Some(Refused)),
            ("openai", 429, openai(json!("rate_limit_exceeded"), "requests"), Some(Busy)),
            ("openai", 429, openai(json!("insufficient_quota"), "insufficient_quota"), Some(NoCredit)),
            ("openai", 429, openai(json!("project_spend_limit_exceeded"), "insufficient_quota"), Some(NoCredit)),
            ("openai", 429, openai(json!("a_new_limit"), "insufficient_quota"), Some(NoCredit)),
            ("openai", 400, openai(json!("billing_hard_limit_reached"), "invalid_request_error"), Some(NoCredit)),
            ("openai", 403, openai(Value::Null, "invalid_request_error"), Some(NotAllowed)),
            ("openai", 404, openai(json!("model_not_found"), "invalid_request_error"), Some(NotAllowed)),
            ("openai", 403, openai(json!("unsupported_country_region_territory"), "request_forbidden"), None),
            ("openai", 400, openai(json!("moderation_blocked"), "image_generation_user_error"), None),
            ("google", 400, google("INVALID_ARGUMENT", "API key not valid.", "API_KEY_INVALID"), Some(Refused)),
            ("google", 403, google("PERMISSION_DENIED", "Your project has been denied access.", "SERVICE_DISABLED"), Some(Refused)),
            ("google", 402, google("PAYMENT_REQUIRED", "Your Prepay credit balance is depleted.", ""), Some(NoCredit)),
            ("google", 400, google("FAILED_PRECONDITION", "Please enable billing on your project.", ""), Some(NoCredit)),
            ("google", 400, google("FAILED_PRECONDITION", "User location is not supported for the API use.", ""), None),
            ("google", 429, google("RESOURCE_EXHAUSTED", "You exceeded your current quota.", ""), Some(Busy)),
            ("xai", 400, json!({ "code": "Client specified an invalid argument", "error": "Incorrect API key provided: xx***." }), Some(Refused)),
            ("xai", 400, json!({ "code": "Client specified an invalid argument", "error": "Invalid aspect ratio." }), None),
            ("xai", 403, json!({ "code": "c", "error": "Your team is blocked." }), Some(Refused)),
            ("xai", 403, json!({ "code": "c", "error": "Your team has used all available credits." }), Some(NoCredit)),
            ("xai", 403, json!({ "code": "c", "error": "The caller does not have permission to execute the specified operation" }), Some(NotAllowed)),
            ("fal", 401, fal("Invalid key"), Some(Refused)),
            ("fal", 403, fal("User is locked. Reason: Exhausted balance."), Some(NoCredit)),
            ("fal", 403, fal("This key may not use fal-ai/flux/dev"), Some(NotAllowed)),
            ("fal", 429, json!({ "detail": "Reached concurrent requests limit of 10", "type": "concurrent_requests_limit" }), Some(Busy)),
            ("fal", 422, json!({ "detail": [{ "msg": "flagged", "type": "content_policy_violation" }] }), None),
            ("bfl", 403, fal("Not authenticated"), Some(Refused)),
            ("luma", 403, fal("Not authenticated"), Some(Refused)),
            ("ideogram", 402, json!({ "reject_reason": "insufficient_funds" }), Some(NoCredit)),
            ("ideogram", 403, json!({ "error": "Your organization has no access." }), Some(NotAllowed)),
            ("pixellab", 403, fal("Needs a Tier 1+ plan"), Some(NotAllowed)),
            ("pixellab", 529, fal("Rate limit exceeded"), Some(Busy)),
            ("recraft", 400, code("not_enough_credits"), Some(NoCredit)),
            ("recraft", 400, code("invalid_request_parameter"), None),
            ("tripo", 403, json!({ "code": 2010, "message": "Insufficient balance" }), Some(NoCredit)),
            ("tripo", 403, json!({ "code": 1, "message": "m" }), Some(NotAllowed)),
            ("tripo", 400, json!({ "code": 2008, "message": "The input is rejected" }), None),
            ("meshy", 402, meshy("insufficient_credits", "credit_limit_reached"), Some(NoCredit)),
            ("meshy", 403, meshy("permission_denied", "ip_not_authorized"), Some(Refused)),
            ("meshy", 403, meshy("permission_denied", "scope_not_granted"), Some(NotAllowed)),
            ("meshy", 403, meshy("invalid_input", "moderation_blocked_nsfw"), None),
            ("leonardo", 400, json!({ "error": "Invalid response from authorization hook", "path": "$", "code": "unexpected" }), Some(Refused)),
            ("vidu", 400, json!({ "code": 400, "reason": "CreditInsufficient", "message": "insufficient credits" }), Some(NoCredit)),
            ("vidu", 400, json!({ "code": 400, "reason": "TaskPromptPolicyViolation", "message": "prompt policy violation" }), None),
            ("bytedance", 403, error("AccountOverdueError"), Some(NoCredit)),
            ("bytedance", 404, error("ModelNotOpen"), Some(NotAllowed)),
            ("bytedance", 403, error("OperationDenied.UnsupportedPhase"), None),
            ("bytedance", 429, error("AccountRateLimitExceeded"), Some(Busy)),
            ("alibaba", 400, code("Arrearage"), Some(NoCredit)),
            ("alibaba", 403, code("Model.AccessDenied"), Some(NotAllowed)),
            ("alibaba", 429, code("insufficient_quota"), Some(Busy)),
            ("bedrock", 403, json!({ "message": "The security token included in the request is invalid." }), Some(Refused)),
            ("bedrock", 403, json!({ "message": "You don't have access to the model with the specified model ID." }), Some(NotAllowed)),
            ("bedrock", 403, json!({ "message": "Signature expired: 20261227T000000Z is now earlier than 20261227T010000Z" }), None),
            ("kling", 429, kling(1102), Some(NoCredit)),
            ("kling", 429, kling(1302), Some(Busy)),
            ("kling", 403, kling(1103), Some(NotAllowed)),
            ("kling", 400, kling(1301), None),
            ("minimax", 200, minimax(2049), Some(Refused)),
            ("minimax", 200, minimax(1008), Some(NoCredit)),
            ("minimax", 200, minimax(1002), Some(Busy)),
            ("minimax", 200, minimax(1026), None),
            ("pixverse", 200, pixverse(10005), Some(Refused)),
            ("pixverse", 200, pixverse(500090), Some(NoCredit)),
            ("pixverse", 200, pixverse(500063), None),
            ("hunyuan", 200, tencent("AuthFailure.SecretIdNotFound"), Some(Refused)),
            ("hunyuan", 200, tencent("AuthFailure.SignatureExpire"), None),
            ("hunyuan", 200, tencent("AuthFailure.UnauthorizedOperation"), Some(NotAllowed)),
            ("hunyuan", 200, tencent("ResourcesSoldOut.ChargeStatusException"), Some(NoCredit)),
            ("hunyuan", 200, tencent("RequestLimitExceeded.JobNumExceed"), Some(Busy)),
            ("hunyuan", 200, tencent("FailedOperation.ModerationFailed"), None),
            ("tokenhub", 402, error("403004"), Some(NoCredit)),
            ("tokenhub", 403, error("403005"), Some(Refused)),
            ("tokenhub", 429, kling(1101), Some(NoCredit)),
            ("tokenhub", 200, minimax(1008), Some(NoCredit)),
            ("tokenhub", 200, pixverse(500044), Some(Busy)),
            ("tokenhub", 451, error("451001"), None),
            // By the status, where a vendor says no more: and a 403 says nothing of whose matter it is.
            ("replicate", 401, fal("Unauthenticated"), Some(Refused)),
            ("replicate", 402, fal("Insufficient credit"), Some(NoCredit)),
            ("replicate", 429, fal("Request was throttled."), Some(Busy)),
            ("replicate", 403, fal("Forbidden"), None),
            ("runway", 503, Value::Null, None),
            ("runway", 401, Value::Null, Some(Refused)),
        ] {
            let said = body.to_string();
            assert_eq!(KeyTrouble::of(provider, &failed(status, body)), says, "{provider}, HTTP {status}: {said}");
        }
    }

    /// What no vendor said of a call's key says nothing of it, whatever its status is.
    #[test]
    fn only_a_vendors_refusal_of_a_call_says_anything_of_its_key() {
        let verdict = ProviderError::Verdict { message: "m".into(), status_code: Some(401), provider_error: None };
        let lost = ProviderError::Lost { message: "m".into(), provider_error: None, unwell: true };
        for error in
            [verdict, lost, ProviderError::Timeout { timeout_ms: 1 }, ProviderError::NotConfigured("openai".into()), ProviderError::InvalidRequest("m".into())]
        {
            assert_eq!(KeyTrouble::of("openai", &error), None, "{error:?}");
        }
    }

    #[test]
    fn a_busy_key_rests_as_long_as_its_vendor_asked_and_no_longer_than_an_hour() {
        let limited = |ms| ProviderError::RateLimited { provider: "openai".into(), retry_after_ms: ms, message: "m".into(), provider_error: None };
        assert_eq!(Busy.rest(&limited(20_000)), Duration::from_secs(20));
        assert_eq!(Busy.rest(&limited(86_400_000)), LONGEST_REST);
        assert_eq!(Busy.rest(&failed(429, Value::Null)), Duration::from_secs(30));
        // Out of credit, whatever its 429 says of coming back.
        assert_eq!(NoCredit.rest(&limited(1000)), Duration::from_secs(300));
        for trouble in [NotAllowed, Refused, NoCredit, Busy] {
            assert_eq!(KeyTrouble::named(trouble.as_str()), Some(trouble));
        }
        assert!(NotAllowed < Refused && Refused < NoCredit && NoCredit < Busy, "the caller hears of what passes first");
    }
}
