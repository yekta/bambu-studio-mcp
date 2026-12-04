//! Cloud printing: uploading a sliced `.gcode.3mf` to Bambu's cloud storage and dispatching it.
//!
//! The official flow (plugin `start_print`, Studio 02.09.02.62; request shapes from the
//! open-bamboo-networking MITM research, steps 1–6 verified live by this crate):
//!
//! 1. `POST /v1/iot-service/api/user/project` `{"name"}` → `project_id`, `model_id`,
//!    `profile_id`, presigned `upload_url` + `upload_ticket` (for the small config 3MF).
//! 2. `PUT <upload_url>` the config 3MF (**no `Content-Type`**: the presigned signature covers
//!    an empty one).
//! 3. `PUT /v1/iot-service/api/user/notification` `{"upload":{"origin_file_name","ticket"}}`,
//!    then poll `GET …/notification?action=upload&ticket=…` until `message == "success"`.
//! 4. `GET /v1/iot-service/api/user/upload?models=<model_id>_<profile_id>_<plate>.3mf` →
//!    `urls[0].url`, presigned PUT for the full print file; `PUT` it.
//! 5. `PATCH /v1/iot-service/api/user/project/<pid>`
//!    `{"profile_id","profile_print_3mf":[{"md5":<UPPERCASE md5>,"plate_idx","url"}]}`.
//! 6. `POST /v1/user-service/my/task` (camelCase body, [`task_body`]) → the **cloud** publishes a
//!    signed `project_file` to the printer. On printers with Authorization Control (A1/A1 mini
//!    firmware ≥ 01.05, all current firmware) the cloud requires app proof-of-possession headers
//!    (`x-bbl-app-certification-id`, `x-bbl-device-security-sign`) made with Bambu's app private
//!    key, which only the official plugin holds; the plugin withholds a valid one from
//!    self-built hosts (`verify_result -104`). See `docs/net.md` "Cloud printing".
//!
//! Path 2 (no `/my/task`): after steps 1–5 the model is on S3; an app-signed `print.project_file`
//! with an encrypted `url_enc` pointing at a presigned download URL can be sent over the cloud
//! MQTT session by the official plugin (which signs for self-built hosts). [`project_file_command`]
//! builds that payload; [`encrypt_field`] produces `url_enc` from the printer's device certificate.

use std::path::{Path, PathBuf};
use std::time::Duration;

use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::cloud::{Cloud, enc};
use crate::json::as_string;
use crate::{Error, Result};

/// What to print and how (mirrors the `PrintParams` fields the official app fills in).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CloudPrintRequest {
    /// Target printer serial.
    pub device_id: String,
    /// The sliced `.gcode.3mf`.
    pub file: PathBuf,
    /// Small config-only 3MF for the print-history thumbnail; the full file is used if `None`.
    #[serde(default)]
    pub config_file: Option<PathBuf>,
    /// Task title (Studio: project name, max 100 chars).
    pub title: String,
    /// 1-based plate index inside the 3MF.
    #[serde(default = "one")]
    pub plate_index: u32,
    /// Bed type string (`textured_plate`, `cool_plate`, `hot_plate`, `engineering_plate`, `auto`).
    #[serde(default = "auto_bed")]
    pub bed_type: String,
    /// Use the AMS.
    #[serde(default)]
    pub use_ams: bool,
    /// `ams_mapping` (Studio v0 format: per project filament, global tray id or -1).
    #[serde(default)]
    pub ams_mapping: Option<Vec<i32>>,
    /// `ams_mapping2`: per project filament `(ams_id, slot_id)`; `(255, 255)` = unmapped/external.
    #[serde(default)]
    pub ams_mapping2: Option<Vec<AmsSlot>>,
    /// Per-filament detail for print history (`amsDetailMapping`).
    #[serde(default)]
    pub ams_detail_mapping: Vec<AmsDetail>,
    /// Record a timelapse.
    #[serde(default)]
    pub timelapse: bool,
    /// Bed leveling (legacy bool).
    #[serde(default = "yes")]
    pub bed_leveling: bool,
    /// Flow calibration (legacy bool).
    #[serde(default)]
    pub flow_cali: bool,
    /// Vibration calibration.
    #[serde(default)]
    pub vibration_cali: bool,
    /// First-layer inspection.
    #[serde(default)]
    pub layer_inspect: bool,
    /// Tri-state auto bed leveling: 0 off, 1 on, 2 auto.
    #[serde(default = "two")]
    pub auto_bed_leveling: u8,
    /// Tri-state flow calibration: 0 off, 1 on, 2 auto.
    #[serde(default = "two")]
    pub auto_flow_cali: u8,
    /// Tri-state nozzle offset calibration: 0 off, 1 on, 2 auto.
    #[serde(default = "two")]
    pub auto_offset_cali: u8,
}

fn one() -> u32 {
    1
}
fn two() -> u8 {
    2
}
fn yes() -> bool {
    true
}
fn auto_bed() -> String {
    "auto".into()
}

/// An `(ams_id, slot_id)` pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmsSlot {
    /// AMS unit id (0–3, 128+ for AMS HT, 254/255 external).
    pub ams_id: i32,
    /// Slot within the unit.
    pub slot_id: i32,
}

/// One `amsDetailMapping` entry (print-history colours/materials).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AmsDetail {
    /// Global tray id, -1 if unmapped.
    pub ams: i32,
    /// Filament preset id (`GFA00`).
    pub filament_id: String,
    /// Material (`PLA`).
    pub filament_type: String,
    /// 0 right/main nozzle, 1 left.
    pub nozzle_id: i32,
    /// Colour in the project, `#RRGGBBAA`.
    pub source_color: String,
    /// Colour of the mapped tray, `#RRGGBBAA`.
    pub target_color: String,
}

/// A project created on the cloud (step 1).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProjectTicket {
    /// Project id.
    pub project_id: String,
    /// Cloud model id (`US…`).
    pub model_id: String,
    /// Profile id.
    pub profile_id: String,
    /// Presigned PUT for the config 3MF (secret-ish, short-lived).
    #[serde(skip_serializing)]
    pub upload_url: String,
    /// Upload ticket for the notification endpoint.
    #[serde(skip_serializing)]
    pub upload_ticket: String,
}

/// Result of [`Cloud::upload_print`]: everything up to (not including) dispatch.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UploadedPrint {
    /// The cloud project.
    pub project: ProjectTicket,
    /// Uppercase hex MD5 of the print file.
    pub md5: String,
    /// Size of the print file in bytes.
    pub size: u64,
    /// Object URL registered on the project (presigned PUT URL with its query stripped).
    pub object_url: String,
    /// The full presigned URL registered with `PATCH` (what the cloud dispatches). Not serialized.
    #[serde(skip_serializing)]
    pub registered_url: String,
    /// Plate index.
    pub plate_index: u32,
}

/// Result of `POST /my/task`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TaskCreated {
    /// New cloud task id.
    pub task_id: String,
    /// Full response.
    pub raw: Value,
}

/// App proof-of-possession headers for `/my/task` (only producible by the official plugin
/// for a host it verifies).
#[derive(Clone, Debug)]
pub struct PopHeaders {
    /// `x-bbl-app-certification-id` (`<issuer>:<serial hex>`).
    pub certification_id: String,
    /// `x-bbl-device-security-sign`.
    pub security_sign: String,
    /// `X-BBL-Executable-info` as the plugin computed it.
    pub executable_info: Option<String>,
}

/// Progress report from the upload pipeline: `(stage, percent)`.
pub type Progress<'a> = &'a (dyn Fn(UploadStage, u8) + Send + Sync);

/// Pipeline stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UploadStage {
    /// Creating the cloud project.
    CreateProject,
    /// Uploading the config 3MF.
    UploadConfig,
    /// Waiting for the cloud to process the config upload.
    WaitConfig,
    /// Uploading the print file.
    UploadFile,
    /// Registering the file on the project.
    Register,
    /// Done.
    Done,
}

/// Uppercase hex MD5 of a file.
pub fn file_md5_upper(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).map_err(|e| Error::Io(format!("{}: {e}", path.display())))?;
    Ok(md5_upper(&bytes))
}

fn md5_upper(bytes: &[u8]) -> String {
    let mut h = Md5::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02X}")).collect()
}

impl Cloud {
    /// Step 1: create a cloud project for an upload.
    pub async fn create_project(&self, name: &str) -> Result<ProjectTicket> {
        let v = self.post("/v1/iot-service/api/user/project", &json!({"name": name})).await?;
        let s = |k: &str| v.get(k).and_then(as_string).unwrap_or_default();
        let t = ProjectTicket {
            project_id: s("project_id"),
            model_id: s("model_id"),
            profile_id: s("profile_id"),
            upload_url: s("upload_url"),
            upload_ticket: s("upload_ticket"),
        };
        if t.project_id.is_empty() || t.upload_url.is_empty() {
            return Err(Error::Parse(format!("create project: missing fields in {v}")));
        }
        Ok(t)
    }

    /// `PUT` bytes to a presigned object-storage URL (no `Content-Type`, no auth).
    pub async fn put_presigned(&self, url: &str, bytes: Vec<u8>) -> Result<()> {
        let resp = reqwest::Client::new().put(url).body(bytes).timeout(Duration::from_secs(600)).send().await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(Error::Api { status: status.as_u16(), message: format!("object upload: {}", body.chars().take(300).collect::<String>()) });
        }
        Ok(())
    }

    /// Step 3a: tell the cloud an upload finished.
    pub async fn notify_upload(&self, ticket: &str, origin_file_name: &str) -> Result<()> {
        self.put(
            "/v1/iot-service/api/user/notification",
            &json!({"upload": {"origin_file_name": origin_file_name, "ticket": ticket}}),
        )
        .await?;
        Ok(())
    }

    /// Step 3b: poll until the cloud has processed an upload (`message == "success"`).
    pub async fn wait_upload(&self, ticket: &str) -> Result<Value> {
        let path = format!("/v1/iot-service/api/user/notification?action=upload&ticket={}", enc(ticket));
        for _ in 0..60 {
            let v = self.get(&path).await?;
            match v.get("message").and_then(as_string).as_deref() {
                Some("success") => return Ok(v),
                Some("running") | None => tokio::time::sleep(Duration::from_millis(500)).await,
                Some(other) => return Err(Error::Api { status: 200, message: format!("upload processing: {other}: {v}") }),
            }
        }
        Err(Error::Timeout("upload notification still running after 30 s".into()))
    }

    /// Step 4a: presigned PUT URL for the full print file.
    pub async fn print_file_upload_url(&self, model_id: &str, profile_id: &str, plate: u32) -> Result<String> {
        let slot = format!("{model_id}_{profile_id}_{plate}.3mf");
        let v = self.get(&format!("/v1/iot-service/api/user/upload?models={}", enc(&slot))).await?;
        v.pointer("/urls/0/url")
            .and_then(as_string)
            .filter(|u| !u.is_empty())
            .ok_or_else(|| Error::Parse(format!("upload url missing in {v}")))
    }

    /// Step 5: register the uploaded print file on the project.
    pub async fn register_print_file(
        &self,
        project_id: &str,
        profile_id: &str,
        md5_upper: &str,
        plate: u32,
        url: &str,
    ) -> Result<Value> {
        self.patch(
            &format!("/v1/iot-service/api/user/project/{}", enc(project_id)),
            &json!({"profile_id": profile_id, "profile_print_3mf": [{"md5": md5_upper, "plate_idx": plate.max(1), "url": url}]}),
        )
        .await
    }

    /// Presigned GET URL (valid 24 h) of the file uploaded in the project's first (config) slot:
    /// `GET /v1/iot-service/api/user/project/<pid>?profile_id=<id>` → `download_url`
    /// (`or-cloud-model-prod/private/<model>/<profile>/origin/<name>`), plus its md5. Upload the
    /// full print file as the config file to get a URL a printer can fetch (path 2).
    pub async fn project_download_url(&self, project_id: &str, profile_id: &str) -> Result<(String, String)> {
        let v = self
            .get(&format!("/v1/iot-service/api/user/project/{}?profile_id={}", enc(project_id), enc(profile_id)))
            .await?;
        fn find<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
            match v {
                Value::Object(m) => m.get(k).or_else(|| m.values().find_map(|x| find(x, k))),
                Value::Array(a) => a.iter().find_map(|x| find(x, k)),
                _ => None,
            }
        }
        let url = find(&v, "download_url").and_then(as_string).filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Parse("no download_url in project detail".into()))?;
        let md5 = find(&v, "download_md5").and_then(as_string).unwrap_or_default().to_uppercase();
        Ok((url, md5))
    }

    /// Project detail (`GET /v1/iot-service/api/user/project/<id>`).
    pub async fn project(&self, project_id: &str) -> Result<Value> {
        self.get(&format!("/v1/iot-service/api/user/project/{}", enc(project_id))).await
    }

    /// Steps 1–5: upload a sliced file for cloud printing, without dispatching it. Safe: nothing
    /// is sent to any printer.
    pub async fn upload_print(&self, req: &CloudPrintRequest, progress: Option<Progress<'_>>) -> Result<UploadedPrint> {
        let report = |s, p| {
            if let Some(f) = progress {
                f(s, p)
            }
        };
        let bytes = std::fs::read(&req.file).map_err(|e| Error::Io(format!("{}: {e}", req.file.display())))?;
        let md5 = md5_upper(&bytes);
        let size = bytes.len() as u64;
        let plate = req.plate_index.max(1);
        let title: String = req.title.chars().take(100).collect();

        report(UploadStage::CreateProject, 0);
        let project = self.create_project(&title).await?;

        report(UploadStage::UploadConfig, 0);
        let config = match &req.config_file {
            Some(p) => std::fs::read(p).map_err(|e| Error::Io(format!("{}: {e}", p.display())))?,
            None => bytes.clone(),
        };
        self.put_presigned(&project.upload_url, config).await?;
        report(UploadStage::WaitConfig, 0);
        let origin = req.file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "print.3mf".into());
        self.notify_upload(&project.upload_ticket, &origin).await?;
        self.wait_upload(&project.upload_ticket).await?;

        report(UploadStage::UploadFile, 0);
        let url = self.print_file_upload_url(&project.model_id, &project.profile_id, plate).await?;
        self.put_presigned(&url, bytes).await?;
        report(UploadStage::Register, 100);
        self.register_print_file(&project.project_id, &project.profile_id, &md5, plate, &url).await?;
        report(UploadStage::Done, 100);
        Ok(UploadedPrint {
            object_url: url.split('?').next().unwrap_or("").to_string(),
            registered_url: url,
            project,
            md5,
            size,
            plate_index: plate,
        })
    }

    /// Step 6: `POST /v1/user-service/my/task`. **Starts a real print** when accepted. On
    /// printers with Authorization Control the cloud needs `pop` (see the module docs); without
    /// it expect HTTP 403, or a dispatch the printer rejects with `err_code 84033543`.
    pub async fn submit_task(&self, body: &Value, pop: Option<&PopHeaders>) -> Result<TaskCreated> {
        let mut rb = self.http_post_raw("/v1/user-service/my/task").body(crate::json::to_sorted_string(body))
            .header("Content-Type", "application/json");
        if let Some(p) = pop {
            rb = rb
                .header("x-bbl-app-certification-id", &p.certification_id)
                .header("x-bbl-device-security-sign", &p.security_sign);
            if let Some(e) = &p.executable_info {
                rb = rb.header("X-BBL-Executable-info", e);
            }
        }
        let v = self.send_json(rb, true).await?;
        let task_id = v.get("id").or(v.get("task_id")).and_then(as_string).unwrap_or_default();
        Ok(TaskCreated { task_id, raw: v })
    }

    fn http_post_raw(&self, path: &str) -> reqwest::RequestBuilder {
        self.http().post(self.url(path))
    }
}

/// The camelCase `POST /my/task` body the official plugin sends for `start_print`
/// (`mode: "cloud_file"`), keys in the same (alphabetical) order.
pub fn task_body(req: &CloudPrintRequest, up: &UploadedPrint) -> Value {
    let mut m = Map::new();
    m.insert(
        "amsDetailMapping".into(),
        Value::Array(
            req.ams_detail_mapping
                .iter()
                .map(|d| {
                    json!({"ams": d.ams, "filamentId": d.filament_id, "filamentType": d.filament_type,
                       "nozzleId": d.nozzle_id, "sourceColor": d.source_color, "targetColor": d.target_color})
                })
                .collect(),
        ),
    );
    if let Some(a) = &req.ams_mapping {
        m.insert("amsMapping".into(), json!(a));
    }
    if let Some(a2) = &req.ams_mapping2 {
        m.insert("amsMapping2".into(), Value::Array(a2.iter().map(|s| json!({"amsId": s.ams_id, "slotId": s.slot_id})).collect()));
    }
    m.insert("autoBedLeveling".into(), json!(req.auto_bed_leveling));
    m.insert("bedLeveling".into(), json!(req.bed_leveling));
    m.insert("bedType".into(), json!(if req.bed_type.is_empty() { "auto" } else { &req.bed_type }));
    m.insert("cfg".into(), json!("0"));
    m.insert("cover".into(), json!(""));
    m.insert("deviceId".into(), json!(req.device_id));
    m.insert("extrudeCaliFlag".into(), json!(req.auto_flow_cali));
    m.insert("filamentSettingIds".into(), json!([]));
    m.insert("flowCali".into(), json!(req.flow_cali));
    m.insert("layerInspect".into(), json!(req.layer_inspect));
    m.insert("mode".into(), json!("cloud_file"));
    m.insert("modelId".into(), json!(up.project.model_id));
    m.insert("nozzleInfos".into(), json!([]));
    m.insert("nozzleOffsetCali".into(), json!(req.auto_offset_cali));
    m.insert("oriModelId".into(), json!(""));
    m.insert("oriProfileId".into(), json!(0));
    m.insert("plateIndex".into(), json!(up.plate_index));
    m.insert("profileId".into(), json!(up.project.profile_id.parse::<i64>().unwrap_or(0)));
    m.insert("sequence_id".into(), json!("20001"));
    m.insert("timelapse".into(), json!(req.timelapse));
    m.insert("title".into(), json!(req.title.chars().take(100).collect::<String>()));
    m.insert("useAms".into(), json!(req.use_ams));
    m.insert("vibrationCali".into(), json!(req.vibration_cali));
    crate::json::sorted(&Value::Object(m))
}

/// RSA field encryption for secured firmware (`url` → `url_enc`, `param` → `param_enc`):
/// plaintext split into ≤245-byte chunks, each RSA-PKCS#1 v1.5 encrypted with the printer's
/// device-certificate public key, blocks concatenated, Base64. `printer_cert_pem` is the
/// printer's `CN=<serial>` certificate (LAN TLS leaf or the `app_cert_install` reply's
/// `printer_cert`; both are the same certificate, verified 2026-12-04).
pub fn encrypt_field(printer_cert_pem: &str, plaintext: &str) -> Result<String> {
    use rsa::pkcs8::DecodePublicKey;
    let der = rustls_pemfile::certs(&mut std::io::Cursor::new(printer_cert_pem.as_bytes()))
        .next()
        .ok_or_else(|| Error::Invalid("no certificate in printer_cert_pem".into()))?
        .map_err(|e| Error::Parse(e.to_string()))?;
    let (_, cert) = x509_parser::parse_x509_certificate(der.as_ref()).map_err(|e| Error::Parse(e.to_string()))?;
    let key = rsa::RsaPublicKey::from_public_key_der(cert.tbs_certificate.subject_pki.raw)
        .map_err(|e| Error::Parse(format!("printer public key: {e}")))?;
    encrypt_field_with_key(&key, plaintext)
}

/// [`encrypt_field`] with an already parsed public key.
pub fn encrypt_field_with_key(key: &rsa::RsaPublicKey, plaintext: &str) -> Result<String> {
    use base64::Engine;
    let mut rng = rand::thread_rng();
    let mut out = Vec::new();
    for chunk in plaintext.as_bytes().chunks(245) {
        out.extend(key.encrypt(&mut rng, rsa::Pkcs1v15Encrypt, chunk).map_err(|e| Error::Invalid(e.to_string()))?);
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(out))
}

/// Model location for [`project_file_command`].
#[derive(Clone, Debug)]
pub enum ModelUrl {
    /// Cleartext `url` (printers in Developer Mode, or older firmware without Authorization Control).
    Plain(String),
    /// Encrypted `url_enc` (secured firmware). Use [`encrypt_field`].
    Encrypted(String),
}

/// Parameters of an app-sent `print.project_file` (path 2, and LAN/SD prints).
#[derive(Clone, Debug)]
pub struct ProjectFileParams {
    /// Model location (`https://…` presigned GET, `ftp://<name>`, `file:///sdcard/<name>`).
    pub url: ModelUrl,
    /// File name on the printer (LAN) or a display name.
    pub file: String,
    /// Job name.
    pub subtask_name: String,
    /// 1-based plate index.
    pub plate_index: u32,
    /// `md5` field: stock LAN prints send the literal `"from_sd_card"`.
    pub md5: String,
    /// Bed type string.
    pub bed_type: String,
    /// Timelapse.
    pub timelapse: bool,
    /// Bed leveling.
    pub bed_leveling: bool,
    /// Flow calibration.
    pub flow_cali: bool,
    /// Vibration calibration.
    pub vibration_cali: bool,
    /// First-layer inspection.
    pub layer_inspect: bool,
    /// Use the AMS.
    pub use_ams: bool,
    /// v0 mapping.
    pub ams_mapping: Vec<i32>,
    /// v1 mapping.
    pub ams_mapping2: Vec<AmsSlot>,
    /// 0/1/2 tri-states.
    pub auto_bed_leveling: u8,
    /// 0/1/2.
    pub extrude_cali_flag: u8,
    /// 0/1/2.
    pub nozzle_offset_cali: u8,
}

/// Build the `{"print":{"command":"project_file",...}}` payload the official plugin publishes
/// for a LAN/SD print (field set from the stock plugin MITM; ids `"0"`, keys alphabetical).
pub fn project_file_command(p: &ProjectFileParams, sequence_id: u64) -> Value {
    let mut m = Map::new();
    m.insert("command".into(), json!("project_file"));
    m.insert("sequence_id".into(), json!(sequence_id.to_string()));
    m.insert("param".into(), json!(format!("Metadata/plate_{}.gcode", p.plate_index.max(1))));
    match &p.url {
        ModelUrl::Plain(u) => m.insert("url".into(), json!(u)),
        ModelUrl::Encrypted(e) => m.insert("url_enc".into(), json!(e)),
    };
    m.insert("file".into(), json!(p.file));
    m.insert("md5".into(), json!(p.md5));
    for k in ["project_id", "profile_id", "task_id", "subtask_id"] {
        m.insert(k.into(), json!("0"));
    }
    m.insert("subtask_name".into(), json!(p.subtask_name));
    m.insert("bed_type".into(), json!(p.bed_type));
    m.insert("timelapse".into(), json!(p.timelapse));
    m.insert("bed_leveling".into(), json!(p.bed_leveling));
    m.insert("flow_cali".into(), json!(p.flow_cali));
    m.insert("vibration_cali".into(), json!(p.vibration_cali));
    m.insert("layer_inspect".into(), json!(p.layer_inspect));
    m.insert("use_ams".into(), json!(p.use_ams));
    m.insert("ams_mapping".into(), json!(p.ams_mapping));
    m.insert(
        "ams_mapping2".into(),
        Value::Array(p.ams_mapping2.iter().map(|s| json!({"ams_id": s.ams_id, "slot_id": s.slot_id})).collect()),
    );
    m.insert("auto_bed_leveling".into(), json!(p.auto_bed_leveling));
    m.insert("extrude_cali_flag".into(), json!(p.extrude_cali_flag));
    m.insert("nozzle_offset_cali".into(), json!(p.nozzle_offset_cali));
    m.insert("cfg".into(), json!("0"));
    crate::json::sorted(&json!({"print": Value::Object(m)}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud::tests::{eps, mock_server};
    use crate::cloud::Region;

    fn req(file: PathBuf) -> CloudPrintRequest {
        serde_json::from_value(json!({"device_id": "030FAKE00000000", "file": file, "title": "cube"})).unwrap()
    }

    #[tokio::test]
    async fn upload_pipeline_against_mock() {
        use std::sync::{Arc, OnceLock};
        let dir = std::env::temp_dir().join(format!("bnet-up-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("cube.gcode.3mf");
        std::fs::write(&f, b"hello").unwrap();
        let base_cell: Arc<OnceLock<String>> = Arc::new(OnceLock::new());
        let bc = base_cell.clone();
        let (base, seen) = mock_server(move |m, p, _| {
            let b = bc.get().cloned().unwrap_or_default();
            match (m, p) {
                ("POST", "/v1/iot-service/api/user/project") => (200, vec![], format!(r#"{{"project_id":"P1","model_id":"USM","profile_id":"77","upload_url":"{b}/s3/config?sig=1","upload_ticket":"T1"}}"#)),
                ("PUT", p) if p.starts_with("/s3/") => (200, vec![], "".into()),
                ("PUT", "/v1/iot-service/api/user/notification") => (200, vec![], r#"{"message":"success"}"#.into()),
                ("GET", p) if p.starts_with("/v1/iot-service/api/user/notification") => (200, vec![], r#"{"message":"success"}"#.into()),
                ("GET", "/v1/iot-service/api/user/upload?models=USM_77_1.3mf") => (200, vec![], format!(r#"{{"urls":[{{"url":"{b}/s3/full?sig=2"}}]}}"#)),
                ("PATCH", "/v1/iot-service/api/user/project/P1") => (200, vec![], r#"{"message":"success"}"#.into()),
                _ => (404, vec![], "{}".into()),
            }
        })
        .await;
        base_cell.set(base.clone()).unwrap();
        let c = Cloud::from_token(Region::Global, "T").with_endpoints(eps(&base));
        let up = c.upload_print(&req(f.clone()), None).await.unwrap();
        assert_eq!(up.md5, "5D41402ABC4B2A76B9719D911017C592");
        assert_eq!(up.object_url, format!("{base}/s3/full"));
        let s = seen.lock().unwrap().clone();
        let paths: Vec<_> = s.iter().map(|r| format!("{} {}", r.method, r.path)).collect();
        assert_eq!(paths[0], "POST /v1/iot-service/api/user/project");
        assert_eq!(s[0].body, r#"{"name":"cube"}"#);
        let put = s.iter().find(|r| r.path.starts_with("/s3/full")).unwrap();
        assert_eq!(put.body, "hello");
        assert!(!put.headers.iter().any(|(k, _)| k == "content-type" || k == "authorization"), "{:?}", put.headers);
        let patch = s.iter().find(|r| r.method == "PATCH").unwrap();
        let pv: Value = serde_json::from_str(&patch.body).unwrap();
        assert_eq!(pv["profile_print_3mf"][0]["md5"], "5D41402ABC4B2A76B9719D911017C592");
        assert_eq!(pv["profile_print_3mf"][0]["plate_idx"], 1);
        assert!(s.iter().any(|r| r.method == "PUT" && r.path == "/v1/iot-service/api/user/notification" && r.body.contains("\"ticket\":\"T1\"")));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn task_body_shape() {
        let r: CloudPrintRequest = serde_json::from_value(json!({
            "device_id": "0300AAAAAAAAAAA", "file": "/x.3mf", "title": "cube", "use_ams": false,
            "ams_mapping2": [{"ams_id": 255, "slot_id": 255}], "bed_type": "textured_plate"
        }))
        .unwrap();
        let up = UploadedPrint {
            project: ProjectTicket { project_id: "1".into(), model_id: "USM".into(), profile_id: "77".into(), upload_url: String::new(), upload_ticket: String::new() },
            md5: "X".into(),
            size: 1,
            object_url: String::new(),
            registered_url: String::new(),
            plate_index: 1,
        };
        let s = crate::json::to_sorted_string(&task_body(&r, &up));
        assert!(s.starts_with(r#"{"amsDetailMapping":[],"amsMapping2":[{"amsId":255,"slotId":255}],"autoBedLeveling":2,"bedLeveling":true,"bedType":"textured_plate","cfg":"0","cover":"","deviceId":"0300AAAAAAAAAAA""#), "{s}");
        assert!(s.contains(r#""mode":"cloud_file","modelId":"USM""#));
        assert!(s.contains(r#""plateIndex":1,"profileId":77,"sequence_id":"20001""#));
        assert!(!s.contains("amsMapping\""));
    }

    #[test]
    fn project_file_payload() {
        let p = ProjectFileParams {
            url: ModelUrl::Plain("file:///sdcard/cube.gcode.3mf".into()),
            file: "cube.gcode.3mf".into(),
            subtask_name: "cube".into(),
            plate_index: 1,
            md5: "from_sd_card".into(),
            bed_type: "textured_plate".into(),
            timelapse: false,
            bed_leveling: true,
            flow_cali: false,
            vibration_cali: false,
            layer_inspect: false,
            use_ams: false,
            ams_mapping: vec![],
            ams_mapping2: vec![],
            auto_bed_leveling: 2,
            extrude_cali_flag: 2,
            nozzle_offset_cali: 2,
        };
        let s = crate::json::to_sorted_string(&project_file_command(&p, 20001));
        assert_eq!(
            s,
            r#"{"print":{"ams_mapping":[],"ams_mapping2":[],"auto_bed_leveling":2,"bed_leveling":true,"bed_type":"textured_plate","cfg":"0","command":"project_file","extrude_cali_flag":2,"file":"cube.gcode.3mf","flow_cali":false,"layer_inspect":false,"md5":"from_sd_card","nozzle_offset_cali":2,"param":"Metadata/plate_1.gcode","profile_id":"0","project_id":"0","sequence_id":"20001","subtask_id":"0","subtask_name":"cube","task_id":"0","timelapse":false,"url":"file:///sdcard/cube.gcode.3mf","use_ams":false,"vibration_cali":false}}"#
        );
    }

    #[test]
    fn field_encryption_roundtrip() {
        use base64::Engine;
        use rsa::pkcs8::DecodePrivateKey;
        // Throwaway RSA-2048 key + self-signed cert from openssl (as printers use RSA-2048).
        let dir = std::env::temp_dir().join(format!("bnet-enc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (key, crt) = (dir.join("k.pem"), dir.join("c.pem"));
        let ok = std::process::Command::new("openssl")
            .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=TESTSERIAL", "-days", "1", "-keyout"])
            .arg(&key)
            .arg("-out")
            .arg(&crt)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !ok {
            eprintln!("openssl not available; skipping");
            return;
        }
        let sk = rsa::RsaPrivateKey::from_pkcs8_pem(&std::fs::read_to_string(&key).unwrap()).unwrap();
        let long = "https://or-cloud-upload-prod.s3.us-west-2.amazonaws.com/users/1/models/x.3mf?".to_string() + &"a".repeat(500);
        let enc = encrypt_field(&std::fs::read_to_string(&crt).unwrap(), &long).unwrap();
        let raw = base64::engine::general_purpose::STANDARD.decode(enc).unwrap();
        assert_eq!(raw.len(), 256 * long.len().div_ceil(245));
        let mut plain = Vec::new();
        for block in raw.chunks(256) {
            plain.extend(sk.decrypt(rsa::Pkcs1v15Encrypt, block).unwrap());
        }
        assert_eq!(String::from_utf8(plain).unwrap(), long);
        std::fs::remove_dir_all(dir).ok();
    }
}
