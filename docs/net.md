# bambu-net: Bambu Lab network protocol notes

Status: work in progress. Each fact is tagged with the evidence behind it:
**[live]** observed against the user's printers/account on 2026-12-04, **[capture]** mitmproxy
capture of the official app 02.09.02.62 (plugin 02.09.02.50), **[src]** Bambu Studio source
v02.09.02.62, **[plugin]** strings/behaviour of `libbambu_networking.dylib`, **[community]**
OpenBambuAPI / ha-bambulab / open-bamboo-networking (unverified unless also tagged otherwise).

## The user's printers [live]

| serial | model (from `get_version` `ota.product_name` + serial prefix) | cloud name | LAN IP (2026-12-04) | firmware |
|---|---|---|---|---|
| 0300AAAAAAAAAAA | **A1 mini** (N1, prefix 030) | printer-mini | 192.0.2.10 | 01.09.00.00 |
| 0391AAAAAAAAAAA | **A1** (N2S, prefix 039), AMS Lite | printer | 192.0.2.11 | 01.09.00.00 |

(The task brief had the two models swapped; the printers and the cloud agree on the above.)

## Official plugin from a self-built host (`crates/net/plugin-probe`) [live]

Harness: C++ against the `NetworkAgent.hpp` typedefs, dlopen of the installed plugin, same call
order as `GUI_App::on_init_network` (create_agent → set_config_dir → init_log → set_cert_file →
set_extra_http_header → callbacks → set_country_code → start → connect_server), using the
official app's data dir. Built as a bare ad-hoc signed binary and as an ad-hoc `.app` bundle
with `CFBundleIdentifier=com.bambulab.bambu-studio`; both behave the same.

| function | result from the self-built host |
|---|---|
| dlopen, get_version (02.09.02.50), create_agent, set_* , start | OK |
| login state (`is_user_login`, user id/name/nickname/avatar, `get_user_info`) | OK, existing login reused from `BambuNetworkEngine.conf` |
| `get_user_print_info` (bound devices + access codes), `get_printer_firmware`, `get_user_tasks` | OK (HTTP 200) |
| `connect_server` (cloud MQTT), `set_user_selected_machine` → subscribe, `send_message` pushall/get_version | OK, reports flow |
| plugin's own app-cert handshake with the printer (`security.app_cert_list` → `app_cert_install`) | OK ("printer cert installed") |
| **signed** command over cloud MQTT (`print.extrusion_cali_get`, read-only) | **OK**: printer replied `result: success` |
| **signed** command over LAN (`connect_printer` + `send_message_to_printer`) | **OK**: `result: success` |
| same command sent **unsigned** from native Rust (LAN) | rejected, `err_code 84033543` (no signature) |
| `start_send_gcode_to_sdcard` (LAN FTP upload) against a fake FTP on 127.0.0.1 | OK: uploaded 931 KB with progress callbacks, returned 0 |
| `start_print` (cloud) to an unbound serial | stops at once with -3140 `ENC_FLAG_NOT_READY` (needs the target printer's live state); not tested further, because a bound printer would really print |
| `get_camera_url` (cloud live view, `POST /v1/iot-service/api/user/ttcode`) | **refused**: HTTP 403 "The specified resource is forbidden" |

The plugin checks the host executable: it logs `[W] bambu_network_create_agent -104` for the
self-built host (never for the genuine app) and sends `X-BBL-Executable-info:
{"hash_value":"com.bambulab.bambu-studio","verify_result":"-104"}`. The requests that carry the
app proof-of-possession headers (`x-bbl-app-certification-id`, `x-bbl-device-security-sign`) are
the ones that fail: the genuine, Bambu-signed app got a working cloud live view (TUTK) on the
same printer minutes later, while the self-built host got 403 on `ttcode`. The community
documents the same PoP headers on `POST /v1/user-service/my/task` (cloud print dispatch)
[community], so **cloud printing from a self-built app is expected to fail the same way**.
Inference, not tested: a bound printer would really print. MQTT signing is not gated: signed
commands work over both cloud and LAN.

Also observed: the plugin's anti-tamper check rejects a byte-patched plugin with a
"File corrupted! This program has been manipulated..." alert, so the plugin can't be modified.
`ignore_module_cert` only affects the host-side check. The genuine app logs the same
`certs/app_cert.pem check destination failed` error, so that error is harmless.

## Cloud printing: verdict [live]

**Native cloud print dispatch is impossible for these printers; a relay through the genuine,
Bambu-signed app (or Bambu Connect) is required.** Everything up to dispatch works natively.

| step | native bambu-net (`cloud_print`) | evidence |
|---|---|---|
| 1. `POST /v1/iot-service/api/user/project` `{"name"}` → project_id, model_id, profile_id, presigned `upload_url`, `upload_ticket` | **works** | live, 5 runs |
| 2. `PUT <upload_url>` config 3MF, **no Content-Type**, no auth (S3 SigV2 query auth) | **works** | live |
| 3. `PUT /v1/iot-service/api/user/notification` `{"upload":{"origin_file_name","ticket"}}`, poll `GET …?action=upload&ticket=` until `message:"success"` | **works** if the 3MF is a properly sliced project (a CLI slice with unresolved presets → 400 `"Absorb 3mf exception"`) | live |
| 4. `GET /v1/iot-service/api/user/upload?models=<model>_<profile>_<plate>.3mf` → `urls[0].url`; `PUT` the full `.gcode.3mf` | **works** | live |
| 5. `PATCH /v1/iot-service/api/user/project/<pid>` `{"profile_id","profile_print_3mf":[{"md5":<UPPERCASE>,"plate_idx","url"}]}` | **works** | live |
| 5b. `GET /v1/iot-service/api/user/project/<pid>?profile_id=<id>` → `download_url` (24 h presigned GET of the first-slot upload) + `download_md5` | **works** (downloaded file md5 matched) | live |
| 6. `POST /v1/user-service/my/task` (camelCase body, `mode:"cloud_file"`) **without** app PoP headers | HTTP **200** (`{"id":1520957050}`) on this account, **but** the cloud then dispatches an *unsigned* `project_file` with a cleartext `https://` `url`; the A1 mini (fw 01.09.00.00) rejects it: echo `err_code: 84033543` (0x05024007, no signature), HMS `0500_0400_0001_0007`, state stays `FINISH`; nothing printed | live 2026-12-04 04:36 |
| 6'. same to an unbound serial | 403 "The client does not have access rights to the content." | live |
| path 2: app-signed `print.project_file` (`url_enc` = RSA-PKCS#1 v1.5 blockwise to the printer cert, `md5` = file md5) sent through the **official plugin** (`send_message`) from a self-built host | **refused locally by the plugin** (`-2`), with `url_enc` and with cleartext `url`, after a completed app-cert handshake; nothing left the client. The same session signs and sends `extrusion_cali_get` (and a 1271-byte `get_version`) fine, so the plugin filters `project_file` on its generic send path | live |
| plugin `start_print` from a self-built host | `-3140` for an unbound serial; the fork reports `-26` (`BAMBU_NETWORK_SIGNED_ERROR`) for the real printer | live / lead |

Why: the cloud signs and field-encrypts its dispatch (`url_enc`, cert `service.bambulab.com`)
only when `/my/task` carries app proof-of-possession: `x-bbl-app-certification-id:
CN=GLOF3813734089.bambulab.com:<app cert serial>` and `x-bbl-device-security-sign` (RSA
private-key operation over a millisecond timestamp, [community: OBN §10.5]) made with Bambu's
**shared app private key, which lives only inside the obfuscated plugin binary**. Nothing in the
user's data dir can produce it: `certs/` is empty and `BambuNetworkEngine.conf` (768 bytes,
encrypted) only holds the session. The plugin also sends `X-BBL-Executable-info
{"hash_value":"com.bambulab.bambu-studio","verify_result":"-104"}` for any host that isn't the
genuine Bambu-signed executable, and the cloud refuses PoP from such hosts (`ttcode` 403, while
the genuine app streamed the same camera). The printer itself rejects unsigned or unencrypted
`project_file` (`84033543`). So the only routes are the genuine signed app (or Bambu Connect)
acting as a relay, or LAN Developer Mode (ruled out).

Capturing the genuine app's HTTPS needs root: it runs with the hardened runtime (no
`DYLD_INSERT_LIBRARIES`), its statically linked OpenSSL 3.1.2 / libcurl trust only
`/etc/ssl/cert.pem`, and an `OPENSSL_CONF` `system_default` section can't override the CA file
(certificate directives are ignored there; `MinProtocol` does apply). With sudo, appending the
mitmproxy CA to `/etc/ssl/cert.pem` temporarily would allow it.

Side effects of the tests on the account: five "bambu-net dry run" / test projects in the cloud
project list, and one print-history task (1520957050, "bambu-net native test (cancel)") that
the printer rejected.

The cloud's dispatched frame (cloud MQTT echo, secrets redacted) [live]:
`{"print":{"command":"project_file","sequence_id":"0","param":"Metadata/plate_1.gcode","project_id":"<task>","task_id":"<task>","subtask_id":"<task>","profile_id","model_id","design_id":"0","plate_idx":"1","subtask_name","job_id":<task int>,"job_type":1,"url":"https://or-cloud-upload-prod.s3.us-west-2.amazonaws.com/users/<uid>/models/<ts>/<model>_<profile>_1.3mf?<SigV4>","md5":"<UPPER>","timelapse","bed_leveling","flow_cali","vibration_cali","layer_inspect","ams_mapping":null,"skip_objects":null,"timestamp","dev_id","use_ams","bed_temp":65,"auto_bed_leveling":2,"extrude_cali_flag":2,"nozzle_offset_cali":2,"ams_mapping2":[],"cfg":"0","extrude_cali_manual_mode":0}}`
(unsigned variant, because no PoP was sent).

## Native cloud client (`bambu_net::cloud`) [live]

Read paths work with the user's token and the official header set: `Cloud::load_saved`,
`login_password` / `send_email_code` / `login_code` / `login_tfa` (mock-tested only),
`profile`, `uid`, `devices`, `print_status`, `firmware`, `tasks`, `task`, `presets`, `preset`,
`hms_database`. Cloud MQTT works natively for reading: `us.mqtt.bambulab.com:8883`, TLS with
public roots, username `u_<uid>`, password = token, subscribe `device/<sn>/report`, publish
`pushall` (examples `cloud_check`, `cloud_watch`).

## Cloud HTTP API [capture][live]

Host `https://api.bambulab.com` (China: `api.bambulab.cn`); MQTT `us.mqtt.bambulab.com:8883` /
`cn.mqtt.bambulab.com:8883` [plugin][community]. Every request: `Authorization: Bearer <token>`.
The token is opaque (142 chars, not a JWT) [live]. The official agent sends
`User-Agent: bambu_network_agent/02.09.02.50`, `X-BBL-Client-Name: BambuStudio`,
`X-BBL-Client-Type: slicer`, `X-BBL-Client-Version: 02.09.02.62`, `X-BBL-Agent-Version`,
`X-BBL-Agent-OS-Type: macos`, `X-BBL-OS-Type: macos`, `X-BBL-OS-Version`, `X-BBL-Language`,
`X-BBL-Device-ID: <uuid>`, `X-BBL-Executable-info` [capture]. Read endpoints also answer with a
different client name (`BambuAgentStudio`) [live].

Startup calls of the official app [capture]: `GET /v1/iot-service/api/slicer/resource?...`,
`GET /v1/iot-service/api/user/applications/<app-cert-CN>/status` (app cert + CRL),
`POST /v1/user-service/user/consent`, `POST /v1/user-service/device/region` (`{"ClientType":"slicer"}`
→ `{"vdc":"us","storeRegion":...}`), `GET /v1/iot-service/api/slicer/setting?version=2.9.0.89&public=false`
(user preset catalogue) + `GET /v1/iot-service/api/slicer/setting/<id>` per preset,
`GET /v1/user-service/minors/decisions?sceneCodes=...`, `GET /v1/design-user-service/my/preference`
(uid, name, handle, avatar), `GET /v1/user-service/my/tasks?limit=5&offset=0&status=0`,
`GET /v1/iot-service/api/user/print?force=true` (devices: dev_id, dev_name, dev_model_name,
dev_product_name, dev_online, dev_access_code), `GET /v1/iot-service/api/user/task/<id>`,
`GET /v1/user-service/my/task/<id>`, MakerWorld/home-page endpoints.

Also verified [live]: `GET /v1/user-service/my/profile` (uid, uidStr, account, name, avatar,
productModels...), `GET /v1/iot-service/api/user/bind` (dev_id, name, online, print_status,
print_job, dev_model_name, dev_product_name, dev_access_code, nozzle_diameter, dev_structure),
`GET /v1/iot-service/api/user/device/version?dev_id=` (firmware + release notes).

Camera: `POST /v1/iot-service/api/user/ttcode` body `{"dev_id","dev_version","protocols":["tutk"]}`
with `X-BBL-Client-ID: slicer:<uid>:<4 hex>`, `user-id`, `x-bbl-app-certification-id:
CN=GLOF3813734089.bambulab.com:<cert serial hex>`, `x-bbl-device-security-sign` [capture].

HMS/error text: `GET https://e.bambulab.com/query.php?lang=en&d=<serial prefix>` (no auth),
`{"result":0,"ver":...,"data":{"device_error":{"en":[{ecode,intro}]},"device_hms":{"en":[...]}}}`
(A1: 2055 HMS + 500 error entries) [live].

## LAN [live]

- MQTT `mqtts://<ip>:8883`, user `bblp`, password = access code; topics `device/<sn>/report`
  and `device/<sn>/request`. TLS 1.2 only (`ECDHE-RSA-AES256-GCM-SHA384`), same on 990 and 6000.
- Printer cert chain: leaf `CN=<serial>` (X.509 **v1**, no SAN) ← `BBL CA` (in
  `resources/cert/printer.cer`). webpki rejects v1 leaves, so `tls::verify_bbl_chain` checks the
  signature with x509-parser and then requires CN == serial.
- Reports carry `msg: 0` (full) / `msg: 1` (delta) on LAN too.
- SSDP: the official app binds UDP 2021 exclusively while it runs.
- `security.app_cert_list` (read-only) → `{"cert_ids":["5f0602627692c4fe78a967b56f868b0aCN=GLOF3813734089.bambulab.com"]}`;
  `app_cert_install` reply: `{"c_capability":1,"c_type":"studio","command":"app_cert_install","printer_cert":"<PEM of the printer's CN=<sn> cert>","result":"SUCCESS"}`.

## Capturing the official app (method)

The plugin's statically linked libcurl honours `HTTPS_PROXY` but trusts only the compiled-in
`/etc/ssl/cert.pem`. It worked with an ad-hoc re-signed copy of the app launched **directly**
(not via `nohup`, which is SIP-protected and strips `DYLD_*`) with `DYLD_INSERT_LIBRARIES` of
a small `fopen`/`open` interposer that redirects `/etc/ssl/cert.pem` to a bundle containing the
mitmproxy CA. The cloud MQTT (Paho) connection doesn't go through the proxy.
