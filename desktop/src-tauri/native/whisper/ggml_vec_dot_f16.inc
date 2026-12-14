    // In ggml_vec_dot_f16, bs counts floats and bx/by count bytes.
    if (nrc == 2) {
        const ggml_fp16_t * x1 = (const ggml_fp16_t *) ((const char *) x + bx);
        for (int col = 0; col < 2; ++col) {
            const ggml_fp16_t * b = (const ggml_fp16_t *) ((const char *) y + col * by);
            GGML_F16_VEC left[4] = { GGML_F16_VEC_ZERO };
            GGML_F16_VEC right[4] = { GGML_F16_VEC_ZERO };
            for (int i = 0; i < n; i += GGML_F16_STEP) {
                // Expand the four lanes so MSVC keeps both sums in registers.
#define SOTTO_ACCUMULATE(j) do { \
    const int offset = i + (j) * GGML_F16_EPR; \
    const GGML_F16_VEC v = GGML_F16_VEC_LOAD(b + offset, j); \
    left[j] = GGML_F16_VEC_FMA(left[j], GGML_F16_VEC_LOAD(x + offset, j), v); \
    right[j] = GGML_F16_VEC_FMA(right[j], GGML_F16_VEC_LOAD(x1 + offset, j), v); \
} while (0)
                SOTTO_ACCUMULATE(0);
                SOTTO_ACCUMULATE(1);
                SOTTO_ACCUMULATE(2);
                SOTTO_ACCUMULATE(3);
#undef SOTTO_ACCUMULATE
            }
            GGML_F16_VEC_REDUCE(s[col * bs], left);
            GGML_F16_VEC_REDUCE(s[col * bs + 1], right);
        }
        return;
    }
