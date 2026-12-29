// Exercise the private encoder implementation in the standalone test only.
#include "sotto-whisper.cpp"
#include "ggml-vulkan.h"

int main(int argc, char ** argv) {
    const bool require_split = argc == 2 && std::strcmp(argv[1], "--expect-split") == 0;
    if (argc != 1 && !require_split) return 1;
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
    auto input = [&]() {
        auto * tensor = ggml_new_tensor_2d(ctx, GGML_TYPE_F32, h.n_audio_state, h.n_audio_ctx);
        ggml_set_input(tensor);
        return tensor;
    };
    auto * queries = input();
    auto * keys = input();
    auto * v = input();
    auto * q = ggml_permute(ctx, ggml_reshape_3d(ctx, queries, 64, h.n_audio_head, h.n_audio_ctx), 0, 2, 1, 3);
    auto * output = sotto_turbo_attention(ctx, state, q, keys, v, 0.125f);
    if (!ggml_are_same_shape(output, v) || output->type != v->type) return 4;

    // Keep this independent capability probe outside the execution graph.
    bool expect_packed = false;
#ifdef SOTTO_PACKED_ENCODER
    if (!require_split) {
        auto * kv = ggml_new_tensor_3d(ctx, GGML_TYPE_F16, 64, h.n_audio_ctx, h.n_audio_head);
        auto * probe = ggml_flash_attn_ext(ctx, ggml_cont(ctx, q), kv, kv, nullptr, 0.125f, 0.0f, 0.0f);
        ggml_flash_attn_ext_set_prec(probe, GGML_PREC_F32);
        expect_packed = ggml_backend_supports_op(backend, probe);
        if (!expect_packed) std::puts("Skipping packed attention: unsupported by this backend");
    }
#endif
    std::printf("Turbo attention: %s (expected %s)\n", state.sotto_packed ? "packed" : "split",
                expect_packed ? "packed" : "split");
    if (state.sotto_packed != expect_packed) return 5;

    auto * graph = ggml_new_graph(ctx);
    ggml_build_forward_expand(graph, output);
    auto alloc = ggml_gallocr_new(ggml_backend_get_default_buffer_type(backend));
    if (!alloc || !ggml_gallocr_alloc_graph(alloc, graph)) return 6;
    // Uniform attention over 1500 unit values must still produce one.
    std::vector<float> values(ggml_nelements(v), 0.0f);
    ggml_backend_tensor_set(queries, values.data(), 0, ggml_nbytes(queries));
    ggml_backend_tensor_set(keys, values.data(), 0, ggml_nbytes(keys));
    std::fill(values.begin(), values.end(), 1.0f);
    ggml_backend_tensor_set(v, values.data(), 0, ggml_nbytes(v));
    if (ggml_backend_graph_compute(backend, graph) != GGML_STATUS_SUCCESS) return 7;
    ggml_backend_tensor_get(output, values.data(), 0, ggml_nbytes(output));
    ggml_gallocr_free(alloc);
    ggml_free(ctx);
    ggml_backend_free(backend);
    for (float value : values) {
        if (!(std::abs(value - 1.0f) < 0.01f)) {
            std::fprintf(stderr, "%s attention: expected 1, got %f\n", state.sotto_packed ? "packed" : "split", value);
            return 8;
        }
    }
}
