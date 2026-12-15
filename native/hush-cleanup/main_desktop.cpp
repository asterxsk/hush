#include "cleanup_core.h"

#include <cstdio>
#include <iostream>
#include <sstream>
#include <string>
#include <vector>

static std::string json_escape(const std::string& in) {
    std::string out;
    out.reserve(in.size() + 16);
    for (unsigned char c : in) {
        switch (c) {
            case '"': out += "\\\""; break;
            case '\\': out += "\\\\"; break;
            case '\b': out += "\\b"; break;
            case '\f': out += "\\f"; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            default:
                if (c < 0x20) {
                    char buf[8];
                    std::snprintf(buf, sizeof(buf), "\\u%04x", static_cast<unsigned int>(c));
                    out += buf;
                } else {
                    out.push_back(static_cast<char>(c));
                }
        }
    }
    return out;
}

static bool extract_json_string(const std::string& line, const std::string& key, std::string& out) {
    std::string needle = "\"" + key + "\"";
    size_t pos = line.find(needle);
    if (pos == std::string::npos) return false;
    pos = line.find(':', pos + needle.size());
    if (pos == std::string::npos) return false;
    ++pos;
    while (pos < line.size() && (line[pos] == ' ' || line[pos] == '\t')) ++pos;
    if (pos >= line.size() || line[pos] != '"') return false;
    ++pos;
    out.clear();
    while (pos < line.size()) {
        char c = line[pos++];
        if (c == '"') return true;
        if (c == '\\' && pos < line.size()) {
            char esc = line[pos++];
            switch (esc) {
                case '"': out.push_back('"'); break;
                case '\\': out.push_back('\\'); break;
                case '/': out.push_back('/'); break;
                case 'b': out.push_back('\b'); break;
                case 'f': out.push_back('\f'); break;
                case 'n': out.push_back('\n'); break;
                case 'r': out.push_back('\r'); break;
                case 't': out.push_back('\t'); break;
                case 'u': {
                    if (pos + 4 <= line.size()) {
                        unsigned int code = 0;
                        std::istringstream iss(line.substr(pos, 4));
                        iss >> std::hex >> code;
                        pos += 4;
                        if (code < 0x80) {
                            out.push_back(static_cast<char>(code));
                        } else if (code < 0x800) {
                            out.push_back(static_cast<char>(0xC0 | (code >> 6)));
                            out.push_back(static_cast<char>(0x80 | (code & 0x3F)));
                        } else {
                            out.push_back(static_cast<char>(0xE0 | (code >> 12)));
                            out.push_back(static_cast<char>(0x80 | ((code >> 6) & 0x3F)));
                            out.push_back(static_cast<char>(0x80 | (code & 0x3F)));
                        }
                    }
                    break;
                }
                default: out.push_back(esc); break;
            }
        } else {
            out.push_back(c);
        }
    }
    return false;
}

static int extract_json_int(const std::string& line, const std::string& key, int fallback) {
    std::string needle = "\"" + key + "\"";
    size_t pos = line.find(needle);
    if (pos == std::string::npos) return fallback;
    pos = line.find(':', pos + needle.size());
    if (pos == std::string::npos) return fallback;
    ++pos;
    while (pos < line.size() && (line[pos] == ' ' || line[pos] == '\t')) ++pos;
    if (pos >= line.size()) return fallback;
    char* end = nullptr;
    long val = std::strtol(line.c_str() + pos, &end, 10);
    if (end == line.c_str() + pos) return fallback;
    return static_cast<int>(val);
}

static void write_line(const std::string& payload) {
    std::cout << payload << '\n' << std::flush;
}

int main() {
    std::ios::sync_with_stdio(false);
    std::cin.tie(nullptr);

    hush_cleanup::CleanupEngine engine;
    const std::vector<std::string> default_stops = {"###", "<|im_end|>"};

    std::string line;
    while (std::getline(std::cin, line)) {
        if (!line.empty() && line.back() == '\r') {
            line.pop_back();
        }
        if (line.empty()) continue;

        std::string cmd;
        if (!extract_json_string(line, "cmd", cmd)) {
            write_line("{\"ok\":false,\"error\":\"Missing cmd\"}");
            continue;
        }

        if (cmd == "ping") {
            write_line("{\"ok\":true}");
        } else if (cmd == "load") {
            std::string path;
            if (!extract_json_string(line, "path", path) || path.empty()) {
                write_line("{\"ok\":false,\"error\":\"Missing path\"}");
                continue;
            }
            int threads = extract_json_int(line, "threads", 0);
            std::string err;
            if (engine.load_model(path, threads, err)) {
                write_line("{\"ok\":true}");
            } else {
                write_line("{\"ok\":false,\"error\":\"" + json_escape(err) + "\"}");
            }
        } else if (cmd == "clean") {
            std::string path;
            std::string prompt;
            int threads = extract_json_int(line, "threads", 0);
            int max_tokens = extract_json_int(line, "max_tokens", 256);
            if (!extract_json_string(line, "prompt", prompt)) {
                write_line("{\"ok\":false,\"error\":\"Missing prompt\"}");
                continue;
            }
            if (extract_json_string(line, "path", path) && !path.empty()) {
                std::string err;
                if (!engine.load_model(path, threads, err)) {
                    write_line("{\"ok\":false,\"error\":\"" + json_escape(err) + "\"}");
                    continue;
                }
            }
            auto res = engine.run(prompt, max_tokens, threads, default_stops);
            if (res.ok) {
                write_line(
                    "{\"ok\":true,\"text\":\"" + json_escape(res.text) +
                    "\",\"latency_ms\":" + std::to_string(res.latency_ms) + "}"
                );
            } else {
                write_line(
                    "{\"ok\":false,\"cancelled\":" + std::string(res.cancelled ? "true" : "false") +
                    ",\"error\":\"" + json_escape(res.error) + "\"}"
                );
            }
        } else if (cmd == "unload") {
            engine.unload();
            write_line("{\"ok\":true}");
        } else if (cmd == "quit") {
            engine.unload();
            write_line("{\"ok\":true}");
            break;
        } else {
            write_line("{\"ok\":false,\"error\":\"Unknown cmd\"}");
        }
    }

    return 0;
}
