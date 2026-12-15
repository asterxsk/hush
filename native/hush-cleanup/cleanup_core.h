#pragma once

#include <atomic>
#include <string>
#include <vector>

namespace hush_cleanup {

struct RunResult {
    bool ok = false;
    bool cancelled = false;
    std::string text;
    std::string error;
    long long latency_ms = 0;
};

class CleanupEngine {
public:
    CleanupEngine();
    ~CleanupEngine();

    CleanupEngine(const CleanupEngine&) = delete;
    CleanupEngine& operator=(const CleanupEngine&) = delete;

    bool load_model(const std::string& path, int threads, std::string& error_out);
    void unload();
    bool is_loaded() const;
    std::string loaded_path() const;
    void cancel();
    RunResult run(
        const std::string& prompt,
        int max_tokens,
        int threads,
        const std::vector<std::string>& stop_strings
    );

private:
    struct Impl;
    Impl* impl_;
    std::atomic<bool> cancel_flag_{false};
};

}
