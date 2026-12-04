//! Printer models: serial-prefix table, series, capabilities.
//!
//! Evidence: `resources/printers/<model_id>.json` of Bambu Studio 02.09.02.62 (`sn_prefix`,
//! `printer_type`, `display_name`, `printer_series`, `printer_arch`, `ftp_folder`,
//! `use_ams_type`), cross-checked with ha-bambulab's prefix table and with the live printers
//! (serial `030…` reports `product_name: "Bambu Lab A1 mini"`, `039…` reports `"Bambu Lab A1"`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Printer family as Bambu Studio groups them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Series {
    /// X1 / X1C / X1E / P2S / X2D / H3C / P3C (`series_x1`).
    X1,
    /// P1P / P1S (`series_p1p`).
    P1,
    /// A1 / A1 mini / A2L bed-slingers (`series_n`).
    N,
    /// H2D / H2S / H2C / H2D Pro (`series_o`).
    O,
    /// Unknown.
    Unknown,
}

/// How the printer's live camera can be reached on the LAN.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanCamera {
    /// TLS JPEG stream on TCP 6000 (A1, A1 mini, P1P, P1S).
    Jpeg6000,
    /// RTSPS on port 322 (`rtsps://bblp:<code>@<ip>:322/streaming/live/1`), X1/P2S/H2 family.
    Rtsps322,
    /// No camera / unknown.
    None,
}

/// Static facts about a printer model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrinterModel {
    /// Bambu's internal model id (`printer_type`, the `printers/<id>.json` file stem), e.g. `N2S`.
    pub id: &'static str,
    /// Marketing name, e.g. `Bambu Lab A1`.
    pub name: &'static str,
    /// Short product name used by the cloud API (`dev_product_name`), e.g. `A1`.
    pub product: &'static str,
    /// First three characters of serials of this model.
    pub sn_prefix: &'static str,
    /// Family.
    pub series: Series,
    /// Bed-slinger (`i3`) rather than CoreXY; affects Y/Z jog direction.
    pub bed_slinger: bool,
    /// FTP folder prefix the official app uses for uploads (`ftp_folder`), `sdcard/` or empty.
    pub ftp_folder: &'static str,
    /// Uses the AMS Lite family (`use_ams_type: f1`).
    pub ams_lite: bool,
    /// LAN live view transport.
    pub lan_camera: LanCamera,
    /// Whether print-start URLs use `file:///sdcard/<name>` (legacy SD printers) instead of
    /// `ftp://<name>`.
    pub legacy_sdcard_url: bool,
}

macro_rules! m {
    ($id:expr, $name:expr, $prod:expr, $pre:expr, $series:expr, $slinger:expr, $ftp:expr, $lite:expr, $cam:expr, $legacy:expr) => {
        PrinterModel {
            id: $id,
            name: $name,
            product: $prod,
            sn_prefix: $pre,
            series: $series,
            bed_slinger: $slinger,
            ftp_folder: $ftp,
            ams_lite: $lite,
            lan_camera: $cam,
            legacy_sdcard_url: $legacy,
        }
    };
}

/// Every model known to Bambu Studio 02.09.02.62.
pub const MODELS: &[PrinterModel] = &[
    m!("BL-P001", "Bambu Lab X1 Carbon", "X1 Carbon", "00M", Series::X1, false, "", false, LanCamera::Rtsps322, true),
    m!("BL-P002", "Bambu Lab X1", "X1", "00W", Series::X1, false, "", false, LanCamera::Rtsps322, true),
    m!("C11", "Bambu Lab P1P", "P1P", "01S", Series::P1, false, "sdcard/", false, LanCamera::Jpeg6000, true),
    m!("C12", "Bambu Lab P1S", "P1S", "01P", Series::P1, false, "sdcard/", false, LanCamera::Jpeg6000, true),
    m!("C13", "Bambu Lab X1E", "X1E", "03W", Series::X1, false, "", false, LanCamera::Rtsps322, true),
    m!("N1", "Bambu Lab A1 mini", "A1 mini", "030", Series::N, true, "sdcard/", true, LanCamera::Jpeg6000, true),
    m!("N2S", "Bambu Lab A1", "A1", "039", Series::N, true, "sdcard/", true, LanCamera::Jpeg6000, true),
    m!("N6", "Bambu Lab X2D", "X2D", "20P", Series::X1, false, "", false, LanCamera::Rtsps322, false),
    m!("N7", "Bambu Lab P2S", "P2S", "22E", Series::X1, false, "", false, LanCamera::Rtsps322, false),
    m!("N9", "Bambu Lab A2L", "A2L", "26A", Series::N, true, "sdcard/", false, LanCamera::Rtsps322, false),
    m!("N10", "Bambu Lab H3C", "H3C", "32X", Series::X1, false, "", false, LanCamera::Rtsps322, false),
    m!("N11", "Bambu Lab P3C", "P3C", "331", Series::X1, false, "", false, LanCamera::Rtsps322, false),
    m!("O1C", "Bambu Lab H2C", "H2C", "31B", Series::O, false, "", false, LanCamera::Rtsps322, false),
    m!("O1D", "Bambu Lab H2D", "H2D", "094", Series::O, false, "", false, LanCamera::Rtsps322, false),
    m!("O1E", "Bambu Lab H2D Pro", "H2D Pro", "239", Series::O, false, "", false, LanCamera::Rtsps322, false),
    m!("O1S", "Bambu Lab H2S", "H2S", "093", Series::O, false, "", false, LanCamera::Rtsps322, false),
];

impl PrinterModel {
    /// Look up a model by serial number prefix (first 3 characters).
    pub fn from_serial(serial: &str) -> Option<&'static PrinterModel> {
        let pre = serial.get(..3)?.to_ascii_uppercase();
        MODELS.iter().find(|m| m.sn_prefix.eq_ignore_ascii_case(&pre))
    }

    /// Look up a model by internal id (`N2S`), marketing name (`Bambu Lab A1`), cloud product
    /// name (`A1 mini`) or SSDP/push `printer_type` (`3DPrinter-X1-Carbon`).
    pub fn from_name(name: &str) -> Option<&'static PrinterModel> {
        let n = name.trim();
        let alias = match n {
            "3DPrinter-X1-Carbon" => "BL-P001",
            "3DPrinter-X1" => "BL-P002",
            "O1C2" => "O1C",
            other => other,
        };
        MODELS.iter().find(|m| {
            m.id.eq_ignore_ascii_case(alias)
                || m.name.eq_ignore_ascii_case(alias)
                || m.product.eq_ignore_ascii_case(alias)
                || format!("Bambu Lab {}", m.product).eq_ignore_ascii_case(alias)
        })
    }

    /// Wiki base for HMS codes, e.g. `https://wiki.bambulab.com/en/a1/troubleshooting/hmscode/`.
    pub fn hms_wiki_slug(&self) -> String {
        self.product.to_ascii_lowercase().replace(' ', "-")
    }
}

/// Capabilities the official app merges into full status reports for a model, from the
/// installed Bambu Studio's `Resources/printers/<id>.json` (`print` sub-object of every
/// firmware block `<=` the running firmware). Returns `None` if the file isn't available.
pub fn model_print_defaults(model_id: &str, firmware: Option<&str>) -> Option<Value> {
    let path = bambu_core::paths::bambu_studio_resources().join("printers").join(format!("{model_id}.json"));
    let text = std::fs::read_to_string(path).ok()?;
    let doc: Value = serde_json::from_str(&text).ok()?;
    let mut keys: Vec<&String> = doc.as_object()?.keys().collect();
    keys.sort();
    let mut out = Value::Object(Default::default());
    for k in keys {
        if firmware.is_none_or(|fw| k.as_str() <= fw)
            && let Some(p) = doc[k].get("print")
        {
            crate::json::deep_merge(&mut out, p);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn serial_prefixes() {
        assert_eq!(PrinterModel::from_serial("0300AAAAAAAAAAA").unwrap().name, "Bambu Lab A1 mini");
        assert_eq!(PrinterModel::from_serial("0391AAAAAAAAAAA").unwrap().name, "Bambu Lab A1");
        assert_eq!(PrinterModel::from_serial("00M09A123456789").unwrap().id, "BL-P001");
        assert!(PrinterModel::from_serial("XYZ").is_none());
    }
    #[test]
    fn names() {
        assert_eq!(PrinterModel::from_name("N2S").unwrap().product, "A1");
        assert_eq!(PrinterModel::from_name("A1 mini").unwrap().id, "N1");
        assert_eq!(PrinterModel::from_name("Bambu Lab A1 mini").unwrap().id, "N1");
        assert_eq!(PrinterModel::from_name("3DPrinter-X1-Carbon").unwrap().id, "BL-P001");
    }
}
