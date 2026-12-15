#include "cleanup_core.h"

#include "llama.h"

#include <algorithm>
#include <chrono>
#include <cstring>
#include <thread>

namespace hush_cleanup {

struct CleanupEngine::Impl {
    llama_model* model = nullptr;
    llama_context* ctx = nullptr;
    std::string model_path;
    int ctx_threads = 0;
};

static bool g_backend_initialized = false;

static void silent_log_callback(ggml_log_level, const char*, void*) {}

static int resolve_threads(int requested) {
    if (requested > 0) {
        return std::clamp(requested, 1, 16);
    }
    unsigned int hw = std::thread::hardware_concurrency();
    if (hw == 0) {
        return 2;
    }
    return static_cast<int>(std::clamp(hw, 2u, 6u));
}

static bool abort_callback(void* data) {
    auto* flag = static_cast<std::atomic<bool>*>(data);
    return flag && flag->load(std::memory_order_relaxed);
}

CleanupEngine::CleanupEngine() : impl_(new Impl()) {
    if (!g_backend_initialized) {
        llama_log_set(silent_log_callback, nullptr);
        llama_backend_init();
        g_backend_initialized = true;
    }
}

CleanupEngine::~CleanupEngine() {
    unload();
    delete impl_;
}

bool CleanupEngine::is_loaded() const {
    return impl_->model != nullptr && impl_->ctx != nullptr;
}

std::string CleanupEngine::loaded_path() const {
    return impl_->model_path;
}

void CleanupEngine::cancel() {
    cancel_flag_.store(true, std::memory_order_relaxed);
}

void CleanupEngine::unload() {
    if (impl_->ctx != nullptr) {
        llama_free(impl_->ctx);
        impl_->ctx = nullptr;
    }
    if (impl_->model != nullptr) {
        llama_model_free(impl_->model);
        impl_->model = nullptr;
    }
    impl_->model_path.clear();
    impl_->ctx_threads = 0;
}

bool CleanupEngine::load_model(const std::string& path, int threads, std::string& error_out) {
    int n_threads = resolve_threads(threads);
    if (impl_->model != nullptr && impl_->ctx != nullptr && impl_->model_path == path) {
        if (impl_->ctx_threads != n_threads) {
            llama_set_n_threads(impl_->ctx, n_threads, n_threads);
            impl_->ctx_threads = n_threads;
        }
        return true;
    }

    unload();

    llama_model_params mparams = llama_model_default_params();
    mparams.n_gpu_layers = 0;

    llama_model* model = llama_model_load_from_file(path.c_str(), mparams);
    if (!model) {
        error_out = "Failed to load cleanup GGUF model";
        return false;
    }

    llama_context_params cparams = llama_context_default_params();
    cparams.n_ctx = 2048;
    cparams.n_batch = 512;
    cparams.n_ubatch = 512;
    cparams.n_threads = n_threads;
    cparams.n_threads_batch = n_threads;
    cparams.no_perf = true;

    llama_context* ctx = llama_init_from_model(model, cparams);
    if (!ctx) {
        llama_model_free(model);
        error_out = "Failed to initialize cleanup context";
        return false;
    }

    llama_set_abort_callback(ctx, abort_callback, &cancel_flag_);

    impl_->model = model;
    impl_->ctx = ctx;
    impl_->model_path = path;
    impl_->ctx_threads = n_threads;
    return true;
}

RunResult CleanupEngine::run(
    const std::string& prompt,
    int max_tokens,
    int threads,
    const std::vector<std::string>& stop_strings
) {
    RunResult res;
    auto started = std::chrono::steady_clock::now();
    cancel_flag_.store(false, std::memory_order_relaxed);

    if (!is_loaded()) {
        res.error = "Cleanup model is not loaded";
        return res;
    }

    int n_threads = resolve_threads(threads);
    if (impl_->ctx_threads != n_threads) {
        llama_set_n_threads(impl_->ctx, n_threads, n_threads);
        impl_->ctx_threads = n_threads;
    }

    llama_memory_clear(llama_get_memory(impl_->ctx), true);

    const llama_vocab* vocab = llama_model_get_vocab(impl_->model);
    if (!vocab) {
        res.error = "Model vocabulary unavailable";
        return res;
    }

    bool has_explicit_bos = prompt.rfind("<|startoftext|>", 0) == 0;
    bool add_bos = !has_explicit_bos;

    int est = static_cast<int>(prompt.size()) + 32;
    std::vector<llama_token> tokens(static_cast<size_t>(est));
    int n_prompt = llama_tokenize(
        vocab,
        prompt.c_str(),
        static_cast<int32_t>(prompt.size()),
        tokens.data(),
        static_cast<int32_t>(tokens.size()),
        add_bos,
        true
    );
    if (n_prompt < 0) {
        tokens.resize(static_cast<size_t>(-n_prompt));
        n_prompt = llama_tokenize(
            vocab,
            prompt.c_str(),
            static_cast<int32_t>(prompt.size()),
            tokens.data(),
            static_cast<int32_t>(tokens.size()),
            add_bos,
            true
        );
    }
    if (n_prompt <= 0) {
        res.error = "Failed to tokenize cleanup prompt";
        return res;
    }
    tokens.resize(static_cast<size_t>(n_prompt));

    int n_ctx = static_cast<int>(llama_n_ctx(impl_->ctx));
    if (n_prompt >= n_ctx - 8) {
        res.error = "Transcript exceeds local cleanup context window";
        return res;
    }

    int predict_cap = std::clamp(max_tokens > 0 ? max_tokens : 256, 16, n_ctx - n_prompt - 1);

    const int chunk_size = 512;
    for (int offset = 0; offset < n_prompt; offset += chunk_size) {
        if (cancel_flag_.load(std::memory_order_relaxed)) {
            res.cancelled = true;
            return res;
        }
        int take = std::min(chunk_size, n_prompt - offset);
        llama_batch batch = llama_batch_get_one(tokens.data() + offset, take);
        int rc = llama_decode(impl_->ctx, batch);
        if (cancel_flag_.load(std::memory_order_relaxed)) {
            res.cancelled = true;
            return res;
        }
        if (rc != 0) {
            res.error = "Prompt decode failed";
            return res;
        }
    }

    llama_sampler* sampler = llama_sampler_init_greedy();
    if (!sampler) {
        res.error = "Failed to initialize greedy sampler";
        return res;
    }

    std::string output;
    output.reserve(prompt.size());

    char piece_buf[256];
    for (int i = 0; i < predict_cap; ++i) {
        if (cancel_flag_.load(std::memory_order_relaxed)) {
            llama_sampler_free(sampler);
            res.cancelled = true;
            return res;
        }

        llama_token next_tok = llama_sampler_sample(sampler, impl_->ctx, -1);
        llama_sampler_accept(sampler, next_tok);

        if (llama_vocab_is_eog(vocab, next_tok)) {
            break;
        }

        int n_chars = llama_token_to_piece(vocab, next_tok, piece_buf, sizeof(piece_buf), 0, true);
        if (n_chars > 0) {
            output.append(piece_buf, static_cast<size_t>(n_chars));
        } else if (n_chars < 0) {
            std::string big(static_cast<size_t>(-n_chars), '\0');
            int n2 = llama_token_to_piece(vocab, next_tok, big.data(), static_cast<int32_t>(big.size()), 0, true);
            if (n2 > 0) {
                output.append(big.data(), static_cast<size_t>(n2));
            }
        }

        bool stopped = false;
        for (const auto& stop : stop_strings) {
            if (!stop.empty()) {
                size_t pos = output.find(stop);
                if (pos != std::string::npos) {
                    output.erase(pos);
                    stopped = true;
                    break;
                }
            }
        }
        if (stopped) {
            break;
        }

        llama_batch batch = llama_batch_get_one(&next_tok, 1);
        int rc = llama_decode(impl_->ctx, batch);
        if (cancel_flag_.load(std::memory_order_relaxed)) {
            llama_sampler_free(sampler);
            res.cancelled = true;
            return res;
        }
        if (rc != 0) {
            llama_sampler_free(sampler);
            res.error = "Token decode failed";
            return res;
        }
    }

    llama_sampler_free(sampler);

    auto elapsed = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - started
    ).count();

    res.ok = true;
    res.text = output;
    res.latency_ms = elapsed;
    return res;
}

}
