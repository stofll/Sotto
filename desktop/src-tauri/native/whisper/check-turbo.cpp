// Exercise the private encoder implementation in the standalone test only.
#include "sotto-whisper.cpp"
#include "ggml-vulkan.h"
#include <numeric>

// Check every head at a few query positions against all 1500 source frames.
static bool check_attention(const whisper_hparams & h, const std::vector<float> & queries,
                            const std::vector<float> & keys, const std::vector<float> & values,
                            const std::vector<float> & output) {
    const int width = h.n_audio_state / h.n_audio_head;
    for (int frame : {0, h.n_audio_ctx / 2, h.n_audio_ctx - 1}) {
        for (int head = 0; head < h.n_audio_head; ++head) {
            const int dst = frame * h.n_audio_state + head * width;
            const auto * q = queries.data() + dst;
            std::vector<double> sum(width);
            double total = 0;
            for (int i = 0; i < h.n_audio_ctx; ++i) {
                const int src = i * h.n_audio_state + head * width;
                const double dot = std::inner_product(q, q + width, keys.data() + src, 0.0);
                const double weight = std::exp(dot / std::sqrt(width));
                total += weight;
                for (int d = 0; d < width; ++d) sum[d] += weight * values[src + d];
            }
            for (int d = 0; d < width; ++d) {
                const double expected = sum[d] / total;
                if (!(std::abs(output[dst + d] - expected) < 0.01)) {
                    std::fprintf(stderr, "frame %d head %d channel %d: expected %f, got %f\n",
                                 frame, head, d, expected, output[dst + d]);
                    return false;
                }
            }
        }
    }
    return true;
}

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
    const size_t count = ggml_nelements(v);
    std::vector<float> q_data(count), k_data(count), v_data(count, 1.0f), result(count);
    auto run = [&]() {
        ggml_backend_tensor_set(queries, q_data.data(), 0, ggml_nbytes(queries));
        ggml_backend_tensor_set(keys, k_data.data(), 0, ggml_nbytes(keys));
        ggml_backend_tensor_set(v, v_data.data(), 0, ggml_nbytes(v));
        if (ggml_backend_graph_compute(backend, graph) != GGML_STATUS_SUCCESS) return false;
        ggml_backend_tensor_get(output, result.data(), 0, ggml_nbytes(output));
        return true;
    };
    // Uniform attention over 1500 unit values must still produce one.
    if (!run()) return 7;
    for (float value : result) {
        if (!(std::abs(value - 1.0f) < 0.01f)) {
            std::fprintf(stderr, "%s attention: expected 1, got %f\n", state.sotto_packed ? "packed" : "split", value);
            return 8;
        }
    }

    // Distinct, reproducible inputs exactly representable in FP16.
    std::minstd_rand rng(42);
    auto sample = [&]() { return (int(rng() % 33) - 16) / 8.0f; };
    for (auto * data : {&q_data, &k_data, &v_data}) std::generate(data->begin(), data->end(), sample);
    if (!run()) return 7;
    ggml_gallocr_free(alloc);
    ggml_free(ctx);
    ggml_backend_free(backend);
    if (!check_attention(h, q_data, k_data, v_data, result)) return 9;
}
