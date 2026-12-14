// Link only into the standalone static-backend test, never into Sotto.
#include "ggml-vulkan.h"
#include <vulkan/vulkan.h>
#include <cstdio>

static int attempts = 0;

extern "C" VKAPI_ATTR VkResult VKAPI_CALL vkCreateComputePipelines(
        VkDevice device, VkPipelineCache cache, uint32_t count,
        const VkComputePipelineCreateInfo * info, const VkAllocationCallbacks * alloc,
        VkPipeline * pipelines) {
    if (++attempts == 1) {
        return VK_ERROR_OUT_OF_DEVICE_MEMORY;
    }
    auto create = reinterpret_cast<PFN_vkCreateComputePipelines>(
        vkGetDeviceProcAddr(device, "vkCreateComputePipelines"));
    return create(device, cache, count, info, alloc, pipelines);
}

int main() {
    auto backend = ggml_backend_vk_init(0);
    if (!backend) return 1;
    auto * ctx = ggml_init({1024 * 1024, nullptr, true});
    auto * input = ggml_new_tensor_1d(ctx, GGML_TYPE_F32, 256);
    auto * output = ggml_add(ctx, input, input);
    auto * graph = ggml_new_graph(ctx);
    ggml_build_forward_expand(graph, output);
    auto buffer = ggml_backend_alloc_ctx_tensors(ctx, backend);
    if (!buffer) return 2;
    const float value = 2.0f;
    ggml_backend_tensor_set(input, &value, 0, sizeof(value));
    try {
        if (ggml_backend_graph_compute(backend, graph) != GGML_STATUS_FAILED || attempts != 1) {
            std::fprintf(stderr, "Expected a recoverable pipeline failure\n");
            return 3;
        }
        if (ggml_backend_graph_compute(backend, graph) != GGML_STATUS_SUCCESS) return 4;
    } catch (...) {
        std::fprintf(stderr, "Vulkan exception escaped graph execution\n");
        return 5;
    }
    float result = 0;
    ggml_backend_tensor_get(output, &result, 0, sizeof(result));
    ggml_backend_buffer_free(buffer);
    ggml_free(ctx);
    ggml_backend_free(backend);
    return attempts >= 2 && result == 2 * value ? 0 : 6;
}
