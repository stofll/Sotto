// Included by the pinned whisper.cpp after the context and state declarations.
#include <memory>

static bool sotto_turbo_device(const whisper_context & ctx, ggml_backend_dev_t device) {
    const auto & h = ctx.model.hparams;
    if (!ctx.params.use_gpu || ctx.params.flash_attn || ctx.params.dtw_token_timestamps ||
        ctx.wtype != GGML_TYPE_Q8_0 || ctx.itype != GGML_TYPE_F16 ||
        h.n_audio_ctx != 1500 || h.n_audio_head != 20 || h.n_audio_layer != 32 ||
        h.n_audio_state != 1280 || h.n_text_layer != 4 || h.n_mels != 128) {
        return false;
    }
    // Split attention uses ordinary Vulkan ops. Check packed attention on the actual graph below.
    const auto reg = device ? ggml_backend_dev_backend_reg(device) : nullptr;
    return reg && ggml_backend_dev_type(device) == GGML_BACKEND_DEVICE_TYPE_GPU &&
           std::strcmp(ggml_backend_reg_name(reg), "Vulkan") == 0;
}

// Feed the pinned Vulkan transfer buffer directly. Its lifetime ends with model loading.
class sotto_weight_upload {
    static constexpr size_t capacity = 4 * 1024 * 1024;
    std::unique_ptr<ggml_backend_buffer, decltype(&ggml_backend_buffer_free)> buffer{nullptr, ggml_backend_buffer_free};
    std::vector<char> fallback;
    void * ptr = nullptr;
public:
    bool enabled = false;

    explicit sotto_weight_upload(const whisper_context & ctx) {
        const auto weights = ctx.model.buffer;
        if (ggml_backend_buffer_is_host(weights)) return;
        const auto dev = ggml_backend_buft_get_device(ggml_backend_buffer_get_type(weights));
        enabled = sotto_turbo_device(ctx, dev);
        if (!enabled) return;
        const auto host = ggml_backend_dev_host_buffer_type(dev);
        if (host) buffer.reset(ggml_backend_buft_alloc_buffer(host, capacity));
        if (buffer) ptr = ggml_backend_buffer_get_base(buffer.get());
        WHISPER_LOG_INFO("%s: Turbo Vulkan weight buffer %zu (%s)\n", __func__, capacity, ptr ? "host" : "fallback");
        if (!ptr) {
            fallback.resize(capacity);
            ptr = fallback.data();
        }
    }

    bool read(whisper_model_loader * loader, ggml_tensor * tensor) {
        const size_t total = ggml_nbytes(tensor);
        for (size_t offset = 0; offset < total;) {
            const size_t n = (std::min)(capacity, total - offset);
            if (loader->read(loader->context, ptr, n) != n) return false;
            ggml_backend_tensor_set(tensor, ptr, offset, n);
            offset += n;
        }
        return true;
    }
};

static ggml_tensor * sotto_turbo_attention(
        ggml_context * ctx, whisper_state & state, ggml_tensor * q,
        ggml_tensor * keys, ggml_tensor * values, float scale) {
    const auto width = q->ne[0];
    const auto frames = q->ne[1];
    const auto heads = q->ne[2];
    auto view = [&](ggml_tensor * x) {
        return ggml_reshape_3d(ctx, x, width, heads, frames);
    };
#ifdef SOTTO_PACKED_ENCODER
    // The pinned NV shader derives the row stride from D. The permuted tensors
    // used by ordinary attention have a row stride of D * heads instead.
    auto pack = [&](ggml_tensor * x) {
        return ggml_cast(ctx, ggml_permute(ctx, view(x), 0, 2, 1, 3), GGML_TYPE_F16);
    };
    auto * att = ggml_flash_attn_ext(ctx, ggml_cont(ctx, q), pack(keys), pack(values),
                                    nullptr, scale, 0.0f, 0.0f);
    ggml_flash_attn_ext_set_prec(att, GGML_PREC_F32);
    if (ggml_backend_supports_op(state.backends.front(), att)) {
        state.sotto_packed = true;
        return ggml_reshape_2d(ctx, att, width * heads, frames);
    }
#else
    GGML_UNUSED(state);
#endif

    // Keep every key and every query. Only independent heads are partitioned.
    constexpr int64_t group = 4;
    auto * k = ggml_permute(ctx, ggml_cast(ctx, view(keys), GGML_TYPE_F16), 0, 2, 1, 3);
    auto * v = ggml_cast(ctx, ggml_permute(ctx, view(values), 1, 2, 0, 3), GGML_TYPE_F16);
    ggml_tensor * all = nullptr;
    for (int64_t first = 0; first < heads; first += group) {
        auto part = [&](ggml_tensor * x) {
            return ggml_view_3d(ctx, x, x->ne[0], x->ne[1], group,
                                x->nb[1], x->nb[2], first * x->nb[2]);
        };
        auto * logits = ggml_mul_mat(ctx, part(k), part(q));
        auto * probs = ggml_soft_max_ext(ctx, logits, nullptr, scale, 0.0f);
        auto * out = ggml_mul_mat(ctx, part(v), probs);
        // Without cooperative matrices, FP16 accumulation drifts over 1500 frames.
        ggml_mul_mat_set_prec(out, GGML_PREC_F32);
        all = all ? ggml_concat(ctx, all, out, 2) : out;
    }
    return ggml_cont_2d(ctx, ggml_permute(ctx, all, 0, 2, 1, 3), width * heads, frames);
}
