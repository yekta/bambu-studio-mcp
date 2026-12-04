//! Cloud print dry run: upload a sliced file (steps 1-5) WITHOUT dispatching, then show the
//! /my/task body that would be sent. Never calls /my/task for a bound printer.
//!   cargo run -p bambu-net --example cloud_print_dryrun -- <file.gcode.3mf> <serial> [--probe-task-unbound]
use bambu_net::cloud::Cloud;
use bambu_net::cloud_print::{CloudPrintRequest, task_body};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let (file, serial) = (&args[1], &args[2]);
    let cloud = Cloud::load_saved().ok_or_else(|| anyhow::anyhow!("no saved session"))?;
    let req: CloudPrintRequest = serde_json::from_value(serde_json::json!({
        "device_id": serial, "file": file, "title": "bambu-net dry run", "bed_type": "textured_plate"
    }))?;
    let progress = |s, p| eprintln!("  stage {s:?} {p}%");
    let up = cloud.upload_print(&req, Some(&progress)).await?;
    println!("uploaded: {}", serde_json::to_string(&up)?);
    let detail = cloud.project(&up.project.project_id).await?;
    let mut d = detail.to_string();
    for k in ["Signature=", "X-Amz-Credential=", "AWSAccessKeyId=", "X-Amz-Security-Token="] {
        let mut from = 0;
        while let Some(off) = d[from..].find(k) {
            let i = from + off + k.len();
            let j = d[i..].find(['&', '"', '\\']).map(|j| i + j).unwrap_or(d.len());
            d.replace_range(i..j, "<r>");
            from = i + 3;
        }
    }
    println!("project detail: {}", &d[..d.len().min(4000)]);
    let body = task_body(&req, &up);
    println!("/my/task body (NOT sent): {}", bambu_net::json::to_sorted_string(&body));
    if args.iter().any(|a| a == "--probe-task-unbound") {
        let bound: Vec<String> = cloud.devices().await?.into_iter().map(|d| d.dev_id).collect();
        let fake = "030FAKE00000000";
        anyhow::ensure!(!bound.iter().any(|b| b == fake) && serial == fake, "probe only with the unbound serial {fake}");
        match cloud.submit_task(&body, None).await {
            Ok(t) => println!("/my/task (unbound serial, no PoP): ACCEPTED {}", t.raw),
            Err(e) => println!("/my/task (unbound serial, no PoP): {e}"),
        }
    }
    Ok(())
}
