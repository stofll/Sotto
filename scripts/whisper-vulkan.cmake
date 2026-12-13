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
    string(REPLACE "ggml_vulkan: Compiling shaders" "ggml_vulkan: Preparing shader layouts" source "${source}")
    set(output "${CMAKE_CURRENT_BINARY_DIR}/sotto-ggml-vulkan.cpp")
    file(CONFIGURE OUTPUT "${output}" CONTENT "@source@" @ONLY)
    list(TRANSFORM sources REPLACE "^ggml-vulkan[.]cpp$" "${output}")
    set_property(TARGET ggml-vulkan PROPERTY SOURCES "${sources}")
endfunction()
cmake_language(DEFER CALL sotto_defer_vulkan_pipelines)
