# Opt-in only. whisper-decode.cmake has verified the pinned source digest.
if(NOT SOTTO_TURBO_VK MATCHES "^(SPLIT|PACKED|MIXED)$")
    message(FATAL_ERROR "Unknown SOTTO_TURBO_VK build profile")
endif()
configure_file("${CMAKE_CURRENT_LIST_DIR}/../desktop/src-tauri/native/whisper/turbo-vulkan.hpp"
    "${CMAKE_CURRENT_BINARY_DIR}/turbo-vulkan.hpp" COPYONLY)
if(MSVC AND NOT BUILD_SHARED_LIBS)
    add_executable(sotto-turbo-test EXCLUDE_FROM_ALL
        "${CMAKE_CURRENT_LIST_DIR}/../desktop/src-tauri/native/whisper/check-turbo.cpp")
    target_include_directories(sotto-turbo-test PRIVATE "${CMAKE_CURRENT_BINARY_DIR}" "${dir}/../include")
    target_link_libraries(sotto-turbo-test PRIVATE ggml ggml-vulkan)
    add_custom_target(sotto-check-turbo
        COMMAND sotto-turbo-test
        COMMAND "${CMAKE_COMMAND}" -E env GGML_VK_DISABLE_COOPMAT=1 GGML_VK_DISABLE_COOPMAT2=1
            "$<TARGET_FILE:sotto-turbo-test>" --expect-split
        DEPENDS sotto-turbo-test VERBATIM)
endif()
if(SOTTO_TURBO_VK MATCHES "^(PACKED|MIXED)$")
    string(PREPEND source "#define SOTTO_PACKED_ENCODER 1\n")
endif()
string(REPLACE [=[    whisper_sched sched_encode;]=]
    [=[    bool sotto_turbo = false;
    bool sotto_packed = false;
    whisper_sched sched_encode;]=] source "${source}")
string(REPLACE [=[    // at this point, we don't know yet how many decoders will be used]=]
    [=[    state->sotto_turbo = sotto_turbo_device(*ctx, ggml_backend_get_device(state->backends.front()));
    // at this point, we don't know yet how many decoders will be used]=] source "${source}")
string(REPLACE [=[static bool whisper_model_load(struct whisper_model_loader * loader,]=]
    [=[#include "turbo-vulkan.hpp"

static bool whisper_model_load(struct whisper_model_loader * loader,]=] source "${source}")
string(REPLACE [=[    WHISPER_ASSERT(!!kv_pad.buffer);]=]
    [=[    WHISPER_ASSERT(wstate.sotto_turbo || !!kv_pad.buffer);]=] source "${source}")
string(REPLACE [=[            if (wctx.params.flash_attn) {
                ggml_build_forward_expand(gf, ggml_cpy(ctx0, Kcur,]=]
    [=[            if (wstate.sotto_turbo && n_ctx == hparams.n_audio_ctx) {
                cur = sotto_turbo_attention(ctx0, wstate, Q, Kcur, Vcur, KQscale);
            } else if (wctx.params.flash_attn) {
                ggml_build_forward_expand(gf, ggml_cpy(ctx0, Kcur,]=] source "${source}")
string(REPLACE [=[    if (!whisper_kv_cache_init(state->kv_pad,]=]
    [=[    if (!state->sotto_turbo) {
    if (!whisper_kv_cache_init(state->kv_pad,]=] source "${source}")
string(REPLACE [=[    // [EXPERIMENTAL] Token-level timestamps with DTW
    if (ctx->params.dtw_token_timestamps) {]=]
    [=[    }

    // [EXPERIMENTAL] Token-level timestamps with DTW
    if (ctx->params.dtw_token_timestamps) {]=] source "${source}")
string(REPLACE [=[        whisper_kv_cache_free(state->kv_pad);]=]
    [=[        if (state->kv_pad.buffer) whisper_kv_cache_free(state->kv_pad);]=] source "${source}")
string(REPLACE [=[    sched = ggml_backend_sched_new(backends.data(),]=]
    [=[    if (!sched) sched = ggml_backend_sched_new(backends.data(),]=] source "${source}")
string(REPLACE [=[        bool ok = whisper_sched_graph_init(state->sched_cross,]=]
    [=[        // The convolution output is dead once encoding finishes.
        if (state->sotto_turbo) state->sched_cross.sched = state->sched_conv.sched;
        bool ok = whisper_sched_graph_init(state->sched_cross,]=] source "${source}")
string(REPLACE [=[        bool ok = whisper_sched_graph_init(state->sched_decode,]=]
    [=[        // Cross-attention has copied its outputs into the independent KV cache.
        if (state->sotto_turbo) state->sched_decode.sched = state->sched_encode.sched;
        bool ok = whisper_sched_graph_init(state->sched_decode,]=] source "${source}")
string(REPLACE [=[                    const int n_tokens = hparams.n_text_ctx;]=]
    [=[                    // Only the initial reservation changes. The scheduler grows on longer prompts.
                    const int n_tokens = state->sotto_turbo ? 64 : hparams.n_text_ctx;]=] source "${source}")
string(REPLACE [=[    return state;
}

int whisper_ctx_init_openvino_encoder_with_state(]=]
    [=[    if (state->sotto_turbo) {
        WHISPER_LOG_INFO("%s: Turbo Vulkan encoder %s\n", __func__, state->sotto_packed ? "packed" : "split");
    }
    return state;
}

int whisper_ctx_init_openvino_encoder_with_state(]=] source "${source}")
string(REPLACE [=[        ggml_backend_sched_free(state->sched_conv.sched);
        ggml_backend_sched_free(state->sched_encode.sched);
        ggml_backend_sched_free(state->sched_cross.sched);
        ggml_backend_sched_free(state->sched_decode.sched);]=]
    [=[        if (state->sched_cross.sched != state->sched_conv.sched) {
            ggml_backend_sched_free(state->sched_cross.sched);
        }
        if (state->sched_decode.sched != state->sched_encode.sched) {
            ggml_backend_sched_free(state->sched_decode.sched);
        }
        ggml_backend_sched_free(state->sched_conv.sched);
        ggml_backend_sched_free(state->sched_encode.sched);]=] source "${source}")
string(REPLACE [=[        std::vector<char> read_buf;]=]
    [=[        sotto_weight_upload upload(wctx);
        std::vector<char> read_buf;]=] source "${source}")
string(REPLACE [=[            } else {
                // read into a temporary buffer first, then copy to device memory]=]
    [=[            } else if (upload.enabled) {
                if (!upload.read(loader, tensor)) {
                    WHISPER_LOG_ERROR("%s: incomplete weight transfer\n", __func__);
                    return false;
                }
            } else {
                // read into a temporary buffer first, then copy to device memory]=] source "${source}")
string(REPLACE [=[        delete ctx;
        return nullptr;
    }

    loader->close]=]
    [=[        whisper_free(ctx);
        return nullptr;
    }

    loader->close]=] source "${source}")
string(REPLACE [=[    auto fin = std::ifstream(path_model_wide, std::ios::binary);]=]
    [=[    if (params.use_gpu) {
        std::unique_ptr<std::FILE, decltype(&std::fclose)> file(_wfopen(path_model_wide.c_str(), L"rb"), std::fclose);
        if (!file) {
            WHISPER_LOG_ERROR("%s: failed to open model\n", __func__);
            return nullptr;
        }

        whisper_model_loader direct = {};
        direct.context = file.get();
        direct.read = [](void * ctx, void * dst, size_t n) -> size_t {
            return std::fread(dst, 1, n, static_cast<std::FILE *>(ctx));
        };
        direct.eof = [](void * ctx) -> bool {
            auto * input = static_cast<std::FILE *>(ctx);
            return std::feof(input) || std::ferror(input);
        };
        direct.close = [](void *) {}; // file is owned by this scope
        auto * result = whisper_init_with_params_no_state(&direct, params);
        if (result) result->path_model = path_model;
        return result;
    }
    auto fin = std::ifstream(path_model_wide, std::ios::binary);]=] source "${source}")
