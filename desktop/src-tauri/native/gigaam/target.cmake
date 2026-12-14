# Register the adapter after the pinned fork has configured sherpa-onnx-core.
function(sotto_add_gigaam_runtime bridge_source)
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
