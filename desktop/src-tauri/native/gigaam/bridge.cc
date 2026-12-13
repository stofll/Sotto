#include <cstdint>
#include <cstdio>
#include <exception>
#include <filesystem>
#include <memory>
#include <string>

#include "sherpa-onnx/csrc/offline-recognizer-gigaam-impl.h"
#include "sherpa-onnx/csrc/offline-recognizer-impl.h"
#include "onnxruntime_cxx_api.h"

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

}  // namespace

// Export only the heavy graph. Giving every session in a transducer the
// same output path would overwrite the encoder with the decoder or joiner.
extern "C" SOTTO_EXPORT int32_t SottoExportOrt(
    const char *input, const char *output, int32_t threads) noexcept {
  try {
    Ort::Env env(ORT_LOGGING_LEVEL_ERROR, "sotto-cache");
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
