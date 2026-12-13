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
  endif()
endfunction()

if(CMAKE_CURRENT_SOURCE_DIR STREQUAL CMAKE_SOURCE_DIR AND PROJECT_NAME STREQUAL "sherpa-onnx")
  # Native assertions can embed the source paths of the fork and its dependencies.
  get_filename_component(sotto_gigaam_cache "${CMAKE_BINARY_DIR}" DIRECTORY)
  if(MSVC)
    file(TO_NATIVE_PATH "${sotto_gigaam_cache}" sotto_gigaam_cache_native)
    add_compile_options("/d1trimfile:${sotto_gigaam_cache_native}")
  elseif(APPLE)
    add_compile_options("-ffile-prefix-map=${sotto_gigaam_cache}=/gigaam")
  endif()
  set(sotto_gigaam_bridge "${CMAKE_CURRENT_LIST_DIR}/bridge.cc")
  cmake_language(DEFER CALL sotto_add_gigaam_runtime "${sotto_gigaam_bridge}")
endif()
