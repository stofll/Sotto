# Only the pinned whisper.cpp target needs this substitution. Generate the
# adjusted source under the build tree, leaving Cargo's sources untouched.
include_guard(GLOBAL)
function(sotto_optimize_whisper_decode)
    if(NOT TARGET whisper)
        return()
    endif()
    get_target_property(dir whisper SOURCE_DIR)
    get_target_property(sources whisper SOURCES)
    if(NOT "whisper.cpp" IN_LIST sources)
        message(WARNING "Unexpected Whisper sources. Keeping upstream decoding.")
        return()
    endif()
    set(original "${dir}/whisper.cpp")
    set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${original}")
    file(READ "${original}" source)
    string(REPLACE "\r\n" "\n" source "${source}")
    string(SHA256 digest "${source}")
    if(NOT digest STREQUAL "b29c6b068464e50e88b318790499d9635118b139896883d03d6435dcc3d4bc6c")
        message(WARNING "Unrecognized whisper.cpp source. Keeping upstream decoding.")
        return()
    endif()
    # whisper.cpp 1.7.4 already encodes window zero to detect the language.
    # Its cross-attention data stays valid for this call's first decode.
    string(REPLACE "    // auto-detect language if not specified"
        "    bool reuse_detected_window = false;\n    // auto-detect language if not specified"
        source "${source}")
    string(REPLACE "        params.language = whisper_lang_str(lang_id);"
        [=[        params.language = whisper_lang_str(lang_id);
        reuse_detected_window = n_samples > 0 && params.offset_ms == 0 &&
            state->exp_n_audio_ctx == 0 && params.audio_ctx == 0 &&
            !params.encoder_begin_callback && !params.progress_callback;]=]
        source "${source}")
    string(REPLACE "        if (!whisper_encode_internal(*ctx, *state, seek, params.n_threads,"
        [=[        if (reuse_detected_window && seek == 0) {
            reuse_detected_window = false;
            if (params.abort_callback && params.abort_callback(params.abort_callback_user_data)) {
                return -6;
            }
        } else if (!whisper_encode_internal(*ctx, *state, seek, params.n_threads,]=]
        source "${source}")
    # Greedy sampling uses a strict running maximum. Only text tokens
    # exceeding the preceding log probabilities can win. Keep expf for all
    # contenders to preserve rounded ties and for all timestamp probabilities
    # because the sampler also sums them. Keep the full path for callbacks.
    string(REPLACE "    whisper_compute_probs(logits, n_logits, logprobs, probs);"
        [=[    if (params.strategy == WHISPER_SAMPLING_GREEDY && temperature < 1e-6f && !params.progress_callback) {
        float highest = -INFINITY;
        for (int i = 0; i < vocab.token_beg; ++i) {
            if (logprobs[i] > highest) {
                highest = logprobs[i];
                probs[i] = expf(highest);
            } else {
                probs[i] = 0.0f;
            }
        }
        for (int i = vocab.token_beg; i < n_logits; ++i) {
            probs[i] = logits[i] == -INFINITY ? 0.0f : expf(logprobs[i]);
        }
    } else {
        whisper_compute_probs(logits, n_logits, logprobs, probs);
    }]=] source "${source}")

    # Reconstruct the verified constant tail before adding positional
    # embeddings. Only the convolution input shrinks, never the attention window.
    if(CMAKE_CXX_COMPILER_ID STREQUAL "MSVC" AND CMAKE_CXX_COMPILER_ARCHITECTURE_ID STREQUAL "x64")
        # GGML_ASSERT embeds __FILE__. Keep the header beside the generated
        # source so MSVC never sees the checkout path in the include.
        configure_file("${CMAKE_CURRENT_FUNCTION_LIST_DIR}/../desktop/src-tauri/native/whisper/constant-tail.hpp"
            "${CMAKE_CURRENT_BINARY_DIR}/constant-tail.hpp" COPYONLY)
        set(conv "static struct ggml_cgraph * whisper_build_graph_conv(")
        string(REPLACE "${conv}\n        whisper_context & wctx,\n          whisper_state & wstate) {"
            "#include \"constant-tail.hpp\"\n\n${conv}\n        whisper_context & wctx,\n          whisper_state & wstate, int offset = -1) {"
            source "${source}")
        string(REPLACE "    struct ggml_tensor * mel = ggml_new_tensor_2d(ctx0, GGML_TYPE_F32, 2*n_ctx, n_mels);"
            [=[    const int frames = whisper_encode_external(wstate) ? n_ctx : sotto_conv_frames(wstate, offset, n_ctx);
    struct ggml_tensor * mel = ggml_new_tensor_2d(ctx0, GGML_TYPE_F32, 2*frames, n_mels);]=]
            source "${source}")
        string(REPLACE [=[        ggml_set_name(cur, "embd_conv");]=]
            [=[        if (frames < n_ctx) {
            auto * output = ggml_new_tensor_2d(ctx0, GGML_TYPE_F32, n_ctx, n_state);
            cur = ggml_map_custom2_inplace(ctx0, output, cur, sotto_expand_conv, GGML_N_TASKS_MAX, nullptr);
        }
        ggml_set_name(cur, "embd_conv");]=]
            source "${source}")
        string(REPLACE "whisper_build_graph_conv(wctx, wstate);"
            "whisper_build_graph_conv(wctx, wstate, mel_offset);" source "${source}")
        string(REPLACE "            const int n_ctx      = wstate.exp_n_audio_ctx > 0 ? wstate.exp_n_audio_ctx : wctx.model.hparams.n_audio_ctx;"
            "            const int n_ctx      = (int) mel->ne[0]/2;" source "${source}")
    endif()
    if(WIN32 AND TARGET ggml-vulkan AND SOTTO_TURBO_VK)
        include("${CMAKE_CURRENT_FUNCTION_LIST_DIR}/whisper-vk-turbo.cmake")
    endif()
    set(output "${CMAKE_CURRENT_BINARY_DIR}/sotto-whisper.cpp")
    file(CONFIGURE OUTPUT "${output}" CONTENT "@source@" @ONLY)
    list(TRANSFORM sources REPLACE "^whisper[.]cpp$" "${output}")
    set_property(TARGET whisper PROPERTY SOURCES "${sources}")
endfunction()
cmake_language(DEFER CALL sotto_optimize_whisper_decode)
