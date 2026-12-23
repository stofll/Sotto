#include <cstdint>
#include <cstdio>
#include <exception>
#include <filesystem>
#include <memory>
#include <stdexcept>
#include <string>
#include <utility>

#include "sherpa-onnx/csrc/offline-recognizer-gigaam-impl.h"
#include "sherpa-onnx/csrc/offline-recognizer-impl.h"
#include "onnxruntime_cxx_api.h"
#if (defined(__APPLE__) && defined(__aarch64__)) || defined(_WIN64)
#include "compact.h"
#endif

#ifdef _WIN32
#define SOTTO_EXPORT __declspec(dllexport)
#else
#define SOTTO_EXPORT __attribute__((visibility("default")))
#endif

namespace {

struct Recognizer {
  std::unique_ptr<sherpa_onnx::OfflineRecognizerImpl> engine;
  std::string text;
};

void ReportError(char *buffer, size_t size, const char *message) noexcept {
  if (size != 0) std::snprintf(buffer, size, "%s", message);
}

#if defined(__APPLE__) && defined(__aarch64__)
// This library has a private ORT singleton. Either an export or a recognizer
// can create it first, so both entry points must provide the shared pool.
Ort::Env CreateRuntimeEnv(int32_t threads) {
  Ort::ThreadingOptions pools;
  pools.SetGlobalIntraOpNumThreads(threads);
  pools.SetGlobalInterOpNumThreads(1);
  pools.SetGlobalSpinControl(0);
  return Ort::Env(pools, ORT_LOGGING_LEVEL_ERROR, "sotto-gigaam");
}
#endif

// Export only the heavy graph. Giving every session in a transducer the
// same output path would overwrite the encoder with the decoder or joiner.
int32_t ExportOrt(const char *input, const char *output, int32_t threads) noexcept {
  try {
#if defined(__APPLE__) && defined(__aarch64__)
    auto env = CreateRuntimeEnv(threads);
#else
    Ort::Env env(ORT_LOGGING_LEVEL_ERROR, "sotto-cache");
#endif
    Ort::SessionOptions options;
    options.SetIntraOpNumThreads(threads);
    options.SetInterOpNumThreads(threads);
    options.SetGraphOptimizationLevel(ORT_ENABLE_ALL);
    options.SetOptimizedModelFilePath(std::filesystem::u8path(output).c_str());
    {
      Ort::Session session(env, std::filesystem::u8path(input).c_str(), options);
    }
    // Reject a truncated or unsupported export before Sherpa sees the graph.
    Ort::SessionOptions check;
    check.SetIntraOpNumThreads(threads);
    check.SetGraphOptimizationLevel(ORT_DISABLE_ALL);
    check.AddConfigEntry("session.use_memory_mapped_ort_model", "1");
    check.AddConfigEntry("session.use_ort_model_bytes_for_initializers", "1");
    Ort::Session probe(env, std::filesystem::u8path(output).c_str(), check);
    return 1;
  } catch (...) {
    return 0;
  }
}

}  // namespace

extern "C" SOTTO_EXPORT int32_t SottoExportOrt(
    const char *input, const char *output, int32_t threads) noexcept {
  return ExportOrt(input, output, threads);
}

#if (defined(__APPLE__) && defined(__aarch64__)) || defined(_WIN64)
extern "C" SOTTO_EXPORT int32_t SottoExportCompact(
    const uint8_t *model, size_t size, size_t weights_end,
    const char *filename, const char *output, int32_t pool_threads) noexcept {
  try {
    if (!model || weights_end > size || !filename || !output) return 0;
    sotto::WeightIndex index(model, weights_end, filename);
#ifdef _WIN32
    Ort::Env env(ORT_LOGGING_LEVEL_ERROR, "sotto-cache");
#else
    auto env = CreateRuntimeEnv(pool_threads);
#endif
    Ort::SessionOptions options;
    options.SetIntraOpNumThreads(1);
    options.SetInterOpNumThreads(1);
    Ort::ModelCompilationOptions compiler(env, options);
    compiler.SetInputModelFromBuffer(model, size);
    compiler.SetOutputModelPath(std::filesystem::u8path(output).c_str());
    compiler.SetGraphOptimizationLevel(ORT_ENABLE_ALL);
    compiler.SetFlags(OrtCompileApiFlags_NONE);
    compiler.SetOutputModelGetInitializerLocationFunc(sotto::WeightIndex::Locate, &index);
    Ort::ThrowOnError(Ort::CompileModel(env, compiler));
    return 1;
  } catch (...) {
    return 0;
  }
}
#endif

extern "C" SOTTO_EXPORT void *SottoGigaamCreate(
    const char *encoder, const char *advance, const char *tokenizer,
    int32_t threads, char *error, size_t error_size) noexcept {
  try {
    sherpa_onnx::OfflineRecognizerConfig config;
    config.model_config.num_threads = threads;
    config.model_config.provider = "cpu";
    auto &gigaam = config.model_config.gigaam;
    gigaam.encoder = encoder;
    gigaam.advance = advance;
    gigaam.tokenizer = tokenizer;
    auto recognizer = std::make_unique<Recognizer>();
#if defined(__APPLE__) && defined(__aarch64__)
    // The recognizer takes its own reference to this environment.
    auto env = CreateRuntimeEnv(threads);
#endif
    recognizer->engine = sherpa_onnx::CreateOfflineRecognizerGigaAM(config);
    return recognizer.release();
  } catch (const std::exception &exception) {
    ReportError(error, error_size, exception.what());
  } catch (...) {
    ReportError(error, error_size, "Unknown GigaAM initialization failure");
  }
  return nullptr;
}

extern "C" SOTTO_EXPORT const char *SottoGigaamDecode(
    void *handle, const float *samples, int32_t count, const char *language,
    char *error, size_t error_size) noexcept {
  auto &recognizer = *static_cast<Recognizer *>(handle);
  try {
    auto stream = recognizer.engine->CreateStream();
    stream->SetOption("language", language);
    stream->AcceptWaveform(16000, samples, count);
    auto *streams = stream.get();
    recognizer.engine->DecodeStreams(&streams, 1);
    recognizer.text = stream->GetResult().text;
    return recognizer.text.c_str();
  } catch (const std::exception &exception) {
    ReportError(error, error_size, exception.what());
  } catch (...) {
    ReportError(error, error_size, "Unknown GigaAM decoding failure");
  }
  return nullptr;
}

extern "C" SOTTO_EXPORT void SottoGigaamDestroy(void *handle) noexcept {
  delete static_cast<Recognizer *>(handle);
}
