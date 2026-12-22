// Compare the actual ggml matrix dispatcher with single-row dot products.
// Include odd extents, partial tiles, padded rows and a broadcast batch.
#include "ggml-cpu.h"
#include <cstdio>
#include <cstring>
#include <vector>

static bool check(ggml_type type, int width, int rows, int cols, int threads) {
    auto * ctx = ggml_init({8 * 1024 * 1024, nullptr, false});
    const auto * traits = ggml_get_type_traits_cpu(type);
    const auto stride = ggml_row_size(type, width + 32);
    const auto matrix = [=](int count, int batches, unsigned seed) {
        auto * storage = ggml_new_tensor_3d(ctx, type, width + 32, count, batches);
        auto * view = ggml_view_3d(ctx, storage, width, count, batches, stride, stride * count, 0);
        std::vector<float> input(width);
        for (int i = 0; i < count * batches; ++i) {
            for (float & v : input) {
                seed = 1664525u * seed + 1013904223u;
                v = (int(seed >> 16) - 32768) / 8192.0f;
            }
            traits->from_float(input.data(), static_cast<char *>(view->data) + i * stride, width);
        }
        return view;
    };
    auto * x = matrix(rows, 1, 42);
    auto * y = matrix(cols, 2, 73);
    auto * output = ggml_mul_mat(ctx, x, y);
    auto * graph = ggml_new_graph(ctx);
    ggml_build_forward_expand(graph, output);
    bool ok = ggml_graph_compute_with_ctx(ctx, graph, threads) == GGML_STATUS_SUCCESS;
    for (int col = 0; col < 2 * cols && ok; ++col) {
        for (int row = 0; row < rows; ++row) {
            float expected;
            traits->vec_dot(width, &expected, 0,
                            static_cast<const char *>(x->data) + row * stride, 0,
                            static_cast<const char *>(y->data) + col * stride, 0, 1);
            const auto * actual = static_cast<const float *>(output->data) + col * rows + row;
            if (std::memcmp(actual, &expected, sizeof(expected))) {
                std::fprintf(stderr, "%s %dx%dx%d (%d threads) mismatch at %d,%d\n",
                             ggml_type_name(type), width, rows, cols, threads, row, col);
                ok = false;
                break;
            }
        }
    }
    ggml_free(ctx);
    return ok;
}

int main() {
    ggml_cpu_init();
    for (auto type : {GGML_TYPE_F16, GGML_TYPE_Q8_0}) {
        for (int workers : {1, 3, 8}) {
            if (!check(type, 32, 2, 2, workers) ||
                !check(type, 64, 18, 19, workers) ||
                !check(type, 384, 17, 18, workers) ||
                !check(type, 512, 38, 34, workers) ||
                !check(type, 96, 4, 2, workers) ||
                !check(type, 160, 6, 8, workers) ||
                !check(type, 192, 36, 16, workers) ||
                !check(type, 5120, 37, 17, workers) ||
                !check(type, 5120, 80, 52, workers) ||
                !check(type, 1280, 64, 66, workers)) {
                return 1;
            }
        }
    }
    return check(GGML_TYPE_F16, 70, 18, 10, 3) ? 0 : 1;
}
