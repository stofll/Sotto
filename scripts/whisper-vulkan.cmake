# whisper.cpp 1.7.4 builds the entire ggml pipeline catalog on device open.
# Keep its shader choices and specialization data, compiling only pipelines
# whose descriptors are requested by an actual graph.
include_guard(GLOBAL)
function(sotto_defer_vulkan_pipelines)
    if(NOT TARGET ggml-vulkan)
        return()
    endif()
    get_target_property(dir ggml-vulkan SOURCE_DIR)
    get_target_property(sources ggml-vulkan SOURCES)
    if(NOT "ggml-vulkan.cpp" IN_LIST sources)
        message(WARNING "Unexpected Vulkan sources. Keeping upstream pipeline creation.")
        return()
    endif()
    set(original "${dir}/ggml-vulkan.cpp")
    set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${original}")
    file(READ "${original}" source)
    string(REPLACE "\r\n" "\n" source "${source}")
    string(SHA256 digest "${source}")
    if(NOT digest STREQUAL "8969faf24a93c984de56e848db5fa0656f3adcece9f0872ccce2deaebad2ebaa")
        message(WARNING "Unrecognized ggml Vulkan source. Keeping upstream pipeline creation.")
        return()
    endif()

    string(REPLACE "#include <future>" "#include <future>\n#include <functional>" source "${source}")
    string(REPLACE "struct vk_pipeline_struct {"
        [=[struct vk_device_struct;
struct vk_pipeline_struct {
    std::function<void(vk_device_struct *, vk_pipeline_struct *)> compile;]=] source "${source}")
    # Capture the inputs by value. Vulkan create-info pointers must refer to
    # storage constructed inside the call, never to the registration stack.
    string(REPLACE "    std::vector<vk::SpecializationMapEntry> specialization_entries"
        [=[    pipeline->compile = [specialization_constants, entrypoint, disable_robustness,
                         require_full_subgroups, required_subgroup_size]
                        (vk_device_struct * device, vk_pipeline_struct * pipeline) {
    std::vector<vk::SpecializationMapEntry> specialization_entries]=] source "${source}")
    string(REPLACE "compute_pipeline_create_info).value;"
        "compute_pipeline_create_info).value;\n    };" source "${source}")
    # ggml_pipeline_allocate_descriptor_sets holds the device mutex. Each
    # pipeline is built once, before the first command buffer can bind it.
    string(REPLACE "        vk_pipeline pipeline = device->pipelines.at(pair.first).lock();"
        [=[        vk_pipeline pipeline = device->pipelines.at(pair.first).lock();
        if (pipeline->compile) {
            pipeline->compile(device.get(), pipeline.get());
            pipeline->compile = nullptr;
        }]=] source "${source}")
    # This is the dry run. No command buffers have been opened or submitted.
    # Unwind the descriptor mutex before discarding the failed graph's requests.
    string(REPLACE [=[    ggml_vk_preallocate_buffers(ctx);
    ggml_pipeline_allocate_descriptor_sets(ctx->device);]=]
        [=[    ggml_vk_preallocate_buffers(ctx);
    try {
        ggml_pipeline_allocate_descriptor_sets(ctx->device);
    } catch (...) {
        ctx->device->pipeline_descriptor_set_requirements.clear();
        GGML_LOG_ERROR("ggml_vulkan: pipeline preparation failed\n");
        return GGML_STATUS_FAILED;
    }]=] source "${source}")
    if(NOT source MATCHES "ggml_vulkan: pipeline preparation failed")
        message(FATAL_ERROR "Missing Vulkan pipeline error boundary")
    endif()
    if(MSVC)
        # cmake-rs replaces the default /EHsc flags. Restore RAII on errors.
        target_compile_options(ggml-vulkan PRIVATE "$<$<COMPILE_LANGUAGE:CXX>:/EHsc>")
    endif()
    string(REPLACE "ggml_vulkan: Compiling shaders" "ggml_vulkan: Preparing shader layouts" source "${source}")
    # Dedicated Turbo benchmark binary only. This selection is per Vulkan device.
    if(WIN32 AND SOTTO_TURBO_VK STREQUAL "MIXED")
        string(REPLACE "    bool coopmat2;" [=[    bool coopmat2;
    bool nv_flash_only = false;]=] source "${source}")
        string(REPLACE [=[    if (device->coopmat2) {
        // spec constants and tile sizes for non-quant]=]
            [=[    if (device->coopmat2 && device->coopmat_support && device->coopmat_acc_f16_support &&
        std::string(device->properties.deviceName.data()) == "NVIDIA GeForce RTX 4070") {
        device->nv_flash_only = true;
        device->coopmat2 = false;
        GGML_LOG_INFO("ggml_vulkan: NV flash with KHR GEMM\n");
    }
    if (device->coopmat2) {
        // spec constants and tile sizes for non-quant]=] source "${source}")
        string(REPLACE [=[    if (device->coopmat2) {

        auto const &fa_wg_denoms]=] [=[    if (device->coopmat2 || device->nv_flash_only) {

        auto const &fa_wg_denoms]=] source "${source}")
        string(REPLACE "#undef CREATE_FA\n" "#undef CREATE_FA\n    }\n    if (device->coopmat2) {\n" source "${source}")
        string(REPLACE "if (!ggml_vk_get_device(ctx->device)->coopmat2) {"
            [=[if (!ggml_vk_get_device(ctx->device)->coopmat2 &&
                    !ggml_vk_get_device(ctx->device)->nv_flash_only) {]=] source "${source}")
    endif()
    set(output "${CMAKE_CURRENT_BINARY_DIR}/sotto-ggml-vulkan.cpp")
    file(CONFIGURE OUTPUT "${output}" CONTENT "@source@" @ONLY)
    list(TRANSFORM sources REPLACE "^ggml-vulkan[.]cpp$" "${output}")
    set_property(TARGET ggml-vulkan PROPERTY SOURCES "${sources}")

    if(MSVC AND NOT BUILD_SHARED_LIBS)
        find_package(Vulkan REQUIRED)
        set(test "${CMAKE_CURRENT_FUNCTION_LIST_DIR}/../desktop/src-tauri/native/whisper/check-vulkan.cpp")
        add_executable(sotto-vulkan-test EXCLUDE_FROM_ALL "${test}")
        target_compile_options(sotto-vulkan-test PRIVATE /EHs)
        target_link_libraries(sotto-vulkan-test PRIVATE ggml ggml-vulkan ggml-cpu ggml-base Vulkan::Vulkan)
        add_custom_target(sotto-check-vulkan COMMAND sotto-vulkan-test DEPENDS sotto-vulkan-test VERBATIM)
    endif()
endfunction()
cmake_language(DEFER CALL sotto_defer_vulkan_pipelines)
