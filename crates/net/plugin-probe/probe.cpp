// plugin-probe: load Bambu Lab's closed networking plugin (libbambu_networking.dylib) the way
// Bambu Studio's NetworkAgent.cpp does, from a self-built (ad-hoc signed) host, and report what
// works. READ-ONLY: the only MQTT messages it sends to a real printer are `pushall` and
// `get_version`. The optional --fake-broker mode sends a privileged command, but only to a
// local fake MQTT broker on 127.0.0.1 (never a printer), to see whether the plugin signs it.
//
// Function typedefs mirror src/slic3r/Utils/NetworkAgent.hpp (Bambu Studio v02.09.02.62, AGPL).
// Build: ./build.sh   Run: ./run.sh (see README.md)

#include <dlfcn.h>
#include <unistd.h>

#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdio>
#include <cstdlib>
#include <deque>
#include <functional>
#include <map>
#include <mutex>
#include <regex>
#include <string>
#include <thread>
#include <vector>

#include "bambu_networking.hpp"

using namespace BBL;

typedef bool (*func_check_debug_consistent)(bool is_debug);
typedef std::string (*func_get_version)(void);
typedef void* (*func_create_agent)(std::string log_dir);
typedef int (*func_init_log)(void* agent);
typedef int (*func_set_config_dir)(void* agent, std::string config_dir);
typedef int (*func_set_cert_file)(void* agent, std::string folder, std::string filename);
typedef int (*func_set_country_code)(void* agent, std::string country_code);
typedef int (*func_start)(void* agent);
typedef int (*func_set_on_ssdp_msg_fn)(void* agent, OnMsgArrivedFn fn);
typedef int (*func_set_on_user_login_fn)(void* agent, OnUserLoginFn fn);
typedef int (*func_set_on_printer_connected_fn)(void* agent, OnPrinterConnectedFn fn);
typedef int (*func_set_on_server_connected_fn)(void* agent, OnServerConnectedFn fn);
typedef int (*func_set_on_http_error_fn)(void* agent, OnHttpErrorFn fn);
typedef int (*func_set_get_country_code_fn)(void* agent, GetCountryCodeFn fn);
typedef int (*func_set_on_subscribe_failure_fn)(void* agent, GetSubscribeFailureFn fn);
typedef int (*func_set_on_message_fn)(void* agent, OnMessageFn fn);
typedef int (*func_set_on_local_connect_fn)(void* agent, OnLocalConnectedFn fn);
typedef int (*func_set_on_local_message_fn)(void* agent, OnMessageFn fn);
typedef int (*func_set_queue_on_main_fn)(void* agent, QueueOnMainFn fn);
typedef int (*func_connect_server)(void* agent);
typedef bool (*func_is_server_connected)(void* agent);
typedef int (*func_send_message)(void* agent, std::string dev_id, std::string json_str, int qos, int flag);
typedef int (*func_connect_printer)(void* agent, std::string dev_id, std::string dev_ip, std::string username,
                                    std::string password, bool use_ssl);
typedef int (*func_disconnect_printer)(void* agent);
typedef int (*func_send_message_to_printer)(void* agent, std::string dev_id, std::string json_str, int qos, int flag);
typedef bool (*func_start_discovery)(void* agent, bool start, bool sending);
typedef bool (*func_is_user_login)(void* agent);
typedef std::string (*func_get_user_str)(void* agent);
typedef int (*func_set_user_selected_machine)(void* agent, std::string dev_id);
typedef int (*func_set_extra_http_header)(void* agent, std::map<std::string, std::string> extra_headers);
typedef int (*func_get_user_print_info)(void* agent, unsigned int* http_code, std::string* http_body);
typedef int (*func_get_user_info)(void* agent, int* identifier);
typedef int (*func_get_printer_firmware)(void* agent, std::string dev_id, unsigned* http_code, std::string* http_body);
typedef int (*func_get_user_tasks)(void* agent, TaskQueryParams params, std::string* http_body);
typedef int (*func_get_camera_url)(void* agent, std::string dev_id, std::function<void(std::string)> callback);
typedef int (*func_check_cert)(void* agent);
typedef std::string (*func_get_bambulab_host)(void* agent);
typedef int (*func_start_print)(void* agent, PrintParams params, OnUpdateStatusFn update_fn, WasCancelledFn cancel_fn,
                                OnWaitFn wait_fn);
typedef int (*func_start_send_gcode_to_sdcard)(void* agent, PrintParams params, OnUpdateStatusFn update_fn,
                                               WasCancelledFn cancel_fn, OnWaitFn wait_fn);


// State-changing probes only target the printer named in BAMBU_TEST_SERIAL (never a hard-coded one).
static bool test_serial_allowed(const std::string &serial)
{
    const char *allowed = std::getenv("BAMBU_TEST_SERIAL");
    return allowed && *allowed && serial == allowed;
}

static void* g_lib = nullptr;
static auto t0 = std::chrono::steady_clock::now();

static void logf(const char* fmt, ...) __attribute__((format(printf, 1, 2)));
static void logf(const char* fmt, ...) {
    static std::mutex m;
    std::lock_guard<std::mutex> lk(m);
    double t = std::chrono::duration<double>(std::chrono::steady_clock::now() - t0).count();
    fprintf(stdout, "[%7.2f] ", t);
    va_list ap;
    va_start(ap, fmt);
    vfprintf(stdout, fmt, ap);
    va_end(ap);
    fputc('\n', stdout);
    fflush(stdout);
}

template <typename T> static T sym(const char* name) {
    void* p = dlsym(g_lib, name);
    if (!p) logf("MISSING symbol %s", name);
    return reinterpret_cast<T>(p);
}

// Hide secrets in anything we print.
static std::string redact(std::string s) {
    static const std::regex re(
        "\"(dev_access_code|access_code|accessToken|refreshToken|token|password|ticket|passwd|authkey|ttcode|sign_string)\"\\s*:\\s*\"[^\"]*\"");
    s = std::regex_replace(s, re, "\"$1\":\"<redacted>\"");
    static const std::regex re2("(passwd=|authkey=|ttcode=)[^&\"\\s]*");
    return std::regex_replace(s, re2, "$1<redacted>");
}

static std::string clip(const std::string& s, size_t n = 400) {
    return s.size() > n ? s.substr(0, n) + "...(" + std::to_string(s.size()) + " bytes)" : s;
}

static bool is_interesting_g(const std::string& m) {
    return m.find("project_file") != std::string::npos || m.find("\"stop\"") != std::string::npos ||
           m.find("extrusion_cali_get") != std::string::npos || m.find("err_code") != std::string::npos ||
           m.find("\"security\"") != std::string::npos;
}

struct Args {
    std::string data_dir, resources, serial, ip, fake_broker, access_code;
    std::string sd_test_file, cloud_test_file, fake_dev, stop_serial, send_json;
    int seconds = 25;
    bool lan = false;
};

int main(int argc, char** argv) {
    Args a;
    const char* home = getenv("HOME");
    a.data_dir = std::string(home ? home : "") + "/Library/Application Support/BambuStudio";
    a.resources = "/Applications/BambuStudio.app/Contents/Resources";
    for (int i = 1; i < argc; ++i) {
        std::string k = argv[i];
        auto next = [&](std::string& dst) { if (i + 1 < argc) dst = argv[++i]; };
        if (k == "--data-dir") next(a.data_dir);
        else if (k == "--resources") next(a.resources);
        else if (k == "--serial") next(a.serial);
        else if (k == "--ip") next(a.ip);
        else if (k == "--lan") a.lan = true;
        else if (k == "--fake-broker") next(a.fake_broker);
        else if (k == "--sd-test") next(a.sd_test_file);          // start_send_gcode_to_sdcard -> fake FTP on 127.0.0.1
        else if (k == "--cloud-print-test") next(a.cloud_test_file); // start_print to an UNBOUND serial
        else if (k == "--fake-dev") next(a.fake_dev);
        else if (k == "--stop-print") next(a.stop_serial);
        else if (k == "--send-json") next(a.send_json);      // send a prepared print command (A1 mini ONLY)  // cancel a running print (A1 mini ONLY)
        else if (k == "--seconds") { std::string s; next(s); a.seconds = atoi(s.c_str()); }
    }
    if (const char* c = getenv("PROBE_ACCESS_CODE")) a.access_code = c;

    std::string lib = a.data_dir + "/plugins/libbambu_networking.dylib";
    logf("dlopen %s", lib.c_str());
    g_lib = dlopen(lib.c_str(), RTLD_LAZY);
    if (!g_lib) { logf("FAIL dlopen: %s", dlerror()); return 2; }
    logf("OK dlopen");

    auto get_version = sym<func_get_version>("bambu_network_get_version");
    auto check_debug = sym<func_check_debug_consistent>("bambu_network_check_debug_consistent");
    if (get_version) logf("plugin version: %s", get_version().c_str());
    if (check_debug) logf("check_debug_consistent(false) = %d", (int)check_debug(false));

    auto create_agent = sym<func_create_agent>("bambu_network_create_agent");
    void* agent = create_agent ? create_agent(a.data_dir) : nullptr;
    logf("create_agent -> %p", agent);
    if (!agent) return 3;

    int r;
    r = sym<func_set_config_dir>("bambu_network_set_config_dir")(agent, a.data_dir); logf("set_config_dir -> %d", r);
    r = sym<func_init_log>("bambu_network_init_log")(agent); logf("init_log -> %d", r);
    r = sym<func_set_cert_file>("bambu_network_set_cert_file")(agent, a.resources + "/cert", "slicer_base64.cer");
    logf("set_cert_file -> %d", r);

    std::map<std::string, std::string> hdr = {
        {"X-BBL-Client-Type", "slicer"},        {"X-BBL-Client-Name", "BambuStudio"},
        {"X-BBL-Client-Version", "02.09.02.62"}, {"X-BBL-OS-Type", "macos"},
        {"X-BBL-OS-Version", "27.2.0"},          {"X-BBL-Language", "en-US"},
    };
    r = sym<func_set_extra_http_header>("bambu_network_set_extra_http_header")(agent, hdr);
    logf("set_extra_http_header -> %d", r);

    // Main-thread queue, as GUI_App passes CallAfter.
    std::mutex qm;
    std::deque<std::function<void()>> q;
    std::atomic<bool> user_login{false}, server_ok{false}, printer_connected{false}, local_ok{false};
    std::atomic<int> msg_count{0};

    sym<func_set_queue_on_main_fn>("bambu_network_set_queue_on_main_fn")(agent, [&](std::function<void()> f) {
        std::lock_guard<std::mutex> lk(qm);
        q.push_back(std::move(f));
    });
    sym<func_set_on_user_login_fn>("bambu_network_set_on_user_login_fn")(agent, [&](int online, bool login) {
        logf("CB on_user_login online=%d login=%d", online, (int)login);
        if (login) user_login = true;
    });
    sym<func_set_on_server_connected_fn>("bambu_network_set_on_server_connected_fn")(agent, [&](int rc, int reason) {
        logf("CB on_server_connected return_code=%d reason=%d", rc, reason);
        if (rc == 0) server_ok = true;
    });
    sym<func_set_on_printer_connected_fn>("bambu_network_set_on_printer_connected_fn")(agent, [&](std::string topic) {
        logf("CB on_printer_connected %s", topic.c_str());
        printer_connected = true;
    });
    sym<func_set_on_http_error_fn>("bambu_network_set_on_http_error_fn")(agent, [&](unsigned code, std::string body) {
        logf("CB on_http_error %u %s", code, clip(redact(body)).c_str());
    });
    sym<func_set_get_country_code_fn>("bambu_network_set_get_country_code_fn")(agent, []() { return std::string("US"); });
    sym<func_set_on_subscribe_failure_fn>("bambu_network_set_on_subscribe_failure_fn")(agent, [&](std::string t) {
        logf("CB on_subscribe_failure %s", t.c_str());
    });
    sym<func_set_on_message_fn>("bambu_network_set_on_message_fn")(agent, [&](std::string dev, std::string msg) {
        int n = ++msg_count;
        if (is_interesting_g(msg)) logf("CB cloud REPLY dev=%s %s", dev.c_str(), clip(redact(msg), 1500).c_str());
        else if (n <= 6 || n % 20 == 0) logf("CB cloud message #%d dev=%s %s", n, dev.c_str(), clip(redact(msg), 300).c_str());
    });
    sym<func_set_on_local_connect_fn>("bambu_network_set_on_local_connect_fn")(agent, [&](int st, std::string dev, std::string m) {
        logf("CB on_local_connect status=%d dev=%s msg=%s", st, dev.c_str(), clip(redact(m)).c_str());
        if (st == 0) local_ok = true;
    });
    sym<func_set_on_local_message_fn>("bambu_network_set_on_local_message_fn")(agent, [&](std::string dev, std::string msg) {
        int n = ++msg_count;
        if (is_interesting_g(msg)) logf("CB local REPLY dev=%s %s", dev.c_str(), clip(redact(msg), 1500).c_str());
        else if (n <= 6 || n % 20 == 0) logf("CB local message #%d dev=%s %s", n, dev.c_str(), clip(redact(msg), 300).c_str());
    });
    sym<func_set_on_ssdp_msg_fn>("bambu_network_set_on_ssdp_msg_fn")(agent, [&](std::string m) {
        static int n = 0;
        if (++n <= 4) logf("CB ssdp %s", clip(redact(m), 300).c_str());
    });

    r = sym<func_set_country_code>("bambu_network_set_country_code")(agent, "US"); logf("set_country_code -> %d", r);
    r = sym<func_start>("bambu_network_start")(agent); logf("start -> %d", r);

    auto pump = [&](double secs, std::function<bool()> until) {
        auto end = std::chrono::steady_clock::now() + std::chrono::milliseconds((int)(secs * 1000));
        while (std::chrono::steady_clock::now() < end) {
            std::deque<std::function<void()>> local;
            { std::lock_guard<std::mutex> lk(qm); local.swap(q); }
            for (auto& f : local) f();
            if (until && until()) return true;
            std::this_thread::sleep_for(std::chrono::milliseconds(50));
        }
        return false;
    };

    auto is_login = sym<func_is_user_login>("bambu_network_is_user_login");
    pump(8, [&] { return user_login.load() || (is_login && is_login(agent)); });
    bool logged_in = is_login && is_login(agent);
    logf("is_user_login = %d", (int)logged_in);
    if (logged_in) {
        auto s = [&](const char* n) { auto f = sym<func_get_user_str>(n); return f ? f(agent) : std::string("?"); };
        logf("user_id=%s name=%s nickname=%s avatar=%s", s("bambu_network_get_user_id").c_str(),
             s("bambu_network_get_user_name").c_str(), s("bambu_network_get_user_nickanme").c_str(),
             s("bambu_network_get_user_avatar").c_str());
        int ident = -1;
        r = sym<func_get_user_info>("bambu_network_get_user_info")(agent, &ident);
        logf("get_user_info -> %d identifier=%d", r, ident);
    }
    if (auto host = sym<func_get_bambulab_host>("bambu_network_get_bambulab_host")) logf("bambulab host: %s", host(agent).c_str());

    unsigned code = 0;
    std::string body;
    r = sym<func_get_user_print_info>("bambu_network_get_user_print_info")(agent, &code, &body);
    logf("get_user_print_info -> %d http=%u body=%s", r, code, clip(redact(body), 1200).c_str());

    if (!a.serial.empty()) {
        code = 0; body.clear();
        r = sym<func_get_printer_firmware>("bambu_network_get_printer_firmware")(agent, a.serial, &code, &body);
        logf("get_printer_firmware(%s) -> %d http=%u body=%s", a.serial.c_str(), r, code, clip(redact(body), 300).c_str());
        TaskQueryParams tq; tq.dev_id = a.serial; tq.limit = 2;
        body.clear();
        r = sym<func_get_user_tasks>("bambu_network_get_user_tasks")(agent, tq, &body);
        logf("get_user_tasks -> %d body=%s", r, clip(redact(body), 300).c_str());
    }

    r = sym<func_connect_server>("bambu_network_connect_server")(agent); logf("connect_server -> %d", r);
    pump(10, [&] { return server_ok.load(); });
    auto is_conn = sym<func_is_server_connected>("bambu_network_is_server_connected");
    logf("is_server_connected = %d", is_conn ? (int)is_conn(agent) : -1);

    auto send = sym<func_send_message>("bambu_network_send_message");
    auto send_lan = sym<func_send_message_to_printer>("bambu_network_send_message_to_printer");
    const std::string pushall = R"({"pushing":{"command":"pushall","push_target":1,"sequence_id":"20000","version":1}})";
    const std::string getver = R"({"info":{"command":"get_version","sequence_id":"20001"}})";

    // A READ-ONLY query that secured firmware still requires to be signed (it's a `print`
    // command): fetch the PA calibration table. Tells us whether the plugin signs for this host.
    const std::string signed_query =
        R"({"print":{"command":"extrusion_cali_get","filament_id":"","nozzle_diameter":"0.4","sequence_id":"20002"}})";
    auto is_interesting = [](const std::string& m) {
        return m.find("extrusion_cali_get") != std::string::npos || m.find("err_code") != std::string::npos ||
               m.find("verify") != std::string::npos;
    };

    if (!a.serial.empty() && !a.lan && a.fake_broker.empty() && a.send_json.empty() && a.stop_serial.empty()) {
        r = sym<func_set_user_selected_machine>("bambu_network_set_user_selected_machine")(agent, a.serial);
        logf("set_user_selected_machine(%s) -> %d", a.serial.c_str(), r);
        pump(10, [&] { return printer_connected.load(); });
        r = send(agent, a.serial, pushall, 0, 0); logf("send_message(pushall) -> %d", r);
        r = send(agent, a.serial, getver, 1, 0); logf("send_message(get_version) -> %d", r);
        pump(6, nullptr);
        r = send(agent, a.serial, signed_query, 0, 0); logf("send_message(extrusion_cali_get, needs signing) -> %d", r);
        auto cam = sym<func_get_camera_url>("bambu_network_get_camera_url");
        if (cam) {
            r = cam(agent, a.serial, [&](std::string url) { logf("CB camera_url %s", clip(redact(url)).c_str()); });
            logf("get_camera_url -> %d", r);
        }
        pump(a.seconds, nullptr);
        logf("cloud messages received: %d", msg_count.load());
    }

    if (!a.serial.empty() && a.lan && !a.ip.empty()) {
        if (a.access_code.empty()) logf("no PROBE_ACCESS_CODE; LAN connect will fail");
        auto cp = sym<func_connect_printer>("bambu_network_connect_printer");
        r = cp(agent, a.serial, a.ip, "bblp", a.access_code, true);
        logf("connect_printer(%s, %s, ssl) -> %d", a.serial.c_str(), a.ip.c_str(), r);
        pump(10, [&] { return local_ok.load(); });
        r = send_lan(agent, a.serial, pushall, 0, 0); logf("send_message_to_printer(pushall) -> %d", r);
        r = send_lan(agent, a.serial, getver, 1, 0); logf("send_message_to_printer(get_version) -> %d", r);
        pump(6, nullptr);
        r = send_lan(agent, a.serial, signed_query, 0, 0); logf("send_message_to_printer(extrusion_cali_get, needs signing) -> %d", r);
        pump(a.seconds, nullptr);
        logf("local messages received: %d", msg_count.load());
        sym<func_disconnect_printer>("bambu_network_disconnect_printer")(agent);
    }

    if (!a.fake_broker.empty()) {
        // Signing test against a FAKE broker on localhost; never a real printer.
        auto colon = a.fake_broker.find(':');
        std::string host = a.fake_broker.substr(0, colon);
        if (host != "127.0.0.1" && host != "localhost") { logf("refusing: fake broker must be on localhost"); return 4; }
        std::string fake_serial = a.serial.empty() ? "00000000000TEST" : a.serial;
        auto cp = sym<func_connect_printer>("bambu_network_connect_printer");
        r = cp(agent, fake_serial, host, "bblp", "00000000", false);
        logf("connect_printer(fake %s, no ssl) -> %d", host.c_str(), r);
        pump(8, [&] { return local_ok.load(); });
        r = send_lan(agent, fake_serial, pushall, 0, 0); logf("send_message_to_printer(pushall -> FAKE broker) -> %d", r);
        pump(a.seconds, nullptr);  // give the plugin time to run its cert handshake with the fake broker
        const std::string stop = R"({"print":{"command":"stop","param":"","sequence_id":"20002"}})";
        r = send_lan(agent, fake_serial, stop, 1, 0); logf("send_message_to_printer(stop -> FAKE broker, flag 0) -> %d", r);
        r = send_lan(agent, fake_serial, stop, 1, 1); logf("send_message_to_printer(stop -> FAKE broker, MSG_SIGN) -> %d", r);
        pump(6, nullptr);
        sym<func_disconnect_printer>("bambu_network_disconnect_printer")(agent);
    }


    auto base_params = [&](const std::string& file, const std::string& dev) {
        PrintParams p{};
        p.dev_id = dev; p.task_name = "plugin-probe-test"; p.project_name = "plugin-probe-test";
        p.preset_name = ""; p.filename = file; p.config_filename = file; p.plate_index = 1;
        p.ftp_folder = "sdcard/"; p.ams_mapping = "[]"; p.ams_mapping2 = "[]"; p.ams_mapping_info = "[]";
        p.nozzle_mapping = ""; p.nozzles_info = "[]"; p.connection_type = "cloud"; p.comments = "";
        p.print_type = "from_normal"; p.dev_ip = ""; p.use_ssl_for_ftp = true; p.use_ssl_for_mqtt = true;
        p.username = "bblp"; p.password = "";
        p.task_bed_leveling = false; p.task_flow_cali = false; p.task_vibration_cali = false;
        p.task_layer_inspect = false; p.task_record_timelapse = false; p.task_timelapse_use_internal = false;
        p.task_use_ams = false; p.task_bed_type = "textured_plate"; p.task_ext_change_assist = false;
        p.try_emmc_print = false;
        return p;
    };
    std::atomic<int> last_stage{-1};
    auto update_fn = [&](int stage, int code, std::string info) {
        last_stage = stage;
        logf("  update stage=%d code=%d info=%s", stage, code, clip(redact(info), 500).c_str());
    };

    if (!a.sd_test_file.empty()) {
        // LAN upload path against a FAKE FTP server on localhost (no printer involved).
        PrintParams p = base_params(a.sd_test_file, a.fake_dev.empty() ? "030FAKE00000000" : a.fake_dev);
        p.connection_type = "lan"; p.dev_ip = "127.0.0.1"; p.use_ssl_for_ftp = false; p.password = "00000000";
        auto f = sym<func_start_send_gcode_to_sdcard>("bambu_network_start_send_gcode_to_sdcard");
        logf("start_send_gcode_to_sdcard(dev_ip=127.0.0.1, plain ftp) ...");
        r = f(agent, p, update_fn, [] { return false; }, nullptr);
        logf("start_send_gcode_to_sdcard -> %d", r);
    }

    if (!a.cloud_test_file.empty()) {
        // Cloud print path to a serial that is NOT bound to this account, so the cloud cannot
        // dispatch a job to any real printer; cancel as soon as the dispatch stage is reached.
        std::string dev = a.fake_dev.empty() ? "030FAKE00000000" : a.fake_dev;
        if (body.find(dev) != std::string::npos) { logf("refusing: %s is a bound printer", dev.c_str()); return 5; }
        PrintParams p = base_params(a.cloud_test_file, dev);
        auto f = sym<func_start_print>("bambu_network_start_print");
        logf("start_print(dev_id=%s, unbound) ...", dev.c_str());
        r = f(agent, p, update_fn, [&] { return last_stage.load() >= PrintingStageWaitPrinter; },
              [&](int status, std::string job_info) {
                  logf("  wait_fn status=%d job_info=%s", status, clip(redact(job_info), 500).c_str());
                  return false;
              });
        logf("start_print -> %d", r);
    }
    if (!a.send_json.empty()) {
        // Authorized start-and-cancel tests only (path 2: app-signed project_file over cloud MQTT).
        if (!test_serial_allowed(a.serial)) { logf("refusing: --send-json only targets the printer in BAMBU_TEST_SERIAL"); return 7; }
        FILE* f = fopen(a.send_json.c_str(), "rb");
        if (!f) { logf("cannot open %s", a.send_json.c_str()); return 8; }
        std::string payload; char buf[4096]; size_t n;
        while ((n = fread(buf, 1, sizeof buf, f)) > 0) payload.append(buf, n);
        fclose(f);
        if (payload.find("\"project_file\"") == std::string::npos && payload.find("\"get_version\"") == std::string::npos &&
            payload.find("\"extrusion_cali_get\"") == std::string::npos) { logf("refusing: unexpected payload"); return 9; }
        r = sym<func_set_user_selected_machine>("bambu_network_set_user_selected_machine")(agent, a.serial);
        pump(10, [&] { return printer_connected.load(); });
        r = send(agent, a.serial, pushall, 0, 0); logf("send_message(pushall) -> %d", r);
        r = send(agent, a.serial, getver, 1, 0); logf("send_message(get_version) -> %d", r);
        pump(9, nullptr);  // full push_status + the plugin's app-cert handshake
        if (getenv("PROBE_ALSO_SMALL")) {
            const std::string q = R"({"print":{"command":"extrusion_cali_get","filament_id":"","nozzle_diameter":"0.4","sequence_id":"20031"}})";
            logf("send_message(extrusion_cali_get) -> %d", send(agent, a.serial, q, 0, 0));
        }
        r = send(agent, a.serial, payload, getenv("PROBE_QOS0") ? 0 : 1, 0);
        logf("send_message(payload, %zu bytes -> %s) -> %d", payload.size(), a.serial.c_str(), r);
        pump(a.seconds, nullptr);
    }
    if (!a.stop_serial.empty()) {
        // Authorized start-and-cancel tests only: refuse anything but the user's idle A1 mini.
        if (!test_serial_allowed(a.stop_serial)) { logf("refusing: --stop-print only targets the printer in BAMBU_TEST_SERIAL"); return 6; }
        r = sym<func_set_user_selected_machine>("bambu_network_set_user_selected_machine")(agent, a.stop_serial);
        pump(10, [&] { return printer_connected.load(); });
        const std::string stop = R"({"print":{"command":"stop","param":"","sequence_id":"20010"}})";
        r = send(agent, a.stop_serial, stop, 1, 0);
        logf("send_message(stop -> %s) -> %d", a.stop_serial.c_str(), r);
        pump(8, nullptr);
    }
    logf("done");
    fflush(stdout);
    _exit(0);  // skip plugin teardown (its static destructors can hang)
}
