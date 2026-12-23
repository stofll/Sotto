# In the pinned ggml, the matrix loop already supports a 2 by 2 dot product.
# Use that path on MSVC x64 without changing the order of the reductions.
include_guard(GLOBAL)
function(sotto_pair_cpu_rows)
    if(NOT TARGET ggml-cpu OR NOT CMAKE_C_COMPILER_ID STREQUAL "MSVC" OR NOT GGML_AVX2)
        return()
    endif()
    get_target_property(dir ggml-cpu SOURCE_DIR)
    get_target_property(sources ggml-cpu SOURCES)
    set(native "${CMAKE_CURRENT_FUNCTION_LIST_DIR}/../desktop/src-tauri/native/whisper")
    set(guard "#if defined(_M_X64) && defined(__AVX2__) && !defined(__AVX512F__)")
    # Both dot products and the dispatcher must change together.
    foreach(unit ggml-cpu ggml-cpu-quants)
        set(path "ggml-cpu/${unit}.c")
        if(NOT path IN_LIST sources)
            message(WARNING "Unexpected ggml CPU sources. Keeping upstream dot products.")
            return()
        endif()
        set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${dir}/${path}")
        file(READ "${dir}/${path}" source)
        string(REPLACE "\r\n" "\n" source "${source}")
        string(SHA256 digest "${source}")
        if(unit STREQUAL "ggml-cpu")
            set(expected "b5a110ac8ef8bcf3bcd5a613e1f2c2f746e97cbbe9b312863710f06ffaa63746")
            set(dot ggml_vec_dot_f16)
        else()
            set(expected "64c2fbc40fca4ec06a403f68ffaad6d02ee4d87371c9ece71662084ec69df2f2")
            set(dot ggml_vec_dot_q8_0_q8_0)
        endif()
        if(NOT digest STREQUAL expected)
            message(WARNING "Unrecognized ${unit}.c. Keeping upstream dot products.")
            return()
        endif()
        string(REGEX MATCH "void ${dot}[(][^)]*[)] [{]" signature "${source}")
        if(NOT signature)
            message(WARNING "Unknown ${dot} signature. Keeping upstream dot products.")
            return()
        endif()
        string(REPLACE "${signature}"
            "${signature}\n${guard}\n#include \"${native}/${dot}.inc\"\n#endif"
            source "${source}")
        if(unit STREQUAL "ggml-cpu")
            # The scratch tile has two columns with a stride of 16 floats.
            # Keep the existing dispatcher for partial rows and odd extents.
            set(inner "                    vec_dot(ne00, &tmp[ir0 - iir0], (num_rows_per_vec_dot > 1 ? 16 : 0),")
            string(REPLACE "${inner}" "${guard}
                    if (type == GGML_TYPE_Q8_0 && num_rows_per_vec_dot == 2 &&
                         ir0 + 4 <= MIN(iir0 + blck_0, ir0_end)) {
                        vec_dot(ne00, &tmp[ir0 - iir0], 16, src0_row + ir0 * nb01, nb01,
                                src1_col, src1_col_stride, 4);
                        ir0 += 2;  // The loop increment accounts for the other pair.
                        continue;
                    }
#endif
${inner}" source "${source}")
            # Leave ggml's existing odd-size and partial-tile checks in place.
            set(dispatch "        int64_t num_rows_per_vec_dot = vec_dot_num_rows;")
            string(REPLACE "${dispatch}" "${dispatch}\n${guard}
        // Keep each pair within one matrix and the existing ggml tile.
        if (ir1_start % 2 == 0 && ne00 % 32 == 0 && ne00 <= INT_MAX &&
                (src0->type == GGML_TYPE_F16 || src0->type == GGML_TYPE_Q8_0)) {
            num_rows_per_vec_dot = 2;
        }
#endif" source "${source}")
        endif()
        set(output "${CMAKE_CURRENT_BINARY_DIR}/sotto-${unit}.c")
        file(CONFIGURE OUTPUT "${output}" CONTENT "@source@" @ONLY)
        list(TRANSFORM sources REPLACE "^ggml-cpu/${unit}[.]c$" "${output}")
    endforeach()
    set_property(TARGET ggml-cpu PROPERTY SOURCES "${sources}")

    add_executable(sotto-dot-test EXCLUDE_FROM_ALL "${native}/check-dots.cpp")
    target_link_libraries(sotto-dot-test PRIVATE ggml-cpu ggml-base)
    add_custom_target(sotto-check-dots COMMAND sotto-dot-test DEPENDS sotto-dot-test VERBATIM)
endfunction()
cmake_language(DEFER CALL sotto_pair_cpu_rows)
