//! Path 2 helper: upload a sliced file natively, get its presigned download URL, and write an
//! app-style `print.project_file` with `url_enc` (encrypted to the printer's device cert) to a
//! file for the official plugin to sign and send. Sends nothing to any printer.
//!   cargo run -p bambu-net --example make_project_file -- <file.gcode.3mf> <printer_cert.pem> <out.json> [seq]
use bambu_net::cloud::Cloud;
use bambu_net::cloud_print::*;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let (file, cert, out) = (&a[1], std::fs::read_to_string(&a[2])?, &a[3]);
    let seq: u64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(20020);
    let cloud = Cloud::load_saved().ok_or_else(|| anyhow::anyhow!("no session"))?;
    let name = std::path::Path::new(file).file_name().unwrap().to_string_lossy().to_string();
    let req: CloudPrintRequest = serde_json::from_value(serde_json::json!({
        "device_id": std::env::var("BAMBU_TEST_SERIAL").expect("set BAMBU_TEST_SERIAL to the test printer"), "file": file, "title": "bambu-net path2 test (cancel)"}))?;
    let up = cloud.upload_print(&req, None).await?; // config slot = full file
    let (url, md5) = cloud.project_download_url(&up.project.project_id, &up.project.profile_id).await?;
    anyhow::ensure!(md5 == up.md5, "download md5 {md5} != file md5 {}", up.md5);
    let p = ProjectFileParams {
        url: ModelUrl::Encrypted(encrypt_field(&cert, &url)?),
        file: name.clone(), subtask_name: "bambu-net path2 test (cancel)".into(), plate_index: 1,
        md5: up.md5.clone(), bed_type: "textured_plate".into(), timelapse: false, bed_leveling: true,
        flow_cali: false, vibration_cali: false, layer_inspect: false, use_ams: false,
        ams_mapping: vec![], ams_mapping2: vec![], auto_bed_leveling: 2, extrude_cali_flag: 2, nozzle_offset_cali: 2,
    };
    let s = bambu_net::json::to_sorted_string(&project_file_command(&p, seq));
    std::fs::write(out, &s)?;
    eprintln!("project {} md5 {} url {} chars -> {} ({} bytes)", up.project.project_id, up.md5, url.len(), out, s.len());
    Ok(())
}
