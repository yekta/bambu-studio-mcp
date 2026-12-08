import re, json, subprocess, glob
src = ""
for f in sorted(glob.glob("BambuStudio/src/slic3r/GUI/AgentTools*.cpp")):
    src += open(f).read() + "\n"
# split into tool blocks
pat = re.compile(r'(?:agent_add_tool\(\s*s\s*,\s*|s\.add\(\s*)"([a-z_0-9]+)"')
idx = [(m.start(), m.group(1)) for m in pat.finditer(src)]
cpp = {}
for i,(pos,name) in enumerate(idx):
    end = idx[i+1][0] if i+1 < len(idx) else len(src)
    block = src[pos:end]
    keys = set(re.findall(r'\ba\.(?:has|str|str_or|num|num_or|int_or|boolean_or|get)\(\s*"([a-z_0-9]+)"', block))
    # helpers taking (a) read "id"/"plate" etc.
    if re.search(r'agent_object_index\(\s*a\s*\)', block): keys.add("id")
    if re.search(r'agent_plate_index\(\s*a\s*\)', block): keys.add("plate")
    if 'require_confirm' in block: keys.add("confirm")
    cpp.setdefault(name, set()).update(keys)
tools = json.loads(subprocess.check_output(["./target/release/bambu-studio","tools"]))
rust = {t["name"]: set(t["inputSchema"].get("properties",{}).keys()) for t in tools}
missing = {}
for name, keys in sorted(cpp.items()):
    if name not in rust:
        print(f"APP TOOL NOT IN RUST REGISTRY: {name}  args={sorted(keys)}"); continue
    m = keys - rust[name] - {"confirm"}
    if m: missing[name] = sorted(m)
for name in sorted(rust):
    if name not in cpp and name not in {"ops_list","ops_describe","app_status","app_open","ui_screenshot","settings_search","print_cloud","printer_control"} and not name.startswith(("print_history","calib_","filament_spool")):
        pass
print("\nRUST SCHEMAS MISSING ARGS THE APP ACCEPTS:")
for k,v in missing.items(): print(f"  {k}: {v}")
