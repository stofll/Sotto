// Exercise the private encoder implementation in the standalone test only.
#include "sotto-whisper.cpp"
#include "ggml-vulkan.h"

int main() {
    auto backend = ggml_backend_vk_init(0);
    if (!backend) return 1;
    whisper_context model{};
    model.params.use_gpu = true;
    model.wtype = GGML_TYPE_Q8_0;
    auto & h = model.model.hparams;
    h.n_audio_ctx = 1500;
    h.n_audio_head = 20;
    h.n_audio_layer = 32;
    h.n_audio_state = 1280;
    h.n_text_layer = 4;
    h.n_mels = 128;
    const auto device = ggml_backend_get_device(backend);
    if (!sotto_turbo_device(model, device) || sotto_turbo_device(model, nullptr)) return 2;
    model.params.use_gpu = false;
    if (sotto_turbo_device(model, device)) return 3;

    whisper_state state{};
    state.backends.push_back(backend);
    auto * ctx = ggml_init({8 * 1024 * 1024, nullptr, true});
    auto input = [&]() { return ggml_new_tensor_2d(ctx, GGML_TYPE_F32, h.n_audio_state, h.n_audio_ctx); };
    auto * q = ggml_permute(ctx, ggml_reshape_3d(ctx, input(), 64, h.n_audio_head, h.n_audio_ctx), 0, 2, 1, 3);
    auto * v = input();
    auto * output = sotto_turbo_attention(ctx, state, q, input(), v, 0.125f);
    if (!ggml_are_same_shape(output, v) || output->type != v->type) return 4;
    auto * graph = ggml_new_graph(ctx);
    ggml_build_forward_expand(graph, output);
    auto buffer = ggml_backend_alloc_ctx_tensors(ctx, backend);
    if (!buffer) return 5;
    // Uniform attention over 1500 unit values must still produce one.
    ggml_backend_buffer_clear(buffer, 0);
    std::vector<float> values(ggml_nelements(v), 1.0f);
    ggml_backend_tensor_set(v, values.data(), 0, ggml_nbytes(v));
    if (ggml_backend_graph_compute(backend, graph) != GGML_STATUS_SUCCESS) return 6;
    ggml_backend_tensor_get(output, values.data(), 0, ggml_nbytes(output));
    ggml_backend_buffer_free(buffer);
    ggml_free(ctx);
    ggml_backend_free(backend);
    for (float value : values) {
        if (!(std::abs(value - 1.0f) < 0.01f)) {
            std::fprintf(stderr, "%s attention: expected 1, got %f\n", state.sotto_packed ? "packed" : "split", value);
            return 7;
        }
    }
}
