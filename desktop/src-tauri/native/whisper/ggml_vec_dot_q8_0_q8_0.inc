    // Keep ggml's signed byte products and accumulate each output in block order.
    if (nrc == 2) {
        const block_q8_0 * x0 = vx;
        const block_q8_0 * x1 = (const block_q8_0 *) ((const char *) vx + bx);
        const block_q8_0 * y0 = vy;
        const block_q8_0 * y1 = (const block_q8_0 *) ((const char *) vy + by);
        __m256 a00 = _mm256_setzero_ps(), a01 = _mm256_setzero_ps();
        __m256 a10 = _mm256_setzero_ps(), a11 = _mm256_setzero_ps();
        for (int i = 0; i < n / QK8_0; ++i) {
            const float dx0 = GGML_FP16_TO_FP32(x0[i].d);
            const float dx1 = GGML_FP16_TO_FP32(x1[i].d);
            const float dy0 = GGML_FP16_TO_FP32(y0[i].d);
            const float dy1 = GGML_FP16_TO_FP32(y1[i].d);
            const __m256i u0 = _mm256_loadu_si256((const __m256i *) x0[i].qs);
            const __m256i u1 = _mm256_loadu_si256((const __m256i *) x1[i].qs);
            const __m256i v0 = _mm256_loadu_si256((const __m256i *) y0[i].qs);
            const __m256i v1 = _mm256_loadu_si256((const __m256i *) y1[i].qs);
            a00 = _mm256_fmadd_ps(_mm256_set1_ps(dx0 * dy0), mul_sum_i8_pairs_float(u0, v0), a00);
            a10 = _mm256_fmadd_ps(_mm256_set1_ps(dx1 * dy0), mul_sum_i8_pairs_float(u1, v0), a10);
            a01 = _mm256_fmadd_ps(_mm256_set1_ps(dx0 * dy1), mul_sum_i8_pairs_float(u0, v1), a01);
            a11 = _mm256_fmadd_ps(_mm256_set1_ps(dx1 * dy1), mul_sum_i8_pairs_float(u1, v1), a11);
        }
        s[0] = hsum_float_8(a00);
        s[1] = hsum_float_8(a10);
        s[bs] = hsum_float_8(a01);
        s[bs + 1] = hsum_float_8(a11);
        return;
    }
