# Only the pinned whisper.cpp target needs this substitution. Generate the
# adjusted source under the build tree, leaving Cargo's sources untouched.
include_guard(GLOBAL)
function(sotto_reuse_whisper_window)
    if(NOT TARGET whisper)
        return()
    endif()
    get_target_property(dir whisper SOURCE_DIR)
    get_target_property(sources whisper SOURCES)
    if(NOT "whisper.cpp" IN_LIST sources)
        message(WARNING "Unexpected Whisper sources. Skipping first-window reuse.")
        return()
    endif()
    set(original "${dir}/whisper.cpp")
    set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${original}")
    file(READ "${original}" source)
    string(REPLACE "\r\n" "\n" source "${source}")
    string(SHA256 digest "${source}")
    if(NOT digest STREQUAL "b29c6b068464e50e88b318790499d9635118b139896883d03d6435dcc3d4bc6c")
        message(WARNING "Unrecognized whisper.cpp source. Skipping first-window reuse.")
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
    set(output "${CMAKE_CURRENT_BINARY_DIR}/sotto-whisper.cpp")
    file(CONFIGURE OUTPUT "${output}" CONTENT "@source@" @ONLY)
    list(TRANSFORM sources REPLACE "^whisper[.]cpp$" "${output}")
    set_property(TARGET whisper PROPERTY SOURCES "${sources}")
endfunction()
cmake_language(DEFER CALL sotto_reuse_whisper_window)
