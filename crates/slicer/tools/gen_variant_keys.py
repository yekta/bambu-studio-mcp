#!/usr/bin/env python3
"""Extract the extruder-variant key sets and filament override keys from PrintConfig.cpp.

These sets drive how a child preset's vector values are merged onto its parent
per extruder variant (DynamicPrintConfig::update_diff_values_to_child_config).

usage: python3 -I gen_variant_keys.py --src reference/BambuStudio --out crates/slicer/data/variant_keys.json
"""
import argparse, json, re, pathlib

SETS = ["print_options_with_variant", "filament_options_with_variant",
        "printer_options_with_variant_1", "printer_options_with_variant_2"]

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--src", required=True)
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    text = (pathlib.Path(a.src) / "src/libslic3r/PrintConfig.cpp").read_text()
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    text = re.sub(r"//[^\n]*", "", text)
    out = {}
    for name in SETS:
        m = re.search(r"std::set<std::string>\s+" + name + r"\s*=\s*\{(.*?)\};", text, re.S)
        if not m:
            raise SystemExit("not found: " + name)
        out[name] = re.findall(r'"([^"]+)"', m.group(1))
    m = re.search(r"std::vector<std::string>\s+filament_extruder_override_keys\s*=\s*\{(.*?)\};", text, re.S)
    if not m:
        raise SystemExit("not found: filament_extruder_override_keys")
    # is_filament_extruder_override_key() also accepts filament_retract_length_nc
    out["filament_extruder_override_keys"] = re.findall(r'"([^"]+)"', m.group(1)) + ["filament_retract_length_nc"]
    pathlib.Path(a.out).write_text(json.dumps(out, indent=1) + "\n")

if __name__ == "__main__":
    main()
