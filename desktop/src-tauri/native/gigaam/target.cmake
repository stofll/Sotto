# The pinned RNN-T loader requires a literal "cpu" provider and shares its
# options with the original advance graph. Only the exported encoder is ORT.
function(sotto_cache_gigaam_encoder)
  get_target_property(dir sherpa-onnx-core SOURCE_DIR)
  get_target_property(sources sherpa-onnx-core SOURCES)
  set(original "${dir}/offline-recognizer-gigaam-impl.cc")
  set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${original}")
  file(READ "${original}" source)
  string(REPLACE "\r\n" "\n" source "${source}")
  string(SHA256 digest "${source}")
  if(NOT digest STREQUAL "99dce0fe2c2a72919e80bdf5712d3a995fdc78bba012dda136d18a72c1a7b385")
    message(WARNING "Unknown GigaAM source. Keeping upstream session options.")
    return()
  endif()
  string(REPLACE "    encoder_ = std::make_unique<Ort::Session>(" [=[    auto encoder_opts = opts.Clone();
#if defined(__APPLE__) && defined(__aarch64__)
    // Skip the quadratic sequential buffer search in this large graph.
    // The shared pool has one inter-op thread, so the caller runs the graph.
    encoder_opts.DisablePerSessionThreads();
    encoder_opts.SetExecutionMode(ORT_PARALLEL);
    opts.DisablePerSessionThreads();
#endif
    if (EndsWith(model.encoder, ".ort")) {
      encoder_opts.SetGraphOptimizationLevel(ORT_DISABLE_ALL);
      encoder_opts.AddConfigEntry("session.use_memory_mapped_ort_model", "1");
      encoder_opts.AddConfigEntry("session.use_ort_model_bytes_for_initializers", "1");
    }
    encoder_ = std::make_unique<Ort::Session>(]=] source "${source}")
  string(REPLACE "PATH(model.encoder), opts);" "PATH(model.encoder), encoder_opts);" source "${source}")
  set(output "${CMAKE_CURRENT_BINARY_DIR}/sotto-gigaam-encoder.cc")
  file(CONFIGURE OUTPUT "${output}" CONTENT "@source@" @ONLY)
  list(TRANSFORM sources REPLACE "^offline-recognizer-gigaam-impl[.]cc$" "${output}")
  set_property(TARGET sherpa-onnx-core PROPERTY SOURCES "${sources}")
endfunction()

# Register the adapter after the pinned fork has configured sherpa-onnx-core.
function(sotto_add_gigaam_runtime bridge_source)
  sotto_cache_gigaam_encoder()
  add_library(sotto-gigaam-runtime SHARED "${bridge_source}")
  target_include_directories(sotto-gigaam-runtime PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
  target_link_libraries(sotto-gigaam-runtime PRIVATE sherpa-onnx-core)
  set_target_properties(sotto-gigaam-runtime PROPERTIES
    RUNTIME_OUTPUT_DIRECTORY_RELEASE "${CMAKE_BINARY_DIR}/sotto"
    LIBRARY_OUTPUT_DIRECTORY_RELEASE "${CMAKE_BINARY_DIR}/sotto")
  if(APPLE)
    # Keep the fork's C++ and ONNX Runtime symbols private to this library.
    target_link_options(sotto-gigaam-runtime PRIVATE
      "LINKER:-exported_symbol,_SottoExportOrt"
      "LINKER:-exported_symbol,_SottoExportGigaamV4Ort"
      "LINKER:-exported_symbol,_SottoExportGigaamMultilingualOrt"
      "LINKER:-exported_symbol,_SottoExportParakeetTdtOrt"
      "LINKER:-exported_symbol,_SottoExportParakeetUltraOrt"
      "LINKER:-exported_symbol,_SottoGigaamCreate"
      "LINKER:-exported_symbol,_SottoGigaamDecode"
      "LINKER:-exported_symbol,_SottoGigaamDestroy")
  elseif(CMAKE_SYSTEM_NAME STREQUAL "Linux")
    set_target_properties(sotto-gigaam-runtime PROPERTIES
      BUILD_WITH_INSTALL_RPATH TRUE INSTALL_RPATH "$ORIGIN;$ORIGIN/.." INSTALL_RPATH_USE_LINK_PATH FALSE)
    # Keep the fork isolated from the regular Sherpa runtime.
    target_link_options(sotto-gigaam-runtime PRIVATE
      "LINKER:--no-undefined"
      "LINKER:--version-script=${CMAKE_CURRENT_FUNCTION_LIST_DIR}/exports.map")
    set_property(TARGET sotto-gigaam-runtime APPEND PROPERTY LINK_DEPENDS
      "${CMAKE_CURRENT_FUNCTION_LIST_DIR}/exports.map")
  endif()
endfunction()

if(CMAKE_CURRENT_SOURCE_DIR STREQUAL CMAKE_SOURCE_DIR AND PROJECT_NAME STREQUAL "sherpa-onnx")
  if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
    if(CMAKE_VERSION VERSION_LESS 3.24)
      message(FATAL_ERROR "The Linux GigaAM adapter requires CMake 3.24 or newer")
    endif()
    # The fork prefers this target over its static archive. Keep the fork's
    # pinned headers but use exactly the ONNX Runtime shipped with the C API.
    add_library(onnxruntime SHARED IMPORTED)
    set_target_properties(onnxruntime PROPERTIES
      IMPORTED_LOCATION "$ENV{SHERPA_ONNX_LIB_DIR}/libonnxruntime.so")
  endif()
  # Native assertions can embed the source paths of the fork and its dependencies.
  get_filename_component(sotto_gigaam_cache "${CMAKE_BINARY_DIR}" DIRECTORY)
  if(MSVC)
    file(TO_NATIVE_PATH "${sotto_gigaam_cache}" sotto_gigaam_cache_native)
    add_compile_options("/d1trimfile:${sotto_gigaam_cache_native}")
  elseif(APPLE OR CMAKE_SYSTEM_NAME STREQUAL "Linux")
    add_compile_options("-ffile-prefix-map=${sotto_gigaam_cache}=/gigaam")
  endif()
  set(sotto_gigaam_bridge "${CMAKE_CURRENT_LIST_DIR}/bridge.cc")
  cmake_language(DEFER CALL sotto_add_gigaam_runtime "${sotto_gigaam_bridge}")
endif()
