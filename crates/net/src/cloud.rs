//! Bambu cloud HTTP API: login (password, email/SMS code, TFA), the saved session
//! (`app_data()/auth.json`, 0600), user profile, bound devices, print history, presets.
//!
//! Evidence: mitmproxy capture of the official app 02.09.02.62 and live calls with the
//! user's token (profile, bind, tasks, firmware: verified 2026-12-04); the login flows follow
//! ha-bambulab / OpenBambuAPI (not exercised live, to avoid real login attempts on the account).
//! See `docs/net.md`. Cloud printing is in [`crate::cloud_print`].

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::json::{as_bool, as_i64, as_string};
use crate::model::PrinterModel;
use crate::{Error, Result};

/// Bambu account region. Accounts live in one region; China uses separate hosts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Region {
    /// Everything outside mainland China (`api.bambulab.com`, `us.mqtt.bambulab.com`).
    #[default]
    Global,
    /// Mainland China (`api.bambulab.cn`, `cn.mqtt.bambulab.com`).
    China,
}

impl Region {
    /// Map the official app's `app.region` setting ("China", "North America", ...) to a region.
    pub fn from_app_region(name: &str) -> Region {
        if name.eq_ignore_ascii_case("china") || name.eq_ignore_ascii_case("chn") { Region::China } else { Region::Global }
    }
    /// The endpoints for this region.
    pub fn endpoints(self) -> Endpoints {
        match self {
            Region::Global => Endpoints {
                api: "https://api.bambulab.com".into(),
                web: "https://bambulab.com".into(),
                mqtt_host: "us.mqtt.bambulab.com".into(),
            },
            Region::China => Endpoints {
                api: "https://api.bambulab.cn".into(),
                web: "https://bambulab.cn".into(),
                mqtt_host: "cn.mqtt.bambulab.com".into(),
            },
        }
    }
}

/// Base URLs for one region (overridable for tests).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoints {
    /// REST API base, e.g. `https://api.bambulab.com`.
    pub api: String,
    /// Website base (TFA login), e.g. `https://bambulab.com`.
    pub web: String,
    /// Cloud MQTT broker host (port 8883, TLS).
    pub mqtt_host: String,
}

/// How this client identifies itself to the cloud. The defaults reproduce the header set of
/// Bambu Studio 02.09.02.62 on macOS (this project is a Bambu Studio fork). Some endpoints
/// (`/my/task`, `/user/ttcode`) reject anything but `X-BBL-Client-Name: BambuStudio`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientIdentity {
    /// `X-BBL-Client-Name`.
    pub client_name: String,
    /// `X-BBL-Client-Type`.
    pub client_type: String,
    /// `X-BBL-Client-Version`.
    pub client_version: String,
    /// `X-BBL-Agent-Version` (networking plugin version the official app reports).
    pub agent_version: String,
    /// `X-BBL-OS-Type` / `X-BBL-Agent-OS-Type`.
    pub os_type: String,
    /// `X-BBL-OS-Version`.
    pub os_version: String,
    /// `X-BBL-Language`.
    pub language: String,
    /// `User-Agent`.
    pub user_agent: String,
}

impl Default for ClientIdentity {
    fn default() -> Self {
        ClientIdentity {
            client_name: "BambuStudio".into(),
            client_type: "slicer".into(),
            client_version: "02.09.02.62".into(),
            agent_version: "02.09.02.50".into(),
            os_type: if cfg!(target_os = "macos") { "macos" } else if cfg!(windows) { "windows" } else { "linux" }.into(),
            os_version: "".into(),
            language: "en-US".into(),
            user_agent: "bambu_network_agent/02.09.02.50".into(),
        }
    }
}

/// The persisted login (`app_data()/auth.json`). Holds secrets: never log or serialize it to
/// agents; use [`Cloud::session_info`] for display.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Session {
    /// Account region.
    #[serde(default)]
    pub region: Region,
    /// Bearer token.
    pub access_token: String,
    /// Refresh token (usually equal to the access token; the refresh endpoint is mostly dead).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// Unix seconds when the token expires, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    /// Numeric user id (cloud MQTT username is `u_<uid>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<u64>,
    /// Account e-mail / phone used to log in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Stable per-install id sent as `X-BBL-Device-ID`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    /// Unix seconds when saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_at: Option<i64>,
}

/// Non-secret view of the session for UIs and agents.
#[derive(Clone, Debug, Serialize)]
pub struct SessionInfo {
    /// Account region.
    pub region: Region,
    /// Numeric user id.
    pub uid: Option<u64>,
    /// Display name.
    pub name: Option<String>,
    /// Token expiry (unix seconds), if known.
    pub expires_at: Option<i64>,
    /// Whether the token is known to be expired.
    pub expired: bool,
}

/// Outcome of a login step.
#[derive(Debug)]
pub enum LoginStep {
    /// Logged in; the session is saved.
    Done(Cloud),
    /// The account needs an e-mail (or SMS) verification code: call
    /// [`Cloud::send_email_code`] then [`Cloud::login_code`].
    NeedVerifyCode,
    /// Two-factor authentication is enabled: call [`Cloud::login_tfa`] with this key and the
    /// 6-digit code from the authenticator app.
    NeedTfa {
        /// Opaque key from the password step.
        tfa_key: String,
    },
}

/// User profile (`GET /v1/user-service/my/profile`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UserProfile {
    /// Numeric user id.
    pub uid: u64,
    /// Display name.
    pub name: String,
    /// Avatar image URL.
    pub avatar: String,
    /// Printer product names on the account (e.g. `["A1", "A1 mini"]`).
    #[serde(default)]
    pub product_models: Vec<String>,
}

/// A printer bound to the account (`GET /v1/iot-service/api/user/bind`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BoundDevice {
    /// Serial number (MQTT topic id).
    pub dev_id: String,
    /// User-given name.
    pub name: String,
    /// Online according to the cloud.
    pub online: bool,
    /// Cloud print status (`SUCCESS`, `RUNNING`, `FAILED`, ...).
    pub print_status: String,
    /// Current/last cloud job id.
    pub print_job: Option<i64>,
    /// Internal model id (`N1`, `N2S`, `C12`, `BL-P001`, ...).
    pub model_id: String,
    /// Product name (`A1 mini`, `A1`, ...).
    pub product_name: String,
    /// Nozzle diameter in mm.
    pub nozzle_diameter: Option<f64>,
    /// `I3` (bed slinger) or `CoreXY`.
    pub structure: Option<String>,
    /// LAN access code. Secret: not serialized.
    #[serde(skip_serializing, default)]
    pub access_code: String,
}

impl BoundDevice {
    /// The model, from the serial prefix or the cloud model id.
    pub fn model(&self) -> Option<&'static PrinterModel> {
        PrinterModel::from_serial(&self.dev_id).or_else(|| PrinterModel::from_name(&self.model_id))
    }
}

/// Query for [`Cloud::tasks`].
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TaskQuery {
    /// Only tasks of this printer.
    pub device_id: Option<String>,
    /// Page size (official app: 5–20).
    pub limit: Option<u32>,
    /// Offset.
    pub offset: Option<u32>,
}

/// One print-history entry (`GET /v1/user-service/my/tasks`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CloudTask {
    /// Task id.
    pub id: i64,
    /// Job title (usually `<project>_plate_<n>`).
    pub title: String,
    /// Thumbnail URL (presigned, valid ~30 min).
    pub cover: String,
    /// 1 created, 2 finished, 3 failed/cancelled, 4 printing (observed).
    pub status: i64,
    /// Printer serial.
    pub device_id: String,
    /// Printer name.
    pub device_name: String,
    /// Printer model (`A1`).
    pub device_model: String,
    /// Start time (RFC 3339).
    pub start_time: String,
    /// End time (RFC 3339).
    pub end_time: String,
    /// Estimated duration in seconds.
    pub cost_time: i64,
    /// Filament weight in grams.
    pub weight: f64,
    /// Filament length in mm.
    pub length: i64,
    /// Plate index.
    pub plate_index: i64,
    /// Bed type.
    pub bed_type: String,
    /// `cloud_file` / `lan_file` / ...
    pub mode: String,
    /// Cloud model id (`US…`).
    pub model_id: String,
    /// Profile id.
    pub profile_id: i64,
    /// MakerWorld design id (0 if none).
    pub design_id: i64,
    /// Full entry as returned by the server.
    pub raw: Value,
}

/// A page of print history.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TaskPage {
    /// Total number of tasks on the account.
    pub total: i64,
    /// This page.
    pub tasks: Vec<CloudTask>,
}

/// A logged-in Bambu cloud client.
#[derive(Clone, Debug)]
pub struct Cloud {
    http: reqwest::Client,
    session: Session,
    endpoints: Endpoints,
    identity: ClientIdentity,
}

/// Path of the saved session: `app_data()/auth.json`.
pub fn auth_path() -> PathBuf {
    bambu_core::paths::app_data().join("auth.json")
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

fn build_http() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .connect_timeout(Duration::from_secs(15))
        .build()
        .expect("reqwest client")
}

/// Write `bytes` to `path` with 0600 permissions (atomic rename).
pub(crate) fn write_secret_file(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Parsed body of `POST /v1/user-service/user/login`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoginResponse {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    expires_in: Option<i64>,
    #[serde(default)]
    login_type: String,
    #[serde(default)]
    tfa_key: String,
}

impl Cloud {
    // ----- construction / session -------------------------------------------------------

    /// Wrap an existing session (no network).
    pub fn from_session(session: Session) -> Cloud {
        let endpoints = session.region.endpoints();
        Cloud { http: build_http(), session, endpoints, identity: ClientIdentity::default() }
    }

    /// Build a client from a bare access token (e.g. copied from another client).
    pub fn from_token(region: Region, access_token: impl Into<String>) -> Cloud {
        Cloud::from_session(Session { region, access_token: access_token.into(), ..Default::default() })
    }

    /// Load the saved session from `app_data()/auth.json`, if any.
    pub fn load_saved() -> Option<Cloud> {
        let text = std::fs::read_to_string(auth_path()).ok()?;
        let session: Session = serde_json::from_str(&text).ok()?;
        if session.access_token.is_empty() {
            return None;
        }
        Some(Cloud::from_session(session))
    }

    /// Persist the session to `app_data()/auth.json` (0600).
    pub fn save(&mut self) -> Result<()> {
        if self.session.device_id.is_none() {
            self.session.device_id = Some(uuid::Uuid::new_v4().to_string());
        }
        self.session.saved_at = Some(now_secs());
        let bytes = serde_json::to_vec_pretty(&self.session)?;
        write_secret_file(&auth_path(), &bytes)
    }

    /// Delete the saved session file (local logout; see also [`Cloud::logout`]).
    pub fn forget_saved() -> Result<()> {
        match std::fs::remove_file(auth_path()) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Use other endpoints (tests, staging).
    pub fn with_endpoints(mut self, endpoints: Endpoints) -> Cloud {
        self.endpoints = endpoints;
        self
    }

    /// Use another client identity.
    pub fn with_identity(mut self, identity: ClientIdentity) -> Cloud {
        self.identity = identity;
        self
    }

    /// The session (contains secrets).
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The endpoints in use.
    pub fn endpoints(&self) -> &Endpoints {
        &self.endpoints
    }

    /// Bearer token (for the cloud MQTT password).
    pub fn access_token(&self) -> &str {
        &self.session.access_token
    }

    /// Non-secret session summary.
    pub fn session_info(&self) -> SessionInfo {
        SessionInfo {
            region: self.session.region,
            uid: self.session.uid,
            name: self.session.name.clone(),
            expires_at: self.session.expires_at,
            expired: self.session.expires_at.is_some_and(|t| t <= now_secs()),
        }
    }

    // ----- HTTP plumbing ------------------------------------------------------------------

    fn headers(&self, req: reqwest::RequestBuilder, auth: bool) -> reqwest::RequestBuilder {
        let id = &self.identity;
        let mut r = req
            .header("User-Agent", &id.user_agent)
            .header("X-BBL-Client-Name", &id.client_name)
            .header("X-BBL-Client-Type", &id.client_type)
            .header("X-BBL-Client-Version", &id.client_version)
            .header("X-BBL-Agent-Version", &id.agent_version)
            .header("X-BBL-Agent-OS-Type", &id.os_type)
            .header("X-BBL-OS-Type", &id.os_type)
            .header("X-BBL-Language", &id.language)
            .header("accept", "application/json");
        if !id.os_version.is_empty() {
            r = r.header("X-BBL-OS-Version", &id.os_version);
        }
        if let Some(dev) = &self.session.device_id {
            r = r.header("X-BBL-Device-ID", dev);
        }
        if auth && !self.session.access_token.is_empty() {
            r = r.bearer_auth(&self.session.access_token);
        }
        r
    }

    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}{}", self.endpoints.api, path)
    }

    /// Send a request and decode the JSON body, mapping HTTP and envelope errors.
    pub(crate) async fn send_json(&self, req: reqwest::RequestBuilder, auth: bool) -> Result<Value> {
        let resp = self.headers(req, auth).send().await?;
        decode_response(resp).await
    }

    /// `GET <api><path>` with auth.
    pub async fn get(&self, path: &str) -> Result<Value> {
        self.send_json(self.http.get(self.url(path)), true).await
    }

    /// `POST <api><path>` with a JSON body and auth.
    pub async fn post(&self, path: &str, body: &Value) -> Result<Value> {
        self.send_json(self.http.post(self.url(path)).json(body), true).await
    }

    /// `PUT <api><path>` with a JSON body and auth.
    pub async fn put(&self, path: &str, body: &Value) -> Result<Value> {
        self.send_json(self.http.put(self.url(path)).json(body), true).await
    }

    /// `PATCH <api><path>` with a JSON body and auth.
    pub async fn patch(&self, path: &str, body: &Value) -> Result<Value> {
        self.send_json(self.http.patch(self.url(path)).json(body), true).await
    }

    pub(crate) fn http(&self) -> &reqwest::Client {
        &self.http
    }

    // ----- login --------------------------------------------------------------------------

    fn anonymous(endpoints: Endpoints, region: Region) -> Cloud {
        Cloud {
            http: build_http(),
            session: Session { region, device_id: Some(uuid::Uuid::new_v4().to_string()), ..Default::default() },
            endpoints,
            identity: ClientIdentity::default(),
        }
    }

    async fn finish_login(mut self, account: Option<&str>, lr: LoginResponse, save: bool) -> Result<LoginStep> {
        if lr.access_token.is_empty() {
            return match lr.login_type.as_str() {
                "verifyCode" => Ok(LoginStep::NeedVerifyCode),
                "tfa" => Ok(LoginStep::NeedTfa { tfa_key: lr.tfa_key }),
                other => Err(Error::Auth(format!("login returned no token (loginType {other:?})"))),
            };
        }
        self.session.access_token = lr.access_token;
        self.session.refresh_token = (!lr.refresh_token.is_empty()).then_some(lr.refresh_token);
        self.session.expires_at = lr.expires_in.map(|s| now_secs() + s);
        self.session.account = account.map(str::to_string);
        if let Ok(p) = self.profile().await {
            self.session.uid = Some(p.uid);
            self.session.name = Some(p.name);
        }
        if save {
            self.save()?;
        }
        Ok(LoginStep::Done(self))
    }

    /// Step 1: log in with account (e-mail/phone) and password. Saves the session on success.
    pub async fn login_password(region: Region, account: &str, password: &str) -> Result<LoginStep> {
        Self::login_password_at(region.endpoints(), region, account, password, true).await
    }

    /// [`Cloud::login_password`] against explicit endpoints; `save` controls persisting.
    pub async fn login_password_at(
        endpoints: Endpoints,
        region: Region,
        account: &str,
        password: &str,
        save: bool,
    ) -> Result<LoginStep> {
        let c = Cloud::anonymous(endpoints, region);
        let body = json!({"account": account, "password": password, "apiError": ""});
        let v = c.send_json(c.http.post(c.url("/v1/user-service/user/login")).json(&body), false).await?;
        let lr: LoginResponse = serde_json::from_value(v)?;
        c.finish_login(Some(account), lr, save).await
    }

    /// Ask the cloud to e-mail a login code (`POST /v1/user-service/user/sendemail/code`).
    pub async fn send_email_code(region: Region, email: &str) -> Result<()> {
        Self::send_email_code_at(region.endpoints(), region, email).await
    }

    /// [`Cloud::send_email_code`] against explicit endpoints.
    pub async fn send_email_code_at(endpoints: Endpoints, region: Region, email: &str) -> Result<()> {
        let c = Cloud::anonymous(endpoints, region);
        let body = json!({"email": email, "type": "codeLogin"});
        c.send_json(c.http.post(c.url("/v1/user-service/user/sendemail/code")).json(&body), false).await?;
        Ok(())
    }

    /// Ask the cloud to text a login code (China accounts with a phone number).
    pub async fn send_sms_code(region: Region, phone: &str) -> Result<()> {
        let c = Cloud::anonymous(region.endpoints(), region);
        let body = json!({"phone": phone, "type": "codeLogin"});
        c.send_json(c.http.post(c.url("/v1/user-service/user/sendsmscode")).json(&body), false).await?;
        Ok(())
    }

    /// Step 2 (code login): log in with the e-mailed/texted code. Saves the session.
    pub async fn login_code(region: Region, account: &str, code: &str) -> Result<LoginStep> {
        Self::login_code_at(region.endpoints(), region, account, code, true).await
    }

    /// [`Cloud::login_code`] against explicit endpoints.
    pub async fn login_code_at(
        endpoints: Endpoints,
        region: Region,
        account: &str,
        code: &str,
        save: bool,
    ) -> Result<LoginStep> {
        let c = Cloud::anonymous(endpoints, region);
        let body = json!({"account": account, "code": code});
        let v = c.send_json(c.http.post(c.url("/v1/user-service/user/login")).json(&body), false).await;
        let v = match v {
            Err(Error::Api { status: 400, message }) => {
                // ha-bambulab: code 1 = expired, 2 = wrong.
                return Err(Error::Auth(format!("verification code rejected: {message}")));
            }
            other => other?,
        };
        let lr: LoginResponse = serde_json::from_value(v)?;
        c.finish_login(Some(account), lr, save).await
    }

    /// Step 2 (TFA): complete a login that answered [`LoginStep::NeedTfa`]. Uses the website
    /// flow (`GET <web>/api/csrf`, then `POST <web>/api/sign-in/tfa`; the token comes back in a
    /// `token` cookie). Saves the session.
    pub async fn login_tfa(region: Region, tfa_key: &str, code: &str) -> Result<LoginStep> {
        Self::login_tfa_at(region.endpoints(), region, tfa_key, code, true).await
    }

    /// [`Cloud::login_tfa`] against explicit endpoints.
    pub async fn login_tfa_at(
        endpoints: Endpoints,
        region: Region,
        tfa_key: &str,
        code: &str,
        save: bool,
    ) -> Result<LoginStep> {
        let c = Cloud::anonymous(endpoints, region);
        let csrf_resp = c.headers(c.http.get(format!("{}/api/csrf", c.endpoints.web)), false).send().await?;
        let csrf = cookie_value(csrf_resp.headers(), "bbl_csrf_token")
            .ok_or_else(|| Error::Auth(format!("no CSRF cookie (HTTP {})", csrf_resp.status())))?;
        let resp = c
            .headers(c.http.post(format!("{}/api/sign-in/tfa", c.endpoints.web)), false)
            .header("x-bbl-csrf-token", &csrf)
            .header("Cookie", format!("bbl_csrf_token={csrf}"))
            .json(&json!({"tfaKey": tfa_key, "tfaCode": code}))
            .send()
            .await?;
        let status = resp.status();
        let token = cookie_value(resp.headers(), "token");
        let body = resp.text().await.unwrap_or_default();
        let Some(token) = token.filter(|_| status.is_success()) else {
            return Err(Error::Auth(format!("TFA rejected (HTTP {status}): {}", excerpt(&body))));
        };
        let lr = LoginResponse { access_token: token, ..Default::default() };
        c.finish_login(None, lr, save).await
    }

    /// Try to refresh the token (`POST /v1/user-service/user/refreshtoken`). Community reports
    /// say this endpoint mostly answers 401 nowadays; callers should fall back to a new login.
    pub async fn refresh(&mut self) -> Result<()> {
        let rt = self.session.refresh_token.clone().unwrap_or_else(|| self.session.access_token.clone());
        let v = self.post("/v1/user-service/user/refreshtoken", &json!({"refreshToken": rt})).await?;
        let lr: LoginResponse = serde_json::from_value(v)?;
        if lr.access_token.is_empty() {
            return Err(Error::Auth("refresh returned no token".into()));
        }
        self.session.access_token = lr.access_token;
        if !lr.refresh_token.is_empty() {
            self.session.refresh_token = Some(lr.refresh_token);
        }
        self.session.expires_at = lr.expires_in.map(|s| now_secs() + s);
        self.save()
    }

    /// Log out on the server (`POST /v1/user-service/my/logout`) and delete the saved session.
    pub async fn logout(self) -> Result<()> {
        let _ = self.post("/v1/user-service/my/logout", &json!({"refreshtoken": ""})).await;
        Cloud::forget_saved()
    }

    // ----- account / devices / history -----------------------------------------------------

    /// User profile (`GET /v1/user-service/my/profile`).
    pub async fn profile(&self) -> Result<UserProfile> {
        let v = self.get("/v1/user-service/my/profile").await?;
        Ok(UserProfile {
            uid: v.get("uid").and_then(as_i64).unwrap_or(0) as u64,
            name: v.get("name").and_then(as_string).unwrap_or_default(),
            avatar: v.get("avatar").and_then(as_string).unwrap_or_default(),
            product_models: v
                .get("productModels")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(as_string).collect())
                .unwrap_or_default(),
        })
    }

    /// The numeric user id (cached in the session; fetched from the profile if missing).
    pub async fn uid(&mut self) -> Result<u64> {
        if let Some(uid) = self.session.uid {
            return Ok(uid);
        }
        let p = self.profile().await?;
        self.session.uid = Some(p.uid);
        self.session.name = Some(p.name);
        let _ = self.save();
        Ok(p.uid)
    }

    /// Printers bound to the account (`GET /v1/iot-service/api/user/bind`).
    pub async fn devices(&self) -> Result<Vec<BoundDevice>> {
        let v = self.get("/v1/iot-service/api/user/bind").await?;
        Ok(parse_devices(&v))
    }

    /// Current cloud print snapshot of every printer (`GET /v1/iot-service/api/user/print?force=true`).
    pub async fn print_status(&self) -> Result<Value> {
        self.get("/v1/iot-service/api/user/print?force=true").await
    }

    /// Firmware versions and available updates of one printer.
    pub async fn firmware(&self, dev_id: &str) -> Result<Value> {
        self.get(&format!("/v1/iot-service/api/user/device/version?dev_id={}", enc(dev_id))).await
    }

    /// Print history (`GET /v1/user-service/my/tasks`), newest first.
    pub async fn tasks(&self, q: &TaskQuery) -> Result<TaskPage> {
        let mut path = format!(
            "/v1/user-service/my/tasks?limit={}&offset={}",
            q.limit.unwrap_or(20),
            q.offset.unwrap_or(0)
        );
        if let Some(d) = &q.device_id {
            path.push_str(&format!("&deviceId={}", enc(d)));
        }
        let v = self.get(&path).await?;
        Ok(TaskPage {
            total: v.get("total").and_then(as_i64).unwrap_or(0),
            tasks: v.get("hits").and_then(Value::as_array).map(|a| a.iter().map(parse_task).collect()).unwrap_or_default(),
        })
    }

    /// One print-history entry (`GET /v1/user-service/my/task/<id>`).
    pub async fn task(&self, id: i64) -> Result<CloudTask> {
        Ok(parse_task(&self.get(&format!("/v1/user-service/my/task/{id}")).await?))
    }

    /// The user's cloud presets catalogue (`GET /v1/iot-service/api/slicer/setting`):
    /// `{print|printer|filament: {public: [], private: [{setting_id, name, version, base_id, update_time}]}}`.
    pub async fn presets(&self, slicer_version: &str) -> Result<Value> {
        self.get(&format!("/v1/iot-service/api/slicer/setting?version={}&public=false", enc(slicer_version))).await
    }

    /// One cloud preset with its settings (`GET /v1/iot-service/api/slicer/setting/<id>`).
    pub async fn preset(&self, setting_id: &str) -> Result<Value> {
        self.get(&format!("/v1/iot-service/api/slicer/setting/{}", enc(setting_id))).await
    }

    /// HMS / error text database for a serial prefix (`https://e.bambulab.com/query.php`,
    /// public). Returns the raw `{result, ver, data: {device_error, device_hms}}` document.
    pub async fn hms_database(&self, serial_prefix: &str, lang: &str) -> Result<Value> {
        let url = format!("https://e.bambulab.com/query.php?lang={}&d={}", enc(lang), enc(serial_prefix));
        self.send_json(self.http.get(url), false).await
    }
}

pub(crate) fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

fn excerpt(s: &str) -> String {
    let s = s.trim();
    if s.len() > 300 { format!("{}…", &s[..s.char_indices().nth(300).map(|x| x.0).unwrap_or(s.len())]) } else { s.to_string() }
}

fn cookie_value(headers: &reqwest::header::HeaderMap, name: &str) -> Option<String> {
    headers.get_all(reqwest::header::SET_COOKIE).iter().find_map(|h| {
        let s = h.to_str().ok()?;
        let first = s.split(';').next()?.trim();
        let (k, v) = first.split_once('=')?;
        (k == name && !v.is_empty()).then(|| v.to_string())
    })
}

/// Map an HTTP response to JSON or an error. Bambu answers errors as
/// `{"code": <int>, "error": "<text>", "message": ...}` with a 4xx status, or (for some
/// iot-service routes) HTTP 200 with a non-null integer `code` and an `error` string.
pub(crate) async fn decode_response(resp: reqwest::Response) -> Result<Value> {
    let status = resp.status();
    let text = resp.text().await?;
    let v: Value = if text.trim().is_empty() { Value::Null } else { serde_json::from_str(&text).unwrap_or(Value::String(text.clone())) };
    let msg = || {
        v.get("error")
            .and_then(as_string)
            .filter(|s| !s.is_empty())
            .or_else(|| v.get("message").and_then(as_string))
            .unwrap_or_else(|| excerpt(&text))
    };
    if status.as_u16() == 401 {
        return Err(Error::Auth(format!("token rejected (HTTP 401): {}", msg())));
    }
    if !status.is_success() {
        return Err(Error::Api { status: status.as_u16(), message: msg() });
    }
    if let (Some(code), Some(err)) = (v.get("code").and_then(as_i64), v.get("error").and_then(as_string))
        && code != 0
        && !err.is_empty()
    {
        return Err(Error::Api { status: status.as_u16(), message: format!("{err} (code {code})") });
    }
    Ok(v)
}

fn parse_devices(v: &Value) -> Vec<BoundDevice> {
    v.get("devices")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|d| BoundDevice {
                    dev_id: d.get("dev_id").and_then(as_string).unwrap_or_default(),
                    name: d.get("name").or(d.get("dev_name")).and_then(as_string).unwrap_or_default(),
                    online: d.get("online").or(d.get("dev_online")).and_then(as_bool).unwrap_or(false),
                    print_status: d.get("print_status").and_then(as_string).unwrap_or_default(),
                    print_job: d.get("print_job").and_then(as_i64),
                    model_id: d.get("dev_model_name").and_then(as_string).unwrap_or_default(),
                    product_name: d.get("dev_product_name").and_then(as_string).unwrap_or_default(),
                    nozzle_diameter: d.get("nozzle_diameter").and_then(crate::json::as_f64),
                    structure: d.get("dev_structure").and_then(as_string),
                    access_code: d.get("dev_access_code").and_then(as_string).unwrap_or_default().trim().to_string(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_task(t: &Value) -> CloudTask {
    let s = |k: &str| t.get(k).and_then(as_string).unwrap_or_default();
    let i = |k: &str| t.get(k).and_then(as_i64).unwrap_or(0);
    CloudTask {
        id: i("id"),
        title: s("title"),
        cover: s("cover"),
        status: i("status"),
        device_id: s("deviceId"),
        device_name: s("deviceName"),
        device_model: s("deviceModel"),
        start_time: s("startTime"),
        end_time: s("endTime"),
        cost_time: i("costTime"),
        weight: t.get("weight").and_then(crate::json::as_f64).unwrap_or(0.0),
        length: i("length"),
        plate_index: i("plateIndex"),
        bed_type: s("bedType"),
        mode: s("mode"),
        model_id: s("modelId"),
        profile_id: i("profileId"),
        design_id: i("designId"),
        raw: t.clone(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A recorded request to the mock server.
    #[derive(Clone, Debug)]
    pub struct Seen {
        pub method: String,
        pub path: String,
        pub headers: Vec<(String, String)>,
        pub body: String,
    }

    /// Tiny HTTP/1.1 mock: `route(method, path) -> (status, extra headers, body)`.
    pub async fn mock_server(
        route: impl Fn(&str, &str, &str) -> (u16, Vec<(String, String)>, String) + Send + Sync + 'static,
    ) -> (String, Arc<Mutex<Vec<Seen>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        let route = Arc::new(route);
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else { return };
                let seen = seen2.clone();
                let route = route.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 8192];
                    loop {
                        let n = sock.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        let Some(hend) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                        let head = String::from_utf8_lossy(&buf[..hend]).to_string();
                        let clen = head
                            .lines()
                            .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                            .unwrap_or(0);
                        if buf.len() < hend + 4 + clen {
                            continue;
                        }
                        let body = String::from_utf8_lossy(&buf[hend + 4..hend + 4 + clen]).to_string();
                        let mut lines = head.lines();
                        let first = lines.next().unwrap_or("");
                        let mut parts = first.split(' ');
                        let method = parts.next().unwrap_or("").to_string();
                        let path = parts.next().unwrap_or("").to_string();
                        let headers = lines
                            .filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())))
                            .collect();
                        let (status, extra, rbody) = route(&method, &path, &body);
                        seen.lock().unwrap().push(Seen { method, path, headers, body });
                        let mut resp = format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n", rbody.len());
                        for (k, v) in extra {
                            resp.push_str(&format!("{k}: {v}\r\n"));
                        }
                        resp.push_str("\r\n");
                        resp.push_str(&rbody);
                        let _ = sock.write_all(resp.as_bytes()).await;
                        return;
                    }
                });
            }
        });
        (format!("http://{addr}"), seen)
    }

    pub fn eps(base: &str) -> Endpoints {
        Endpoints { api: base.to_string(), web: base.to_string(), mqtt_host: "localhost".into() }
    }

    const PROFILE: &str = r#"{"uid":42,"uidStr":"42","name":"tester","avatar":"https://a/b.png","productModels":["A1"]}"#;

    #[tokio::test]
    async fn password_login_paths() {
        let (base, seen) = mock_server(|m, p, body| match (m, p) {
            ("POST", "/v1/user-service/user/login") if body.contains("\"good\"") => {
                (200, vec![], r#"{"accessToken":"TOKEN1","refreshToken":"TOKEN1","expiresIn":7776000,"loginType":""}"#.into())
            }
            ("POST", "/v1/user-service/user/login") if body.contains("\"needcode\"") => {
                (200, vec![], r#"{"accessToken":"","loginType":"verifyCode"}"#.into())
            }
            ("POST", "/v1/user-service/user/login") if body.contains("\"needtfa\"") => {
                (200, vec![], r#"{"accessToken":"","loginType":"tfa","tfaKey":"K1"}"#.into())
            }
            ("POST", "/v1/user-service/user/login") => (400, vec![], r#"{"code":1,"error":"Incorrect password"}"#.into()),
            ("GET", "/v1/user-service/my/profile") => (200, vec![], PROFILE.into()),
            _ => (404, vec![], "{}".into()),
        })
        .await;
        let step = Cloud::login_password_at(eps(&base), Region::Global, "a@b.c", "good", false).await.unwrap();
        let LoginStep::Done(c) = step else { panic!("{step:?}") };
        assert_eq!(c.access_token(), "TOKEN1");
        assert_eq!(c.session().uid, Some(42));
        assert!(c.session().expires_at.unwrap() > now_secs());
        let s = seen.lock().unwrap().clone();
        assert!(s[0].body.contains("\"account\":\"a@b.c\""));
        assert!(s[0].headers.iter().any(|(k, v)| k == "x-bbl-client-name" && v == "BambuStudio"));
        assert!(s[1].headers.iter().any(|(k, v)| k == "authorization" && v == "Bearer TOKEN1"));

        assert!(matches!(
            Cloud::login_password_at(eps(&base), Region::Global, "a", "needcode", false).await.unwrap(),
            LoginStep::NeedVerifyCode
        ));
        match Cloud::login_password_at(eps(&base), Region::Global, "a", "needtfa", false).await.unwrap() {
            LoginStep::NeedTfa { tfa_key } => assert_eq!(tfa_key, "K1"),
            other => panic!("{other:?}"),
        }
        let err = Cloud::login_password_at(eps(&base), Region::Global, "a", "bad", false).await.unwrap_err();
        assert!(matches!(err, Error::Api { status: 400, .. }), "{err:?}");
    }

    #[tokio::test]
    async fn code_and_tfa_login() {
        let (base, seen) = mock_server(|m, p, body| match (m, p) {
            ("POST", "/v1/user-service/user/sendemail/code") => (200, vec![], "".into()),
            ("POST", "/v1/user-service/user/login") if body.contains("\"code\":\"123456\"") => {
                (200, vec![], r#"{"accessToken":"TOKEN2","loginType":""}"#.into())
            }
            ("POST", "/v1/user-service/user/login") => (400, vec![], r#"{"code":2,"error":"code incorrect"}"#.into()),
            ("GET", "/api/csrf") => (204, vec![("Set-Cookie".into(), "bbl_csrf_token=CSRF9; Path=/".into())], "".into()),
            ("POST", "/api/sign-in/tfa") if body.contains("\"tfaCode\":\"654321\"") => {
                (200, vec![("Set-Cookie".into(), "token=TOKEN3; Path=/; HttpOnly".into())], "{}".into())
            }
            ("POST", "/api/sign-in/tfa") => (400, vec![], r#"{"error":"Incorrect code"}"#.into()),
            ("GET", "/v1/user-service/my/profile") => (200, vec![], PROFILE.into()),
            _ => (404, vec![], "{}".into()),
        })
        .await;
        Cloud::send_email_code_at(eps(&base), Region::Global, "a@b.c").await.unwrap();
        let LoginStep::Done(c) = Cloud::login_code_at(eps(&base), Region::Global, "a@b.c", "123456", false).await.unwrap()
        else {
            panic!()
        };
        assert_eq!(c.access_token(), "TOKEN2");
        assert!(matches!(
            Cloud::login_code_at(eps(&base), Region::Global, "a@b.c", "000000", false).await,
            Err(Error::Auth(_))
        ));
        let LoginStep::Done(c) = Cloud::login_tfa_at(eps(&base), Region::Global, "K1", "654321", false).await.unwrap() else {
            panic!()
        };
        assert_eq!(c.access_token(), "TOKEN3");
        assert!(Cloud::login_tfa_at(eps(&base), Region::Global, "K1", "111111", false).await.is_err());
        let s = seen.lock().unwrap().clone();
        let tfa = s.iter().find(|r| r.path == "/api/sign-in/tfa").unwrap();
        assert!(tfa.headers.iter().any(|(k, v)| k == "x-bbl-csrf-token" && v == "CSRF9"));
        assert!(s.iter().any(|r| r.path == "/v1/user-service/user/sendemail/code" && r.body.contains("codeLogin")));
    }

    #[tokio::test]
    async fn devices_and_tasks_parse() {
        let (base, _) = mock_server(|_, p, _| {
            if p.starts_with("/v1/iot-service/api/user/bind") {
                (200, vec![], r#"{"message":"success","code":null,"error":null,"devices":[{"dev_id":"0300AAAAAAAAAAA","name":"mini","online":true,"print_status":"SUCCESS","print_job":1,"dev_model_name":"N1","dev_product_name":"A1 mini","dev_access_code":"12345678\n","nozzle_diameter":0.4,"dev_structure":"I3"}]}"#.into())
            } else if p.starts_with("/v1/user-service/my/tasks") {
                (200, vec![], r#"{"total":1,"hits":[{"id":7,"title":"x_plate_1","status":2,"deviceId":"0300AAAAAAAAAAA","weight":25.5,"plateIndex":1,"profileId":99}]}"#.into())
            } else if p.starts_with("/v1/iot-service/api/user/device/version") {
                (200, vec![], r#"{"message":"forbidden","code":8,"error":"The specified resource is forbidden."}"#.into())
            } else {
                (404, vec![], "{}".into())
            }
        })
        .await;
        let c = Cloud::from_token(Region::Global, "T").with_endpoints(eps(&base));
        let d = c.devices().await.unwrap();
        assert_eq!(d[0].access_code, "12345678");
        assert_eq!(d[0].model().unwrap().product, "A1 mini");
        assert!(!serde_json::to_string(&d[0]).unwrap().contains("12345678"), "access code must not serialize");
        let t = c.tasks(&TaskQuery { device_id: Some("0300AAAAAAAAAAA".into()), ..Default::default() }).await.unwrap();
        assert_eq!((t.total, t.tasks[0].id, t.tasks[0].weight), (1, 7, 25.5));
        assert!(matches!(c.firmware("x").await, Err(Error::Api { .. })));
    }

    #[test]
    fn session_roundtrip_ignores_unknown_fields() {
        let s: Session = serde_json::from_str(r#"{"access_token":"abc","region":"global","source":"x","captured_at":1}"#).unwrap();
        assert_eq!(s.access_token, "abc");
        assert_eq!(s.region, Region::Global);
        assert_eq!(Region::from_app_region("China"), Region::China);
        assert_eq!(Region::from_app_region("North America"), Region::Global);
    }
}
