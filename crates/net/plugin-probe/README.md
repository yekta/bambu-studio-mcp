# plugin-probe

Loads Bambu Lab's closed networking plugin (`~/Library/Application Support/BambuStudio/plugins/libbambu_networking.dylib`,
agent 02.09.02.50) from a **self-built, ad-hoc signed host**, exactly the way Bambu Studio's
`src/slic3r/Utils/NetworkAgent.cpp` / `GUI_App::on_init_network` do, and reports what works.
Typedefs mirror `NetworkAgent.hpp`; `bambu_networking.hpp` is copied from Bambu Studio v02.09.02.62 (AGPL).

```sh
./build.sh                                   # -> /tmp/bambu-net/probe/{plugin-probe, PluginProbe.app}
cd ~/Library/Application\ Support/BambuStudio  # run from the data dir
/tmp/bambu-net/probe/plugin-probe --serial <idle serial>                       # cloud: login, devices, MQTT, signed read-only query
PROBE_ACCESS_CODE=... plugin-probe --serial <sn> --ip <ip> --lan              # LAN MQTT via the plugin
plugin-probe --sd-test file.gcode.3mf     # start_send_gcode_to_sdcard -> fake FTP on 127.0.0.1 (python3 fake_ftp.py 21 log)
plugin-probe --cloud-print-test f.3mf --fake-dev 030FAKE00000000  # start_print to an UNBOUND serial
plugin-probe --fake-broker 127.0.0.1:1883 # privileged command -> fake MQTT broker only (python3 fake_broker.py 1883 log canned.jsonl leaf.pem)
```

Safety: the only messages sent to real printers are `pushall`, `get_version` and the read-only
`print.extrusion_cali_get` (PA table query). Print-start tests only target localhost fakes or an
unbound serial. Secrets are redacted from all output. Results: see `docs/net.md` ("Official plugin").

The plugin's own log is `log/debug_network_<ts>.log.enc` (AES-128-ECB, key per OpenBambuAPI):
`openssl enc -d -aes-128-ecb -K $(printf yyuBcftO2jkZeucy | xxd -p) -nopad -in <file> | tr -d '\0'`.
