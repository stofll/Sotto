// Included inside the pinned whisper.cpp translation unit, after whisper_state.
static int sotto_conv_frames(const whisper_state & state, int offset, int width) {
    const auto & mel = state.mel;
    if (offset < 0 || width != 1500 || state.exp_n_audio_ctx != 0 ||
            offset > mel.n_len - 2*width || state.backends.size() != 1 ||
            !ggml_backend_is_cpu(state.backends.front())) {
        return width;
    }

    // The feature extractor appends 3000 frames. Allow three extra hops
    // for the reflected FFT window, then verify every channel bit for bit.
    const int first = mel.n_len - 2*width + 3;
    // The two width-three convolutions read frames 2*i-2 through 2*i+2.
    // Keep an interior constant result at keep-2 and the true edge at keep-1.
    const int keep = GGML_PAD((first - offset + 7)/2, 8);
    if (keep > 1024) {
        return width; // Rebuilding a short tail can cost more than it saves.
    }
    const size_t bytes = (offset + 2*width - first - 1)*sizeof(float);
    for (int c = 0; c < mel.n_mel; ++c) {
        const float * tail = mel.data.data() + size_t(c)*mel.n_len + first;
        if (memcmp(tail, tail + 1, bytes) != 0) {
            return width;
        }
    }
    return keep;
}

static void sotto_expand_conv(ggml_tensor * dst, const ggml_tensor *, const ggml_tensor * src,
                              int ith, int nth, void *) {
    GGML_ASSERT(src->type == GGML_TYPE_F32 && ggml_is_contiguous(src) && ggml_is_contiguous(dst));
    const int n = (int) src->ne[0];
    const int width = (int) dst->ne[0];
    for (int c = ith; c < dst->ne[1]; c += nth) {
        const float * from = (const float *) src->data + c*n;
        float * to = (float *) dst->data + c*width;
        std::copy_n(from, n - 1, to);
        std::fill(to + n - 1, to + width - 1, from[n - 2]);
        to[width - 1] = from[n - 1];
    }
}
